#if APEXDRIVER_PREVIEW && !APEX_NIGHTLY
import AppKit
import Security
import SpikeCore

/// One control-only Preview owner. No turn token, writer lease or data socket.
/// Count operations before routing, including queued work and browser replies.
final class DriverRegistry {
  /// Diagnostics only. Never include the request, an error string or any screen content.
  enum EndReason: String {
    case tapLoss = "tap_loss"
    case screenLockOrAway = "screen_lock_or_away"
    case sessionEnded = "session_ended"
    case appStop = "app_stop"
    case escape, deadline
    case socketClosed = "socket_closed"
    case protocolEnd = "protocol_end"
    case unknown
  }

  private let gate = NSLock()
  private var operations = 0
  private var owner: (session: String, channel: Int32)?
  private var lastEscape: TimeInterval?
  private var away = false
  private var live: LiveSession?
  /// `Server.start` installs `LiveHelperBackend`; the default fails closed.
  var backendFactory: () -> LiveBackend = { LiveUnwiredBackend() }
  var captureFactory: () -> LiveCueCapturing = { LiveKeyCapture() }

  func admitOperation() -> Bool {
    gate.lock(); defer { gate.unlock() }
    guard owner == nil else { return false }
    operations += 1
    return true
  }

  func finishOperation() {
    gate.lock(); defer { gate.unlock() }
    precondition(operations > 0)
    operations -= 1
  }

  static func session(_ params: [String: Any]) -> String? {
    guard params.count == 2, let version = params["version"] as? NSNumber,
      CFGetTypeID(version) != CFBooleanGetTypeID(), version == 1,
      let id = params["session"] as? String, id.utf8.count == 64,
      id.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else { return nil }
    return id
  }

