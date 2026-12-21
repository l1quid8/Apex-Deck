#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit

/// The approval handler exists only while a confirm cue is pending. It consumes ⌘↵ / ⌘-keypad-Enter
/// and a bare Esc. A retired tap may finish a consumed key pair for at most two seconds. The callback
/// does no AX and no IO: it classifies and hands the result to `handler`.
final class LiveKeyCapture: LiveCueCapturing, @unchecked Sendable {
  enum Decision: Equatable { case approve, decline, consumeSilently, pass }

  /// Pure classification. `flags` ignore caps lock, numeric pad and fn; any other modifier disqualifies.
  static func classify(keyCode: Int64, flags: CGEventFlags, isKeyUp: Bool, autorepeat: Bool,
    consumedDown: Set<Int64>) -> Decision {
    let mods = flags.intersection([.maskCommand, .maskShift, .maskControl, .maskAlternate])
    let isReturn = keyCode == 36 || keyCode == 76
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

  /// A retired listener has no approval handler. It can only finish
  /// key pairs it already consumed. A fresh press supersedes that pair.
  private struct ReleaseOnly {
    let port: Port
    let deadline: TimeInterval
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
    lock.unlock()
    return true
  }

  /// Caller holds the lock. Remove the port outside it.
  private func finishLocked(_ serial: Int, code: Int64? = nil) -> Port? {
    if let code {
      releases[serial]?.codes.remove(code)
      guard releases[serial]?.codes.isEmpty == true else { return nil }
    }
    return releases.removeValue(forKey: serial)?.port
  }

  private func callback(_ input: Input, serial: Int) -> Bool {
    lock.lock()
    if let release = releases[serial] {
      guard uptime() < release.deadline, case let .key(code, _, up, repeated) = input else {
        let old = finishLocked(serial)
        lock.unlock(); old?.remove()
        return false
      }
      guard release.codes.contains(code) else { lock.unlock(); return false }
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
    let owner = latest
    var remove = port
    if let port, !consumedDown.isEmpty {
      releases[owner] = ReleaseOnly(port: port, deadline: uptime() + 2, codes: consumedDown)
      remove = nil
      // Keep the release endpoint alive through early session shutdown.
      DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + 2) { [self] in
        lock.lock()
        let old = finishLocked(owner)
        lock.unlock()
        old?.remove()
      }
    }
    self.port = nil; handler = nil; consumedDown = []
    lock.unlock()
    remove?.remove()
  }
}
#endif
