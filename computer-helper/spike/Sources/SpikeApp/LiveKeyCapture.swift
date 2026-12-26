#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit

/// The approval handler exists only while a confirm cue is pending. It consumes ⌘↵ / ⌘-keypad-Enter
/// and a bare Esc. A retired tap decides nothing: for a second, and for as long as a Return it consumed is held, it still
/// swallows both Returns, which the app in front could take as Send. It goes at the latest two seconds after the last
/// sign of that key. The callback
/// does no AX and no IO: it classifies and hands the result to `handler`.
final class LiveKeyCapture: LiveCueCapturing, @unchecked Sendable {
  static let returns: Set<Int64> = [36, 76]
  enum Decision: Equatable { case approve, decline, consumeSilently, pass }

  /// Pure classification. `flags` ignore caps lock, numeric pad and fn; any other modifier disqualifies.
  static func classify(keyCode: Int64, flags: CGEventFlags, isKeyUp: Bool, autorepeat: Bool,
    consumedDown: Set<Int64>) -> Decision {
    let mods = flags.intersection([.maskCommand, .maskShift, .maskControl, .maskAlternate])
    let isReturn = returns.contains(keyCode)
    if isKeyUp {
      // Consume only the up of a down we consumed, so the target never sees an unpaired key-up.
      return consumedDown.contains(keyCode) ? .consumeSilently : .pass
    }
    if isReturn, mods == .maskCommand { return autorepeat ? .consumeSilently : .approve }
    if keyCode == 53, mods.isEmpty { return autorepeat ? .consumeSilently : .decline }
    return .pass
  }

  /// Keep the system tap behind one small boundary so lifecycle tests can
  /// deliver synthetic inputs without creating a real tap or posting events.
  enum Input {
    case lost
    case key(Int64, CGEventFlags, up: Bool, autorepeat: Bool)
  }
  final class Endpoint: @unchecked Sendable {
    let receive: (Input) -> Bool
    init(_ receive: @escaping (Input) -> Bool) { self.receive = receive }
  }
  struct Port {
    let install: () -> Bool
    let remove: () -> Void
  }
  private let makePort: (Endpoint) -> Port?
  private let uptime: () -> TimeInterval
  init(uptime: @escaping () -> TimeInterval = { ProcessInfo.processInfo.systemUptime },
    makePort: @escaping (Endpoint) -> Port? = LiveKeyCapture.systemPort) {
    self.uptime = uptime
    self.makePort = makePort
  }

