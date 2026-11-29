import AppKit
import ApplicationServices
import SpikeCore

final class ActivityTap {
  let latch: Latch
  private let listenersLock = NSLock()
  private var listeners = [UUID: Latch]()
  var tap: CFMachPort?
  var source: CFRunLoopSource?
  private var activation: NSObjectProtocol?
  init(_ latch: Latch) { self.latch = latch }
  /// The helper bringing a target forward itself is not the person switching to it.
  private static let ownLock = NSLock()
  private static var ownActivation: (pid: Int32, until: Double)?
  static func expectOwnActivation(_ pid: Int32) {
    ownLock.lock(); ownActivation = (pid, ProcessInfo.processInfo.systemUptime + 2); ownLock.unlock()
  }
  static func isOwnActivation(_ pid: Int32) -> Bool {
    ownLock.lock(); defer { ownLock.unlock() }
    guard let own = ownActivation, own.pid == pid, ProcessInfo.processInfo.systemUptime < own.until else { return false }
    return true
  }
  func add(_ value: Latch) -> UUID {
    let key = UUID(); listenersLock.lock(); listeners[key] = value; listenersLock.unlock()
    value.setTap(latch.state().2); return key
  }
  func remove(_ key: UUID) { listenersLock.lock(); listeners.removeValue(forKey: key); listenersLock.unlock() }
  private func all(_ body: (Latch) -> Void) {
    listenersLock.lock(); let values = Array(listeners.values); listenersLock.unlock()
    body(latch); for value in values { body(value) }
  }
  func invalidateObservations() { all { $0.invalidate() } }
  /// Input that did not come from this helper. Each bot only cares about its own target.
  func outside(_ type: CGEventType, _ event: CGEvent? = nil) {
    let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
    let pointer = HumanEvent.pointerAction(type)
    let under = pointer ? event.map(pointerOwners) ?? [] : []
    all { $0.human(motion: type == .mouseMoved, frontmost: front, under: under, pointer: pointer) }
  }
  private func pointerOwners(_ event: CGEvent) -> Set<Int32> {
    let window = event.getIntegerValueField(.mouseEventWindowUnderMousePointerThatCanHandleThisEvent)
    let named = window != 0 ? window : event.getIntegerValueField(.mouseEventWindowUnderMousePointer)
    if named != 0 {
      let info = CGWindowListCopyWindowInfo(.optionIncludingWindow, CGWindowID(named)) as? [[String: Any]]
      if let owner = info?.first?[kCGWindowOwnerPID as String] as? Int32 { return [owner] }
    }
    // Scroll events don't always name a window.
    let rows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    let windows = rows.compactMap { row -> PointerWindow? in
      guard let pid = row[kCGWindowOwnerPID as String] as? Int32,
        let bounds = row[kCGWindowBounds as String] as? NSDictionary,
        let frame = CGRect(dictionaryRepresentation: bounds) else { return nil }
      return PointerWindow(pid: pid, layer: row[kCGWindowLayer as String] as? Int ?? 0,
        alpha: row[kCGWindowAlpha as String] as? Double ?? 1, frame: frame)
    }
    return HumanEvent.owners(at: event.location, windows: windows, own: ProcessInfo.processInfo.processIdentifier)
  }
  func stopAll() { all { $0.stop() } }
  private func health(_ healthy: Bool) { all { $0.setTap(healthy) } }
  /// macOS can switch a tap off. Input went unseen, so readings stay invalid, but the guard must not stay dead.
  func recoverTap() {
    guard let tap = tap else { return }
    CGEvent.tapEnable(tap: tap, enable: true)
    health(CGEvent.tapIsEnabled(tap: tap))
  }
  func start() {
    if activation == nil {
      activation = NSWorkspace.shared.notificationCenter.addObserver(
        forName: NSWorkspace.didActivateApplicationNotification, object: nil, queue: nil
      ) { [weak self] note in
        guard let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
          !ActivityTap.isOwnActivation(app.processIdentifier) else { return }
        self?.all { $0.activated(app.processIdentifier) }
      }
    }
    guard CGPreflightListenEventAccess() else {
      health(false)
      return
    }
    let types: [CGEventType] = [
      .keyDown, .keyUp, .flagsChanged, .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp,
      .otherMouseDown, .otherMouseUp, .mouseMoved, .leftMouseDragged, .rightMouseDragged,
      .otherMouseDragged, .scrollWheel,
    ]
    let mask = types.reduce(CGEventMask(0)) { $0 | (CGEventMask(1) << $1.rawValue) }
    tap = CGEvent.tapCreate(
      tap: .cgSessionEventTap, place: .headInsertEventTap, options: .listenOnly,
      eventsOfInterest: mask,
      callback: { _, type, event, context in
        guard let context = context else { return Unmanaged.passUnretained(event) }
        let owner = Unmanaged<ActivityTap>.fromOpaque(context).takeUnretainedValue()
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
          owner.latch.count("tapDisabled")
          owner.all { $0.event(broken: true) }
          owner.recoverTap()
        } else {
          let own = event.getIntegerValueField(.eventSourceUnixProcessID) == Int64(ProcessInfo.processInfo.processIdentifier)
          let keyboard = type == .keyDown || type == .keyUp || type == .flagsChanged
          owner.latch.count((own ? "ownTagged" : "other") + (keyboard ? "Keyboard" : "Mouse"))
          if !own { owner.outside(type, event) }
        }
        return Unmanaged.passUnretained(event)
      }, userInfo: Unmanaged.passUnretained(self).toOpaque())
    guard let tap = tap else {
      health(false)
      return
    }
    source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0)
    CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
    CGEvent.tapEnable(tap: tap, enable: true)
    health(true)
  }
}
/// The only input this helper sends: real HID events aimed at one verified, focused window.
final class Input {
  let ax: Accessibility
  let latch: Latch
  let fullAccess: Bool
  private let source = CGEventSource(stateID: .privateState)
  init(ax: Accessibility, latch: Latch, fullAccess: Bool) {
    self.ax = ax
    self.latch = latch
    self.fullAccess = fullAccess
  }

