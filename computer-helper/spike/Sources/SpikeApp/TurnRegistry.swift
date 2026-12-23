import AppKit
import Darwin
import Security
import SpikeCore

/// A turn exists only while its authenticated daemon control connection lives.
/// Tokens never enter status, logs, disk files, observations, or error text.
final class TurnRegistry {
  private struct WeakLatch { weak var value: Latch? }
  struct Turn {
    let thread: String
    let participant: String
    /// What the person calls the agent and thread now. Shown in the consent
    /// prompt only; the ids above stay the binding, since a rename keeps them.
    let participantName: String
    let threadName: String
    let token: String
    let access: String
    /// Set only on the signed daemon registration, never by a tool connection.
    let assistantFullAccess: Bool
    /// A Full-access Work-room turn started while this Mac skips app prompts. Also daemon-only.
    let promptFree: Bool
    let control: Int32
    let grantScope: String
    var grants = [String: AppIdentity]()
    var stopped = false
  }
  /// Remembered for one agent in one Work thread only. The scope comes from the
  /// daemon and changes on every revoke for this agent or thread, so a missed
  /// message still cannot keep a grant.
  private struct GrantOwner: Hashable { let thread: String; let participant: String }
  private struct AgentGrant { let identity: AppIdentity; let control: Bool }
  private struct AgentGrants { let scope: String; var apps = [String: AgentGrant]() }
  private let sessionAvailable: () -> Bool
  init(sessionAvailable: @escaping () -> Bool = { true }) {
    self.sessionAvailable = sessionAvailable
  }
  private let lock = NSLock()
  private var turns = [String: Turn]()
  private var takeoverHold = false
  private var retired = Set<String>()
  private var latches = [String: [WeakLatch]]()
  private var agentGrants = [GrantOwner: AgentGrants]()
  static func fields(_ args: [String: Any]) throws -> (String, String, String) {
    guard let thread = args["threadId"] as? String, let participant = args["participantId"] as? String,
      let token = args["turnToken"] as? String, !thread.isEmpty, !participant.isEmpty,
      thread.utf8.count <= 256, participant.utf8.count <= 256, (64...128).contains(token.utf8.count),
      token.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) })
    else { throw Refusal("turn_binding_invalid") }
    return (thread, participant, token)
  }
  /// One short line: a name can never add lines to the consent prompt.
  static func label(_ value: Any?, fallback: String) -> String {
    let words = (value as? String ?? "").unicodeScalars.split { CharacterSet.whitespacesAndNewlines.contains($0) || CharacterSet.controlCharacters.contains($0) }
    let line = words.map { String(String.UnicodeScalarView($0)) }.joined(separator: " ")
    return String((line.isEmpty ? fallback : line).prefix(64))
  }
  func register(_ args: [String: Any], control: Int32) throws -> String {
    guard sessionAvailable() else { throw Refusal("session_locked_or_unavailable") }
    let (thread, participant, token) = try Self.fields(args)
    guard args["enabled"] as? Bool == true, let access = args["effectiveAccess"] as? String, ["read", "ask", "edits", "full"].contains(access) else { throw Refusal("computer_use_disabled_or_access_denied") }
    guard let grantScope = args["grantScope"] as? String, (1...128).contains(grantScope.utf8.count) else { throw Refusal("turn_binding_invalid") }
    let assistantFullAccess = args["assistantFullAccess"] as? Bool == true
    guard !assistantFullAccess || (access == "full" && thread.hasPrefix("assistant:") && thread.count > "assistant:".count) else { throw Refusal("assistant_full_access_binding_invalid") }
    let promptFree = args["promptFree"] as? Bool == true
    guard !promptFree || (access == "full" && !assistantFullAccess) else { throw Refusal("prompt_free_binding_invalid") }
    lock.lock(); defer { lock.unlock() }
    guard !takeoverHold else { throw Refusal("takeover_lock_unconfirmed") }
    guard turns[token] == nil, !retired.contains(token) else { throw Refusal("turn_already_registered") }
    // A newer turn supersedes every predecessor for the same owner.
    let obsolete = turns.values.filter { $0.thread == thread && $0.participant == participant }.map { $0.token }
    for old in obsolete { turns.removeValue(forKey: old); retired.insert(old); latches.removeValue(forKey: old)?.forEach { $0.value?.stop() } }
    turns[token] = Turn(thread: thread, participant: participant,
      participantName: Self.label(args["participantName"], fallback: participant), threadName: Self.label(args["threadName"], fallback: thread), token: token, access: access, assistantFullAccess: assistantFullAccess, promptFree: promptFree, control: control, grantScope: grantScope)
    let owner = GrantOwner(thread: thread, participant: participant)
    if agentGrants[owner]?.scope != grantScope { agentGrants[owner] = AgentGrants(scope: grantScope) }
    return token
  }
  func bind(_ args: [String: Any], latch: Latch? = nil) throws -> String {
    guard sessionAvailable() else { throw Refusal("session_locked_or_unavailable") }
    let (thread, participant, token) = try Self.fields(args)
    lock.lock(); defer { lock.unlock() }
    guard let turn = turns[token], !turn.stopped, turn.thread == thread, turn.participant == participant else { throw Refusal("turn_unregistered_or_ended") }
    if let latch = latch { latch.start(); latches[token, default: []].append(WeakLatch(value: latch)) }
    return token
  }
  func check(_ token: String?) throws {
    guard sessionAvailable() else { throw Refusal("session_locked_or_unavailable") }
    lock.lock(); defer { lock.unlock() }
    guard let token = token, let turn = turns[token], !turn.stopped else { throw Refusal("turn_unregistered_or_ended") }
  }
  func requester(_ token: String) throws -> (String, String) {
    lock.lock(); defer { lock.unlock() }
    guard let turn = turns[token], !turn.stopped else { throw Refusal("turn_unregistered_or_ended") }
    return (turn.thread, turn.participant)
  }
  /// The thread and agent names for the consent prompt.
  func requesterLabel(_ token: String) throws -> (String, String) {
    lock.lock(); defer { lock.unlock() }
    guard let turn = turns[token], !turn.stopped else { throw Refusal("turn_unregistered_or_ended") }
    return (turn.threadName, turn.participantName)
  }
  func canControl(_ token: String) throws -> Bool {
    lock.lock(); defer { lock.unlock() }
    guard let turn = turns[token], !turn.stopped else { throw Refusal("turn_unregistered_or_ended") }
    return turn.access != "read"
  }
  /// A private copy, so a reply racing the turn's end can't reach a reused descriptor.
  func controlConnection(_ token: String) -> Int32? {
    lock.lock(); defer { lock.unlock() }
    guard let turn = turns[token], !turn.stopped else { return nil }
    let control = dup(turn.control)
    return control >= 0 ? control : nil
  }
  func end(_ token: String) { lock.lock(); turns.removeValue(forKey: token); retired.insert(token); latches.removeValue(forKey: token)?.forEach { $0.value?.stop() }; lock.unlock() }
  func grant(_ identity: AppIdentity, token: String, forThread: Bool = false) throws {
    lock.lock(); defer { lock.unlock() }
    guard var turn = turns[token], !turn.stopped else { throw Refusal("turn_unregistered_or_ended") }
    turn.grants[identity.bundle] = identity; turns[token] = turn
    let owner = GrantOwner(thread: turn.thread, participant: turn.participant)
    if forThread, agentGrants[owner]?.scope == turn.grantScope {
      agentGrants[owner]?.apps[identity.bundle] = AgentGrant(identity: identity, control: turn.access != "read")
    }
  }
  /// Native consent is requested only when this turn has no saved authority.
  func authorizeApp(_ identity: AppIdentity, token: String, consent: () throws -> AppGrantDecision) throws {
    lock.lock()
    guard let turn = turns[token], !turn.stopped else { lock.unlock(); throw Refusal("turn_unregistered_or_ended") }
    let full = turn.assistantFullAccess || turn.promptFree
    lock.unlock()
    if full {
      // Full authorizes this turn only. Downgrading or ending the turn cannot
      // leave a remembered app grant in another turn or another conversation.
      try grant(identity, token: token)
      return
    }
    let answer = try consent()
    guard answer != .denied else { throw Refusal("app_grant_denied") }
    try grant(identity, token: token, forThread: answer == .thread)
  }
  func identity(_ bundle: String, token: String) throws -> AppIdentity {
    lock.lock(); defer { lock.unlock() }
    guard let turn = turns[token], !turn.stopped else { throw Refusal("app_grant_required") }
    if let identity = turn.grants[bundle] { return identity }
    // A read-only approval never carries over to a turn that can control the app.
    let owner = GrantOwner(thread: turn.thread, participant: turn.participant)
    guard let saved = agentGrants[owner], saved.scope == turn.grantScope,
      let grant = saved.apps[bundle], grant.control || turn.access == "read" else { throw Self.grantRequired(bundle) }
    return grant.identity
  }
  /// App access lasts one reply unless the person allowed this agent in this thread,
  /// so an agent that carries on in its next reply must ask again. Say so, rather than a bare code.
  static func grantRequired(_ bundle: String) -> Refusal {
    let app = Policy.target(bundle, fullAccess: true) ? " with app \"\(bundle)\"" : ""
    return Refusal("app_grant_required; call request_app\(app) first. App access lasts one reply unless the person allowed this agent in this thread, so ask again in each new reply")
  }
  /// Prompt-free turns may send foreground shortcuts. Protected targets still apply.
  func isPromptFree(_ token: String?) -> Bool {
    guard let token = token else { return false }
    lock.lock(); defer { lock.unlock() }
    guard let turn = turns[token], !turn.stopped else { return false }
    return turn.promptFree && turn.access == "full"
  }
  /// Full-access turns may also target the helper's own bundle.
  func isFullAccess(_ token: String?) -> Bool {
    guard let token = token else { return false }
    lock.lock(); defer { lock.unlock() }
    guard let turn = turns[token], !turn.stopped else { return false }
    return turn.access == "full"
  }
  /// Away mode holds the Mac awake only while such a turn is live.
  func hasActivePromptFree() -> Bool {
    lock.lock(); defer { lock.unlock() }
    return turns.values.contains { $0.promptFree && $0.access == "full" && !$0.stopped }
  }
  /// Someone touched the Mac while the away-mode shield was up. Ends every
  /// turn and refuses new ones until `takeoverSettled`: a failed lock leaves
  /// the shield up, and no turn may start behind it.
  func takeover() -> [[String: Any]] {
    lock.lock(); takeoverHold = true; lock.unlock()
    return stopAll()
  }
  /// The lock was confirmed, or the owner authenticated to remove the shield.
  func takeoverSettled() { lock.lock(); takeoverHold = false; lock.unlock() }
  /// Ends the current turns and their grants. Nothing stays latched: the
  /// next registration starts a new turn.
  func stopAll() -> [[String: Any]] {
    lock.lock(); defer { lock.unlock() }
    agentGrants.removeAll()
    return turns.keys.compactMap { token in
      guard var turn = turns[token], !turn.stopped else { return nil }
      turn.stopped = true; turn.grants.removeAll(); turns[token] = turn
      latches.removeValue(forKey: token)?.forEach { $0.value?.stop() }
      return ["control": dup(turn.control), "params": ["threadId": turn.thread, "participantId": turn.participant, "turnToken": token]]
    }
  }
  #if APEX_DEV_HMR
  private static func devDaemonPath(_ process: pid_t) -> String? {
    var buffer = [CChar](repeating: 0, count: 4096)
    let length = proc_pidpath(process, &buffer, UInt32(buffer.count))
    guard length > 0 else { return nil }
    return String(cString: buffer)
  }
  #else
  private static func requirement(_ identifier: String) -> SecRequirement? {
    let text = "anchor apple generic and identifier \"\(identifier)\" and certificate leaf[subject.OU] = \"75N5HW62JH\" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"
    var requirement: SecRequirement?
    guard SecRequirementCreateWithString(text as CFString, [], &requirement) == errSecSuccess else { return nil }
    return requirement
  }
  private static let daemonHashLock = NSLock()
  private static var cachedDaemonHash: Data?
  /// Cached so a helper that outlives an Apex Deck update can re-read the new daemon.
  static func expectedDaemonHash(refresh: Bool) -> Data? {
    daemonHashLock.lock(); defer { daemonHashLock.unlock() }
    if refresh || cachedDaemonHash == nil { cachedDaemonHash = computeExpectedDaemonHash() }
    return cachedDaemonHash
  }
  private static func computeExpectedDaemonHash() -> Data? {
    // Resolve only the daemon shipped alongside this helper inside a verified
    // signed Deck bundle. Standalone helper copies have no control authority.
    let helper = Bundle.main.bundleURL.resolvingSymlinksInPath().standardizedFileURL
    let resources = helper.deletingLastPathComponent()
    let contents = resources.deletingLastPathComponent()
    let deck = contents.deletingLastPathComponent()
    guard helper.lastPathComponent == "Unified Computer Use.app", resources.lastPathComponent == "Resources",
      contents.lastPathComponent == "Contents", deck.pathExtension == "app",
      let parentRequirement = requirement(HelperChannel.parentAppId), let daemonRequirement = requirement("apex-daemon") else { return nil }
    var parentCode: SecStaticCode?
    let strict = SecCSFlags(rawValue: kSecCSStrictValidate | kSecCSCheckNestedCode | kSecCSCheckAllArchitectures)
    guard SecStaticCodeCreateWithPath(deck as CFURL, [], &parentCode) == errSecSuccess,
      let parentCode = parentCode, SecStaticCodeCheckValidity(parentCode, strict, parentRequirement) == errSecSuccess else { return nil }
    let path = resources.appendingPathComponent("bin/apex-daemon")
    var daemon: SecStaticCode?
    var info: CFDictionary?
    guard SecStaticCodeCreateWithPath(path as CFURL, [], &daemon) == errSecSuccess, let daemon = daemon,
      SecStaticCodeCheckValidity(daemon, strict, daemonRequirement) == errSecSuccess,
      SecCodeCopySigningInformation(daemon, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess else { return nil }
    return (info as? [String: Any])?[kSecCodeInfoUnique as String] as? Data
  }
  #endif
  private static func daemonServeMode(_ process: pid_t) -> Bool {
    // Kernel argv is a second boundary: signed --stdio and --codex-hook modes
    // can be relays and must never act as a computer-use host.
    guard let args = kernelArguments(process), args.count >= 2 else { return false }
    guard !args.contains("--codex-hook"), !args.contains("--stdio"), !args.contains("--attach") else { return false }
    return args.dropFirst().first == "serve"
  }
  static func authenticatedDaemon(_ socket: Int32) -> Bool {
    var audit = [UInt32](repeating: 0, count: 8)
    var size = socklen_t(audit.count * MemoryLayout<UInt32>.size)
    let status = audit.withUnsafeMutableBytes { getsockopt(socket, SOL_LOCAL, LOCAL_PEERTOKEN, $0.baseAddress, &size) }
    #if APEX_DEV_HMR
    guard status == 0, size == 32, audit[1] == geteuid(), audit[5] > 0, audit[5] <= UInt32(Int32.max) else { return false }
    let pid = pid_t(audit[5])
    guard daemonServeMode(pid), let path = devDaemonPath(pid) else { return false }
    return DevDaemon.trusted(path: path)
    #elseif APEX_DRIVER_FULL_DEV
    #if !DEBUG
    #error("APEX_DRIVER_FULL_DEV is debug-only")
    #endif
    guard status == 0, size == 32, audit[1] == geteuid(), audit[5] > 0, audit[5] <= UInt32(Int32.max) else { return false }
    let auditData = audit.withUnsafeBytes { Data($0) }
    let rule = """
    anchor apple generic and identifier "dev.apexdeck.driver.fulldev.host" and certificate leaf[subject.OU] = "75N5HW62JH" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and info[ApexDriverFullDev] = "1"
    """
    var req: SecRequirement?
    var code: SecCode?
    var peerStatic: SecStaticCode?
    var info: CFDictionary?
    guard SecRequirementCreateWithString(rule as CFString, [], &req) == errSecSuccess, let req,
      SecCodeCopyGuestWithAttributes(nil, [kSecGuestAttributeAudit: auditData] as CFDictionary, [], &code) == errSecSuccess,
      let code, SecCodeCheckValidity(code, [], req) == errSecSuccess,
      SecCodeCopyStaticCode(code, [], &peerStatic) == errSecSuccess, let peerStatic,
      SecStaticCodeCheckValidity(peerStatic, SecCSFlags(rawValue: kSecCSStrictValidate | kSecCSCheckAllArchitectures), req) == errSecSuccess,
      SecCodeCopySigningInformation(peerStatic, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
      let dict = info as? [String: Any], let flags = dict[kSecCodeInfoFlags as String] as? UInt32,
      flags & 0x10004 == 0x10000 else { return false }
    let rights = dict[kSecCodeInfoEntitlementsDict as String] as? [String: Any] ?? [:]
    return !["get-task-allow", "cs.disable-library-validation", "cs.allow-dyld-environment-variables",
             "cs.allow-unsigned-executable-memory"].contains { rights["com.apple.security." + $0] as? Bool == true }
    #else
    guard status == 0, size == 32, audit[5] > 0, audit[5] <= UInt32(Int32.max),
      daemonServeMode(pid_t(audit[5])),
      let requirement = requirement("apex-daemon") else { return false }
    let auditData = audit.withUnsafeBytes { Data($0) }
    var code: SecCode?
    var peerStatic: SecStaticCode?
    var info: CFDictionary?
    guard SecCodeCopyGuestWithAttributes(nil, [kSecGuestAttributeAudit: auditData] as CFDictionary, [], &code) == errSecSuccess,
      let code = code, SecCodeCheckValidity(code, [], requirement) == errSecSuccess,
      SecCodeCopyStaticCode(code, [], &peerStatic) == errSecSuccess, let peerStatic = peerStatic,
      SecCodeCopySigningInformation(peerStatic, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
      let actual = (info as? [String: Any])?[kSecCodeInfoUnique as String] as? Data else { return false }
    if let expected = expectedDaemonHash(refresh: false), actual == expected { return true }
    guard let fresh = expectedDaemonHash(refresh: true) else { return false }
    return actual == fresh
    #endif
  }
}

func kernelArguments(_ process: pid_t) -> [String]? {
  var mib: [Int32] = [CTL_KERN, KERN_PROCARGS2, process]
  var count = 0
  guard sysctl(&mib, 3, nil, &count, nil, 0) == 0, (8...1_048_576).contains(count) else { return nil }
  var bytes = [UInt8](repeating: 0, count: count)
  guard sysctl(&mib, 3, &bytes, &count, nil, 0) == 0 else { return nil }
  let argc = bytes.withUnsafeBytes { $0.loadUnaligned(as: Int32.self) }
  guard (1...1024).contains(argc) else { return nil }
  var index = 4
  while index < count && bytes[index] != 0 { index += 1 } // executable path
  while index < count && bytes[index] == 0 { index += 1 }
  var args = [String]()
  for _ in 0..<argc {
    let start = index
    while index < count && bytes[index] != 0 { index += 1 }
    guard index < count, let arg = String(bytes: bytes[start..<index], encoding: .utf8) else { return nil }
    args.append(arg); index += 1
  }
  return args
}

struct AppIdentity: Equatable {
  let bundle: String
  let path: String
  /// Nil only for a Safari web app, whose manifest bundle has no executable.
  let executable: String?
  let signature: Data
  /// A running app is named by the bundle it actually runs from, which a launcher's registered
  /// copy can differ from. More than one, or one with no bundle, identifies nothing.
  static func source(running: [URL?], registered: URL?) throws -> URL {
    guard running.count <= 1 else { throw Refusal("target_ambiguous") }
    if let app = running.first {
      guard let url = app else { throw Refusal("protected_or_unavailable_app") }
      return url
    }
    guard let url = registered else { throw Refusal("protected_or_unavailable_app") }
    return url
  }
  static func capture(_ url: URL, bundle: String) throws -> AppIdentity {
    let url = url.resolvingSymlinksInPath().standardizedFileURL
    guard Policy.target(bundle, fullAccess: true), let app = Bundle(url: url), app.bundleIdentifier == bundle else { throw Refusal("protected_or_invalid_app") }
    let executable = app.executableURL?.resolvingSymlinksInPath().path
    guard executable != nil || SafariWebApp.manifest(bundle: bundle, info: app.infoDictionary ?? [:]) else { throw Refusal("protected_or_invalid_app") }
    var code: SecStaticCode?
    var info: CFDictionary?
    guard SecStaticCodeCreateWithPath(url as CFURL, [], &code) == errSecSuccess, let code = code,
      SecStaticCodeCheckValidity(code, [], nil) == errSecSuccess,
      SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
      let signature = (info as? [String: Any])?[kSecCodeInfoUnique as String] as? Data else { throw Refusal("app_identity_unavailable") }
    return AppIdentity(bundle: bundle, path: url.path, executable: executable, signature: signature)
  }
  func validate(_ app: NSRunningApplication) throws {
    guard !app.isTerminated, app.bundleIdentifier == bundle, let url = app.bundleURL,
      try Self.capture(url, bundle: bundle) == self else { throw Refusal("app_identity_changed") }
    var running: SecCode?
    guard let executable = executable else {
      // The running code is Apple's shared host, so its signature cannot match
      // the manifest. Require that host, launched for exactly this manifest.
      var requirement: SecRequirement?
      guard let args = kernelArguments(app.processIdentifier),
        SafariWebApp.launchBinds(args, path: path, bundle: bundle) else { throw Refusal("app_identity_changed") }
      guard SecRequirementCreateWithString(SafariWebApp.hostRequirement as CFString, [], &requirement) == errSecSuccess,
        let requirement = requirement,
        SecCodeCopyGuestWithAttributes(nil, [kSecGuestAttributePid: app.processIdentifier] as CFDictionary, [], &running) == errSecSuccess,
        let running = running, SecCodeCheckValidity(running, [], requirement) == errSecSuccess else { throw Refusal("running_app_identity_changed") }
      return
    }
    guard app.executableURL?.resolvingSymlinksInPath().path == executable else { throw Refusal("app_identity_changed") }
    var runningStatic: SecStaticCode?
    var info: CFDictionary?
    guard SecCodeCopyGuestWithAttributes(nil, [kSecGuestAttributePid: app.processIdentifier] as CFDictionary, [], &running) == errSecSuccess,
      let running = running, SecCodeCheckValidity(running, [], nil) == errSecSuccess,
      // Match capture's universal bundle representation, rather than only the
      // running slice (which can differ from the bundle's default architecture).
      SecCodeCopyStaticCode(running, SecCSFlags(rawValue: kSecCSUseAllArchitectures), &runningStatic) == errSecSuccess, let runningStatic = runningStatic,
      SecCodeCopySigningInformation(runningStatic, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
      (info as? [String: Any])?[kSecCodeInfoUnique as String] as? Data == signature else { throw Refusal("running_app_identity_changed") }
  }
}