  private static func systemPort(_ endpoint: Endpoint) -> Port? {
    let types: [CGEventType] = [.keyDown, .keyUp]
    let mask = types.reduce(CGEventMask(0)) { $0 | (CGEventMask(1) << $1.rawValue) }
    guard let tap = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap, options: .defaultTap,
      eventsOfInterest: mask, callback: { _, type, event, context in
        guard let context else { return Unmanaged.passUnretained(event) }
        let endpoint = Unmanaged<Endpoint>.fromOpaque(context).takeUnretainedValue()
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
          _ = endpoint.receive(.lost)
          return Unmanaged.passUnretained(event)
        }
        guard event.getIntegerValueField(.eventSourceUnixProcessID) != Int64(ProcessInfo.processInfo.processIdentifier)
        else { return Unmanaged.passUnretained(event) }
        let key = Input.key(event.getIntegerValueField(.keyboardEventKeycode), event.flags, up: type == .keyUp,
          autorepeat: event.getIntegerValueField(.keyboardEventAutorepeat) != 0)
        return endpoint.receive(key) ? nil : Unmanaged.passUnretained(event)
      }, userInfo: Unmanaged.passUnretained(endpoint).toOpaque()) else { return nil }
    guard let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0) else {
      CFMachPortInvalidate(tap)
      return nil
    }
    return Port(install: {
      CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
      CGEvent.tapEnable(tap: tap, enable: true)
      return CGEvent.tapIsEnabled(tap: tap)
    }, remove: {
      CGEvent.tapEnable(tap: tap, enable: false)
      CFMachPortInvalidate(tap)
      CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes)
      // The main run loop is the only callback consumer. Keep the opaque
      // context alive until any callback already on that thread returns.
      DispatchQueue.main.async { withExtendedLifetime(endpoint) {} }
    })
  }

  private let lock = NSLock()
  private var latest = 0
  private var retiredThrough = 0
  private var port: Port?
  private var handler: (@Sendable (LiveCueKey) -> Bool)?
  private var consumedDown = Set<Int64>()

  /// A retired listener has no approval handler. Until `late`, or while a Return it consumed is held, it swallows a
  /// Return meant for the question that just closed, with ⌘ or without: ⌘ often goes up first. Otherwise it can only
  /// finish key pairs it already consumed. A fresh press supersedes that pair. A new question sets `late` to 0.
  private struct ReleaseOnly {
    let port: Port
    var late: TimeInterval
    var deadline: TimeInterval = 0
    var codes: Set<Int64>
  }
  private var releases: [Int: ReleaseOnly] = [:]

  deinit {
    port?.remove()
    for release in releases.values { release.port.remove() }
  }

  func start(serial: Int, _ handler: @escaping @Sendable (LiveCueKey) -> Bool) -> Bool {
    lock.lock()
    guard serial > latest, serial > retiredThrough, port == nil else { lock.unlock(); return false }
    latest = serial
    lock.unlock()
    // Tap creation may block. A fence or Stop can retire even a listener
    // that hasn't made it to this method or returned from the OS yet.
    let endpoint = Endpoint { [weak self] input in self?.callback(input, serial: serial) ?? false }
    guard let port = makePort(endpoint) else { return false }
    lock.lock()
    guard latest == serial, serial > retiredThrough, port.install() else {
      lock.unlock()
      port.remove()
      return false
    }
    self.port = port
    self.handler = handler
    // ⌘↵ is this question's from now on, whichever tap sees the press first.
    var obsolete: [Port] = []
    for owner in Array(releases.keys) {
      releases[owner]?.late = 0
      if releases[owner]?.codes.isEmpty == true, let old = finishLocked(owner) { obsolete.append(old) }
    }
    lock.unlock()
    for old in obsolete { old.remove() }
    return true
  }

  /// Caller holds the lock. Remove the port outside it.
  private func finishLocked(_ serial: Int, code: Int64? = nil) -> Port? {
    if let code {
      releases[serial]?.codes.remove(code)
      guard let release = releases[serial], release.codes.isEmpty else { return nil }
      if uptime() < release.late { keepLocked(serial, until: release.late); return nil }
    }
    return releases.removeValue(forKey: serial)?.port
  }

  /// Caller holds the lock. The timer's strong self keeps the endpoint alive through early session shutdown, so a
  /// retired tap always goes, at the latest deadline it was given.
  private func keepLocked(_ serial: Int, until deadline: TimeInterval) {
    releases[serial]?.deadline = deadline
    DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + (deadline - uptime())) { [self] in
      lock.lock()
      let old = releases[serial]?.deadline == deadline ? finishLocked(serial) : nil
      lock.unlock()
      old?.remove()
    }
  }

  private func callback(_ input: Input, serial: Int) -> Bool {
    lock.lock()
    if let release = releases[serial] {
      let now = uptime()
      guard now < release.deadline, case let .key(code, flags, up, repeated) = input else {
        let old = finishLocked(serial)
        lock.unlock(); old?.remove()
        return false
      }
      let bare = flags.isDisjoint(with: [.maskShift, .maskControl, .maskAlternate])
      if !up, !repeated, bare, Self.returns.contains(code), now < release.late
        || release.late > 0 && !release.codes.contains(code) && !release.codes.isDisjoint(with: Self.returns) {
        releases[serial]?.codes.insert(code)
        keepLocked(serial, until: now + 2)
        lock.unlock()
        return true
      }
      guard release.codes.contains(code) else { lock.unlock(); return false }
      // Still held, so it stays consumed until it goes up.
      if repeated, !up, release.deadline - now < 1 { keepLocked(serial, until: now + 2) }
      let old = up || !repeated ? finishLocked(serial, code: code) : nil
      lock.unlock(); old?.remove()
      return up || repeated
    }
    guard latest == serial, let handler else { lock.unlock(); return false }
    guard case let .key(code, flags, up, autorepeat) = input else {
      consumedDown.removeAll()
      lock.unlock()
      _ = handler(.tapLost)
      return false
    }
    if autorepeat && !up {
      let consumed = consumedDown.contains(code)
      lock.unlock()
      return consumed
    }
    // A new head-insert tap may see the next press before the old tap
    // does. Retire its stale pair even if the new tap swallows this down.
    var obsolete: [Port] = []
    if !up {
      consumedDown.remove(code)
      for owner in Array(releases.keys) where owner < serial {
        if let old = finishLocked(owner, code: code) { obsolete.append(old) }
      }
    }
    defer { for old in obsolete { old.remove() } }
    let decision = Self.classify(keyCode: code, flags: flags, isKeyUp: up,
      autorepeat: autorepeat, consumedDown: consumedDown)
    switch decision {
    case .pass:
      lock.unlock()
      return false
    case .consumeSilently:
      consumedDown.remove(code)
      lock.unlock()
      return true
    case .approve, .decline:
      // Decline and Stop can retire the listener inside this call. Reserve
      // the down first, then undo that reservation if it passed through.
      consumedDown.insert(code)
      lock.unlock()
      if handler(decision == .approve ? .approve : .decline) { return true }
      lock.lock()
      if latest == serial { consumedDown.remove(code) }
      let old = finishLocked(serial, code: code)
      lock.unlock()
      old?.remove()
      return false
    }
  }

  func stop(through serial: Int) {
    lock.lock()
    guard serial >= latest else { lock.unlock(); return }
    retiredThrough = max(retiredThrough, serial)
    if let port {
      let now = uptime()
      releases[latest] = ReleaseOnly(port: port, late: now + 1, codes: consumedDown)
      keepLocked(latest, until: now + (consumedDown.isEmpty ? 1 : 2))
    }
    port = nil; handler = nil; consumedDown = []
    lock.unlock()
  }
}
#endif