  private func pause(_ seconds: Double) { Thread.sleep(forTimeInterval: seconds) }
  private func post(_ event: CGEvent?) throws {
    guard let event = event else { throw Refusal("event_creation_failed") }
    event.post(tap: .cghidEventTap)
  }
  private func validPoint(_ point: CGPoint, _ target: WindowTarget) throws {
    guard point.x.isFinite, point.y.isFinite, target.frame.contains(point) else {
      throw Refusal("point_outside_window")
    }
  }
  /// Front-most visible window at the point; refuse if it belongs to this helper (its own prompts).
  private func guardSelfApproval(_ point: CGPoint) throws {
    guard !fullAccess else { return }
    let rows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    for row in rows {
      guard (row[kCGWindowLayer as String] as? Int ?? 0) >= 0,
        (row[kCGWindowAlpha as String] as? Double ?? 1) > 0,
        let bounds = row[kCGWindowBounds as String] as? NSDictionary,
        let frame = CGRect(dictionaryRepresentation: bounds), frame.contains(point)
      else { continue }
      if let owner = row[kCGWindowOwnerPID as String] as? Int32, owner == ProcessInfo.processInfo.processIdentifier {
        // The pointer overlay is ours too, but it ignores mouse events; look past it.
        if let number = row[kCGWindowNumber as String] as? Int, CursorOverlay.isOverlayWindow(number) { continue }
        throw Refusal("point_on_computer_use_prompt")
      }
      return
    }
  }
  /// Common prologue: latch, focus, verify, self-approval guard for pointer actions.
  private func prepare(_ target: WindowTarget, id: String, point: CGPoint? = nil) throws {
    try latch.check(id)
    try ax.focus(target)
    try ax.verify(target)
    if let point = point { try guardSelfApproval(point) }
  }
  private func mouseEvent(_ type: CGEventType, _ point: CGPoint, _ button: CGMouseButton) -> CGEvent? {
    CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: button)
  }

  func click(at point: CGPoint, button: String, count: Int, target: WindowTarget, id: String) throws {
    guard let (down, up, mouse): (CGEventType, CGEventType, CGMouseButton) = [
      "left": (.leftMouseDown, .leftMouseUp, .left),
      "right": (.rightMouseDown, .rightMouseUp, .right),
      "middle": (.otherMouseDown, .otherMouseUp, .center),
    ][button], (1...3).contains(count) else { throw Refusal("invalid_arguments") }
    try validPoint(point, target)
    try prepare(target, id: id, point: point)
    CursorOverlayIntegration.show(at: point, pid: target.app.processIdentifier, label: "Click", action: .point)
    latch.beginAction(id)
    defer { latch.endAction(id) }
    try post(mouseEvent(.mouseMoved, point, .left))
    pause(0.02)
    for i in 1...count {
      try latch.check(id)
      let d = mouseEvent(down, point, mouse), u = mouseEvent(up, point, mouse)
      d?.setIntegerValueField(.mouseEventClickState, value: Int64(i))
      u?.setIntegerValueField(.mouseEventClickState, value: Int64(i))
      try post(d)
      pause(0.03)
      try post(u)
      if i < count { pause(0.06) }
    }
  }

  func drag(from: CGPoint, to: CGPoint, target: WindowTarget, id: String) throws {
    try validPoint(from, target)
    try validPoint(to, target)
    try prepare(target, id: id, point: from)
    try guardSelfApproval(to)
    CursorOverlayIntegration.show(at: from, pid: target.app.processIdentifier, label: "Drag", action: .point)
    latch.beginAction(id)
    defer { latch.endAction(id) }
    try post(mouseEvent(.mouseMoved, from, .left))
    pause(0.02)
    try post(mouseEvent(.leftMouseDown, from, .left))
    let steps = 12
    for step in 1...steps {
      try latch.check(id)
      let t = Double(step) / Double(steps)
      let p = CGPoint(x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t)
      pause(0.015)
      try post(mouseEvent(.leftMouseDragged, p, .left))
    }
    try post(mouseEvent(.leftMouseUp, to, .left))
  }

  func scroll(at point: CGPoint, direction: String, amount: Int, target: WindowTarget, id: String) throws {
    guard ["up", "down", "left", "right"].contains(direction), (1...20).contains(amount) else {
      throw Refusal("invalid_arguments")
    }
    try validPoint(point, target)
    try prepare(target, id: id, point: point)
    CursorOverlayIntegration.show(at: point, pid: target.app.processIdentifier, label: "Scroll", action: .scroll)
    latch.beginAction(id)
    defer { latch.endAction(id) }
    try post(mouseEvent(.mouseMoved, point, .left))
    pause(0.02)
    var dy: Int32 = 0, dx: Int32 = 0
    switch direction {
    case "up": dy = 3
    case "down": dy = -3
    case "left": dx = 3
    default: dx = -3
    }
    for _ in 0..<amount {
      try latch.check(id)
      try post(CGEvent(scrollWheelEvent2Source: source, units: .line, wheelCount: 2, wheel1: dy, wheel2: dx, wheel3: 0))
      pause(0.015)
    }
  }

  private func press(code: UInt16, flags: CGEventFlags = [], id: String) throws {
    guard let down = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: true),
      let up = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: false)
    else { throw Refusal("event_creation_failed") }
    down.flags = flags
    up.flags = flags
    try post(down)
    pause(0.03) // Chromium can drop a key whose up arrives with its down.
    try post(up)
  }

  func type(_ rawText: String, target: WindowTarget, id: String) throws {
    // Treat CRLF and lone CR as one Return each.
    let text = rawText.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n")
    guard text.utf16.count <= 65_536 else { throw Refusal("invalid_arguments") }
    try prepare(target, id: id)
    CursorOverlayIntegration.show(at: CGPoint(x: target.frame.midX, y: target.frame.midY),
      pid: target.app.processIdentifier, label: "Type", action: .type)
    latch.beginAction(id)
    defer { latch.endAction(id) }
    var chunk = [UniChar]()
    func flush() throws {
      guard !chunk.isEmpty else { return }
      try latch.check(id)
      guard let down = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: true),
        let up = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: false)
      else { throw Refusal("event_creation_failed") }
      down.keyboardSetUnicodeString(stringLength: chunk.count, unicodeString: chunk)
      up.keyboardSetUnicodeString(stringLength: chunk.count, unicodeString: chunk)
      try post(down)
      try post(up)
      chunk.removeAll(keepingCapacity: true)
      pause(0.008)
    }
    for unit in text.utf16 {
      if unit == 10 {
        try flush()
        try latch.check(id)
        try press(code: 36, id: id)
        pause(0.008)
        continue
      }
      chunk.append(unit)
      if chunk.count >= 20 {
        // Don't split a surrogate pair across chunks.
        if UTF16.isLeadSurrogate(unit) { continue }
        try flush()
      }
    }
    try flush()
  }

  func key(_ name: String, target: WindowTarget, id: String) throws {
    guard let (code, flags) = Policy.key(name) else { throw Refusal("unsupported_key") }
    guard !Policy.blockedShortcut(code: code, flags: flags) else { throw Refusal("shortcut_blocked") }
    try prepare(target, id: id)
    latch.beginAction(id)
    defer { latch.endAction(id) }
    try press(code: code, flags: CGEventFlags(rawValue: flags), id: id)
  }
}
