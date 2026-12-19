import AppKit
import ApplicationServices

/// Electron apps (Deck, VS Code, Slack, Discord...) and Chromium browsers (Brave, Chrome,
/// Edge...) build their web accessibility tree only after an assistive tool sets
/// `AXManualAccessibility`; until then an Electron window reads as its three title-bar
/// buttons and a browser as its toolbar, with no page. The switch costs the app some speed, so it is turned on for an
/// app while a turn works in it, and off when the last such turn ends. An app that already
/// had its tree (VoiceOver, another tool) is never touched: its getter always reads false,
/// so "already on" is told by a web area already being present.
///
/// Switching one app on and off is serialized by that app's gate: a switch-off still on its way into the app
/// can never land after (and undo) a newer turn's switch-on (review of d4c0365a). The books are kept under `lock`,
/// which never spans a call into an app; a gate does, so only the switch writes and the "already on" check wait
/// on it, and never for longer than one app's AX timeouts.
///
/// A tree that is already there when a turn arrives is another tool's, and is never switched or held. The one
/// exception is our own switch-off still taking effect, told apart by watching it go: Brave and Chrome drop their
/// tree 5–13 ms after the switch-off (measured 2026-12-18), so a tree that outlasts `fadeWait` belongs to another
/// tool, even moments after our switch-off (review of a40dba3c). Both take about 2 s to build it after a
/// switch-on, hence `settle`.
final class ElectronAccess {
  static let attribute = "AXManualAccessibility"
  static let enhancedAttribute = "AXEnhancedUserInterface"
  /// For this long after this helper switched an app off, a tree still there may be ours, still going.
  static let fade = 10.0
  private static let enhancedLock = NSLock()
  /// PIDs where this helper itself turned `AXEnhancedUserInterface` on, so we never disable
  /// it for an app that already had enhanced accessibility enabled (e.g. VoiceOver).
  private static var enhancedEnabled = Set<pid_t>()
  private let lock = NSLock()
  /// Apps this helper switched on, and the turns still working in each.
  private var holders = [pid_t: Set<String>]()
  /// Apps whose last turn has ended but whose switch-off is not written yet: still on, still ours. The next turn
  /// to arrive takes such an app over as it is, and the switch-off then writes nothing.
  private var pendingOff = Set<pid_t>()
  /// When this helper last switched each app off (`now`).
  private var offAt = [pid_t: Double]()
  /// One per app: held across that app's switch writes and its "already on" check.
  private var gates = [pid_t: NSLock]()
  /// Not Electron: never checked again.
  private var plain = Set<pid_t>()
  /// Tree already on when this turn looked. Checked again by the next turn, because a
  /// tree this helper just switched off can linger for a moment.
  private var foreign = [pid_t: Set<String>]()
  private let isElectron: (NSRunningApplication) -> Bool
  private let hasTree: (pid_t) -> Bool
  private let set: (pid_t, Bool) -> Bool
  private let settle: Double
  /// How long a tree seen right after our own switch-off may take to go before it counts as another tool's.
  private let fadeWait: Double
  private let now: () -> Double
  /// Whether the turn is still running. A turn can end while its action is on the way here.
  /// Set once by `Server.start`, before any connection.
  var isLive: (String) -> Bool
  /// Holders that are not UCU turns (an ApexDriver session): live from `pin` until `unpin` or `releaseAll`.
  private var pinned = Set<String>()

  func pin(_ token: String) { lock.lock(); pinned.insert(token); lock.unlock() }
  func unpin(_ token: String) { lock.lock(); pinned.remove(token); lock.unlock() }
  private func alive(_ token: String) -> Bool {
    lock.lock(); let held = pinned.contains(token); lock.unlock()
    return held || isLive(token)
  }

  init(isElectron: @escaping (NSRunningApplication) -> Bool = ElectronAccess.bundled,
    hasTree: @escaping (pid_t) -> Bool = ElectronAccess.webAreaPresent,
    set: @escaping (pid_t, Bool) -> Bool = ElectronAccess.write, settle: Double = 3.0, fadeWait: Double = 0.5,
    isLive: @escaping (String) -> Bool = { _ in true },
    now: @escaping () -> Double = { ProcessInfo.processInfo.systemUptime }) {
    self.isElectron = isElectron; self.hasTree = hasTree; self.set = set; self.settle = settle; self.fadeWait = fadeWait
    self.isLive = isLive; self.now = now
  }

  private func gate(_ pid: pid_t) -> NSLock {
    lock.lock(); defer { lock.unlock() }
    if let gate = gates[pid] { return gate }
    let gate = NSLock(); gates[pid] = gate
    return gate
  }