  func reserve(_ session: String, channel: Int32, lease: ActionLease, lifetime: TimeInterval = 600) -> Bool {
    gate.lock(); defer { gate.unlock() }
    guard !away, operations == 0, owner == nil, !lease.isHeld() else { return false }
    // Darwin can block a Unix socket send despite MSG_DONTWAIT alone.
    // Set O_NONBLOCK before publishing the descriptor to any Stop source.
    let flags = fcntl(channel, F_GETFL)
    guard flags >= 0, fcntl(channel, F_SETFL, flags | O_NONBLOCK) == 0 else { return false }
    // Serialize the complete success frame with Stop. One nonblocking send
    // only, never Wire.send's poll loop while holding the admission gate.
    let reply = "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"version\":1,\"reserved\":true}}\n"
    guard reply.withCString({ Darwin.send(channel, $0, reply.utf8.count, MSG_DONTWAIT) }) == reply.utf8.count else {
      shutdown(channel, SHUT_RDWR)
      return false
    }
    owner = (session, channel)
    lastEscape = nil
    live = LiveSession(session: session, backend: backendFactory(), capture: captureFactory(),
      send: { Wire.send($0, fd: channel) },
      onEscape: { [weak self] in self?.escape(at: ProcessInfo.processInfo.systemUptime) },
      onEnd: { [weak self] in self?.stop(session, reason: .protocolEnd) })
    DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + lifetime) { [weak self] in
      self?.stop(session, reason: .deadline)
    }
    return true
  }

  /// Routes one request line from the reservation's reader. Unknown owner ⇒ ignored (already ended).
  func receive(_ session: String, _ line: Data) {
    gate.lock(); let target = owner?.session == session ? live : nil; gate.unlock()
    if let target { target.receive(line) } else { stop(session) }
  }

  /// Physical input from the listen-only ActivityTap (takeover rule, §3.3). No locks held across the call.
  func human(_ event: LiveHumanEvent) {
    gate.lock(); let target = live; gate.unlock()
    target?.human(event)
  }

  func setAway(_ value: Bool) {
    gate.lock(); defer { gate.unlock() }
    away = value
    if value { endLocked(.screenLockOrAway) }
  }

  func escape(at now: TimeInterval) {
    gate.lock(); defer { gate.unlock() }
    guard owner != nil else { return }
    if let lastEscape, now >= lastEscape, now - lastEscape < 0.4 { endLocked(.escape) }
    else { lastEscape = now }
  }

  func stop(_ session: String? = nil, reason: EndReason = .unknown) {
    gate.lock(); defer { gate.unlock() }
    if session == nil || owner?.session == session { endLocked(reason) }
  }

  /// Called before the owner reader closes its descriptor. Never wait on the
  /// server output lock, action queue, AX, or peer backpressure. EOF revokes
  /// even when the best-effort notification cannot fit in the socket buffer.
  private func endLocked(_ reason: EndReason) {
    guard let current = owner else { return }
    owner = nil
    lastEscape = nil
    live?.shutdown()
    live = nil
    let line = "{\"jsonrpc\":\"2.0\",\"method\":\"driver/ended\",\"params\":{\"session\":\"\(current.session)\",\"reason\":\"\(reason.rawValue)\"}}\n"
    line.withCString { _ = Darwin.send(current.channel, $0, line.utf8.count, MSG_DONTWAIT) }
    shutdown(current.channel, SHUT_RDWR)
  }

  // The dev helper belongs to the dev app alone, and the installed one to the installed app.
  #if APEX_DEV_HMR
  static let appIdentifier = "dev.apexdeck.driver.dev"
  /// Built inside a checkout, so its folder isn't known here. Its signature is still required.
  static func appPath(_ path: String) -> Bool {
    path.hasSuffix("/target/driver-dev/ApexDriver Dev.app/Contents/MacOS/ApexDriverApp")
  }
  #else
  static let appIdentifier = "dev.apexdeck.driver"
  static func appPath(_ path: String) -> Bool { path == "/Applications/ApexDriver.app/Contents/MacOS/ApexDriverApp" }
  #endif

  /// The Driver app may only end a reservation. It never qualifies as the daemon.
  static func authenticApp(_ socket: Int32) -> Bool {
    var token = audit_token_t()
    var size = socklen_t(MemoryLayout.size(ofValue: token))
    guard getsockopt(socket, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &size) == 0,
      size == MemoryLayout.size(ofValue: token), token.val.1 == geteuid() else { return false }
    let attributes = [kSecGuestAttributeAudit: withUnsafeBytes(of: token) { Data($0) }]
    let rule = """
    anchor apple generic and identifier "\(appIdentifier)" and certificate leaf[subject.OU] = "75N5HW62JH" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and info[ApexDriverPreview] = "1"
    """
    var requirement: SecRequirement?
    var code: SecCode?
    var disk: SecStaticCode?
    var raw: CFDictionary?
    guard SecRequirementCreateWithString(rule as CFString, [], &requirement) == errSecSuccess, let requirement,
      SecCodeCopyGuestWithAttributes(nil, attributes as CFDictionary, [], &code) == errSecSuccess, let code,
      SecCodeCheckValidity(code, [], requirement) == errSecSuccess,
      SecCodeCopyStaticCode(code, [], &disk) == errSecSuccess, let disk,
      SecStaticCodeCheckValidity(disk, SecCSFlags(rawValue: kSecCSStrictValidate | kSecCSCheckAllArchitectures), requirement) == errSecSuccess,
      SecCodeCopySigningInformation(disk, SecCSFlags(rawValue: kSecCSSigningInformation), &raw) == errSecSuccess,
      let info = raw as? [String: Any], let flags = info[kSecCodeInfoFlags as String] as? UInt32,
      flags & 0x10004 == 0x10000,
      let url = info[kSecCodeInfoMainExecutable as String] as? URL,
      appPath(url.path) else { return false }
    let rights = info[kSecCodeInfoEntitlementsDict as String] as? [String: Any] ?? [:]
    return !["get-task-allow", "cs.disable-library-validation", "cs.allow-dyld-environment-variables",
             "cs.allow-unsigned-executable-memory"].contains { rights["com.apple.security." + $0] as? Bool == true }
  }
}
#endif