  private enum Join { case joined, skip, decide }

  /// Under `lock` only: join an app this helper holds (or one whose switch-off is not written yet, which is
  /// still on and still ours), skip one that needs nothing, or leave the decision to the caller.
  private func join(_ pid: pid_t, _ token: String) -> Join {
    lock.lock(); defer { lock.unlock() }
    if holders[pid] != nil { holders[pid]?.insert(token); return .joined }
    if pendingOff.remove(pid) != nil { holders[pid] = [token]; return .joined }
    if plain.contains(pid) || foreign[pid]?.contains(token) == true { return .skip }
    return .decide
  }

  /// Makes the app's tree readable for this turn. Never throws: a failure leaves the
  /// app as it was, and reading falls back to what it already shows. Runs on a turn's or a session's
  /// action queue; `release` may run on any thread. Stop never waits on `lock` for an app.
  func ensure(_ app: NSRunningApplication, token: String) {
    let pid = app.processIdentifier
    switch join(pid, token) {
    case .joined: if !alive(token) { release(token) }; return
    case .skip: return
    case .decide: break
    }
    guard isElectron(app) else { lock.lock(); plain.insert(pid); lock.unlock(); return }
    let gate = gate(pid)
    // Under the gate: a turn that can join, or needs nothing, is settled here and lets go of the gate.
    func settled() -> Bool {
      switch join(pid, token) {
      case .joined: gate.unlock(); if !alive(token) { release(token) }; return true
      case .skip: gate.unlock(); return true
      case .decide: return false
      }
    }
    func leaveToItsOwner() { lock.lock(); foreign[pid, default: []].insert(token); lock.unlock(); gate.unlock() }
    gate.lock()
    // Another turn may have switched the app on, or a switch-off may have finished, while this one waited.
    if settled() { return }
    if hasTree(pid) {
      lock.lock(); let ourOffJustNow = offAt[pid].map { now() - $0 < Self.fade } ?? false; lock.unlock()
      guard ourOffJustNow else { return leaveToItsOwner() }
      // Watch it go, off the gate (Stop may be waiting on it): ours is gone in milliseconds.
      gate.unlock()
      let deadline = ProcessInfo.processInfo.systemUptime + fadeWait
      var gone = !hasTree(pid)
      while !gone, ProcessInfo.processInfo.systemUptime < deadline {
        Thread.sleep(forTimeInterval: 0.05)
        gone = !hasTree(pid)
      }
      gate.lock()
      if settled() { return }
      guard gone, !hasTree(pid) else { return leaveToItsOwner() }
    }
    // A turn that has already ended takes nothing (Stop ends turns before it lets go of their apps).
    guard alive(token), set(pid, true) else { gate.unlock(); return }
    lock.lock(); holders[pid, default: []].insert(token); offAt.removeValue(forKey: pid); lock.unlock()
    gate.unlock()
    // If the turn ended while switching on, its release found nothing to do; undo it now.
    if !alive(token) { release(token); return }
    // Chromium builds the tree asynchronously after the switch.
    let deadline = ProcessInfo.processInfo.systemUptime + settle
    while !hasTree(pid), ProcessInfo.processInfo.systemUptime < deadline { Thread.sleep(forTimeInterval: 0.05) }
  }

  /// The turn ended: switch off apps no other turn still needs.
  func release(_ token: String) { letGo(token).forEach(switchOff) }

  /// The books only: drops `token` everywhere and returns the apps it was the last turn in, now pending off.
  func letGo(_ token: String) -> [pid_t] {
    lock.lock(); defer { lock.unlock() }
    var off = [pid_t]()
    for (pid, tokens) in foreign where tokens.contains(token) {
      if tokens.count == 1 { foreign.removeValue(forKey: pid) } else { foreign[pid]?.remove(token) }
    }
    for (pid, tokens) in holders where tokens.contains(token) {
      var rest = tokens; rest.remove(token)
      if rest.isEmpty { holders.removeValue(forKey: pid); pendingOff.insert(pid); off.append(pid) } else { holders[pid] = rest }
    }
    return off
  }

  /// Writes a pending switch-off, unless a newer turn took the app over first.
  func switchOff(_ pid: pid_t) {
    let gate = gate(pid)
    gate.lock(); defer { gate.unlock() }
    lock.lock(); let ours = pendingOff.remove(pid) != nil; lock.unlock()
    guard ours else { return }
    _ = set(pid, false)
    lock.lock(); offAt[pid] = now(); lock.unlock()
  }

  /// Stop, takeover, or the helper quitting.
  func releaseAll() {
    lock.lock()
    let off = Set(holders.keys).union(pendingOff)
    pendingOff.formUnion(off)
    holders.removeAll(); foreign.removeAll(); pinned.removeAll()
    lock.unlock()
    off.forEach(switchOff)
  }

  var switchedOn: [pid_t] { lock.lock(); defer { lock.unlock() }; return Array(holders.keys) }

  static func bundled(_ app: NSRunningApplication) -> Bool {
    guard !app.isTerminated, let url = app.bundleURL else { return false }
    return chromiumBundle(url)
  }

  /// Electron, or a Chromium browser: its framework (named after the browser) carries
  /// Chromium's crash handler.
  static func chromiumBundle(_ url: URL) -> Bool {
    let frameworks = url.appendingPathComponent("Contents/Frameworks")
    let files = FileManager.default
    if files.fileExists(atPath: frameworks.appendingPathComponent("Electron Framework.framework").path) { return true }
    let names = (try? files.contentsOfDirectory(atPath: frameworks.path)) ?? []
    return names.contains { name in
      name.hasSuffix(" Framework.framework")
        && files.fileExists(atPath: frameworks.appendingPathComponent("\(name)/Versions/Current/Helpers/chrome_crashpad_handler").path)
    }
  }

  /// Pure dual-attribute writer for unit testing: writes `AXManualAccessibility` and, unless
  /// already enabled externally, `AXEnhancedUserInterface`. Only turns `AXEnhancedUserInterface`
  /// back off on release when this helper enabled it.
  static func applyAccessibilityAttributes(
    on: Bool,
    readEnhanced: () -> Bool?,
    write: (String, Bool) -> AXError,
    weEnabledEnhanced: inout Bool
  ) -> Bool {
    if on {
      let manual = write(attribute, true)
      // Chromium browsers act on the switch but answer "unsupported" (seen on Brave 2026-12-08).
      let manualOK = manual == .success || manual == .attributeUnsupported
      var enhancedOK = false
      if readEnhanced() != true {
        let enhanced = write(enhancedAttribute, true)
        if enhanced == .success {
          weEnabledEnhanced = true
          enhancedOK = true
        }
      }
      return manualOK || enhancedOK
    } else {
      let manual = write(attribute, false)
      if weEnabledEnhanced {
        _ = write(enhancedAttribute, false)
        weEnabledEnhanced = false
      }
      return manual == .success || manual == .attributeUnsupported
    }
  }

  static func write(_ pid: pid_t, _ on: Bool) -> Bool {
    let root = AXUIElementCreateApplication(pid)
    AXUIElementSetMessagingTimeout(root, 0.5)
    enhancedLock.lock()
    var enabledByUs = enhancedEnabled.contains(pid)
    enhancedLock.unlock()
    let ok = applyAccessibilityAttributes(
      on: on,
      readEnhanced: {
        var raw: CFTypeRef?
        guard AXUIElementCopyAttributeValue(root, enhancedAttribute as CFString, &raw) == .success else { return nil }
        return raw as? Bool
      },
      write: { name, value in
        AXUIElementSetAttributeValue(root, name as CFString, value ? kCFBooleanTrue : kCFBooleanFalse)
      },
      weEnabledEnhanced: &enabledByUs
    )
    enhancedLock.lock()
    if enabledByUs { enhancedEnabled.insert(pid) } else { enhancedEnabled.remove(pid) }
    enhancedLock.unlock()
    return ok
  }

  /// Breadth-first over the app's windows, bounded so a large live tree stays cheap.
  static func webAreaPresent(_ pid: pid_t) -> Bool {
    let root = AXUIElementCreateApplication(pid)
    // A locked or half-built Electron app can list itself as its own window, so
    // visited nodes and the (large) menu bar are skipped.
    var queue = BackgroundSupport.allWindows(root: root)
    var seen = Set<AXUIElement>([root])
    // Each read already times out at 0.1 s; this caps a slow or hung app overall.
    let deadline = ProcessInfo.processInfo.systemUptime + 0.3
    while !queue.isEmpty, seen.count < 400, ProcessInfo.processInfo.systemUptime < deadline {
      let next = queue.removeFirst()
      guard seen.insert(next).inserted else { continue }
      let role = string(next, kAXRoleAttribute)
      if role == "AXWebArea" { return true }
      if role == kAXMenuBarRole as String { continue }
      queue += attr(next, kAXChildrenAttribute) as? [AXUIElement] ?? []
    }
    return false
  }
}
