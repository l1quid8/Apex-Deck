import AppKit
import ApplicationServices
import SpikeCore

/// Tracks any in-flight global mouse button press or keyboard press so shutdown or
/// signal termination waits for the normal release (or posts one itself if the action
/// stalls), while guaranteeing exactly one release event is ever emitted per press.
final class InputPressTracker {
  struct HeldPress {
    let upType: CGEventType
    let button: CGMouseButton
    var point: CGPoint
    let clickState: Int64
    let pid: pid_t?
    let windowID: CGWindowID?
    let windowOrigin: CGPoint?
    let gestureID: Int64?
    let phase: Int64?
    let buttonNumber: Int64?
    let subtype: Int64?
    let prebuiltUp: CGEvent?
  }
  struct HeldKey {
    let keyCode: CGKeyCode
    let flags: CGEventFlags
    let unicode: [UniChar]?
    let pid: pid_t?
    let attachAuth: Bool
    let prebuiltUp: CGEvent?
  }
  enum HeldEvent {
    case mouse(HeldPress)
    case key(HeldKey)
  }

  private struct Entry {
    var event: HeldEvent
    var posted: Bool
  }

  static let shared = InputPressTracker()
  private let cond = NSCondition()
  /// Guarded separately from `cond` so a waiting `drainAndRelease` can immediately
  /// signal pending shutdown even while a drag step holds `cond` across `makeEvent`/`post`.
  private let drainLock = NSLock()
  private var drainPendingCount = 0
  private var nextToken: UInt64 = 1
  private var active = [UInt64: Entry]()
  private var claimed = [UInt64: Entry]()
  private var inFlight = 0

  private func beginDrainRequest() {
    drainLock.lock()
    drainPendingCount += 1
    drainLock.unlock()
  }

  private func endDrainRequest() {
    drainLock.lock()
    drainPendingCount = max(0, drainPendingCount - 1)
    drainLock.unlock()
  }

  private var isDrainPending: Bool {
    drainLock.lock()
    defer { drainLock.unlock() }
    return drainPendingCount > 0
  }

  @discardableResult
  func beginMouseDown(
    upType: CGEventType,
    button: CGMouseButton,
    point: CGPoint,
    clickState: Int64,
    pid: pid_t? = nil,
    windowID: CGWindowID? = nil,
    windowOrigin: CGPoint? = nil,
    gestureID: Int64? = nil,
    phase: Int64? = nil,
    buttonNumber: Int64? = nil,
    subtype: Int64? = nil,
    prebuiltUp: CGEvent? = nil,
    downPosted: Bool = true
  ) -> UInt64 {
    cond.lock(); defer { cond.unlock() }
    let token = nextToken
    nextToken += 1
    active[token] = Entry(
      event: .mouse(HeldPress(
        upType: upType,
        button: button,
        point: point,
        clickState: clickState,
        pid: pid,
        windowID: windowID,
        windowOrigin: windowOrigin,
        gestureID: gestureID,
        phase: phase,
        buttonNumber: buttonNumber,
        subtype: subtype,
        prebuiltUp: prebuiltUp
      )),
      posted: downPosted
    )
    inFlight += 1
    return token
  }

  @discardableResult
  func updateMousePoint(_ token: UInt64, point: CGPoint) -> Bool {
    guard !isDrainPending else { return false }
    cond.lock(); defer { cond.unlock() }
    guard !isDrainPending, var entry = active[token], case var .mouse(press) = entry.event else { return false }
    press.point = point
    entry.event = .mouse(press)
    active[token] = entry
    return true
  }

  /// Atomically updates the latest mouse point and executes `body` while holding
  /// the tracker lock, so `drainAndRelease` cannot emit mouse-up between checking
  /// ownership, creating the drag event, and posting it. Returns `nil` immediately
  /// if shutdown is pending (`drainAndRelease` is waiting or has already claimed the press).
  @discardableResult
  func withActiveMousePoint<T>(_ token: UInt64, point: CGPoint, _ body: () throws -> T) rethrows -> T? {
    guard !isDrainPending else { return nil }
    cond.lock()
    guard !isDrainPending, var entry = active[token], case var .mouse(press) = entry.event else {
      cond.unlock()
      return nil
    }
    press.point = point
    entry.event = .mouse(press)
    active[token] = entry
    defer { cond.unlock() }
    return try body()
  }

  @discardableResult
  func beginKeyDown(keyCode: CGKeyCode, flags: CGEventFlags, unicode: [UniChar]? = nil, pid: pid_t? = nil, attachAuth: Bool = false, prebuiltUp: CGEvent? = nil, downPosted: Bool = true) -> UInt64 {
    cond.lock(); defer { cond.unlock() }
    let token = nextToken
    nextToken += 1
    active[token] = Entry(event: .key(HeldKey(keyCode: keyCode, flags: flags, unicode: unicode, pid: pid, attachAuth: attachAuth, prebuiltUp: prebuiltUp)), posted: downPosted)
    inFlight += 1
    return token
  }

  /// Marks a previously registered pending down event as actually posted so
  /// `drainAndRelease` knows a matching fallback release is now safe and ordered.
  func markDownPosted(_ token: UInt64) {
    cond.lock()
    if active[token] != nil {
      active[token]?.posted = true
      cond.broadcast()
    }
    cond.unlock()
  }

  /// Claims ownership of a still-active press so the caller emits the release event.
  /// Returns `false` if `drainAndRelease` already claimed and released this press;
  /// the caller must NOT emit a duplicate mouse-up or key-up in that case.
  func claimRelease(_ token: UInt64) -> Bool {
    cond.lock(); defer { cond.unlock() }
    guard let entry = active.removeValue(forKey: token) else { return false }
    claimed[token] = entry
    return true
  }

  /// Marks a claimed normal release as finished so `drainAndRelease` may return.
  func finishRelease(_ token: UInt64) {
    cond.lock()
    claimed.removeValue(forKey: token)
    inFlight = max(0, inFlight - 1)
    if inFlight == 0 { cond.broadcast() }
    cond.unlock()
  }

  /// Records that a claimed release failed to create or post its up event.
  /// Restores the entry to `active` and keeps `inFlight` elevated so `isHeld`
  /// remains true and a subsequent `drainAndRelease` can retry releasing it.
  func failRelease(_ token: UInt64) {
    cond.lock()
    if let entry = claimed.removeValue(forKey: token) {
      active[token] = entry
    }
    cond.broadcast()
    cond.unlock()
  }

  /// Removes a press whose down event failed to post before reaching the system.
  func cancelBeforePost(_ token: UInt64) {
    cond.lock()
    if active.removeValue(forKey: token) != nil {
      inFlight = max(0, inFlight - 1)
      if inFlight == 0 { cond.broadcast() }
    }
    cond.unlock()
  }

  var isHeld: Bool {
    cond.lock(); defer { cond.unlock() }
    return inFlight > 0
  }

  private static func postFallback(_ event: HeldEvent) -> Bool {
    switch event {
    case .mouse(let press):
      let up: CGEvent
      if let prebuiltUp = press.prebuiltUp {
        up = prebuiltUp
      } else {
        guard let created = CGEvent(mouseEventSource: nil, mouseType: press.upType,
          mouseCursorPosition: press.point, mouseButton: press.button) else { return false }
        if let pid = press.pid,
          let windowID = press.windowID,
          let windowOrigin = press.windowOrigin,
          let gestureID = press.gestureID,
          let phase = press.phase,
          let buttonNumber = press.buttonNumber,
          let subtype = press.subtype {
          let loc = SkyLight.stampedWindowLocation(screen: press.point, windowOrigin: windowOrigin)
          SkyLight.stampMouseEvent(created, pid: pid, windowID: windowID, windowLocation: loc,
            gestureID: gestureID, phase: phase, clickState: press.clickState,
            buttonNumber: buttonNumber, subtype: subtype)
        } else {
          created.setIntegerValueField(.mouseEventClickState, value: press.clickState)
        }
        up = created
      }
      if let pid = press.pid {
        if !SkyLight.postToPid(pid, event: up, attachAuth: false) {
          up.postToPid(pid)
        }
      } else {
        up.post(tap: .cghidEventTap)
      }
      return true
    case .key(let key):
      let up: CGEvent
      if let prebuiltUp = key.prebuiltUp {
        up = prebuiltUp
      } else {
        guard let created = CGEvent(keyboardEventSource: nil, virtualKey: key.keyCode, keyDown: false) else { return false }
        created.flags = key.flags
        if let unicode = key.unicode, !unicode.isEmpty {
          created.keyboardSetUnicodeString(stringLength: unicode.count, unicodeString: unicode)
        }
        up = created
      }
      if let pid = key.pid {
        // Prebuilt up events from postKeyPair are already authenticated; don't re-auth.
        let needsAuth = key.prebuiltUp == nil && key.attachAuth
        if !SkyLight.postToPid(pid, event: up, attachAuth: needsAuth) {
          up.postToPid(pid)
        }
      } else {
        up.post(tap: .cghidEventTap)
      }
      return true
    }
  }

  /// Waits up to `timeout` seconds for any active press (mouse or keyboard) and any
  /// in-progress normal release to finish. If any presses are still active when the
  /// deadline expires, atomically claims them so the stalled caller skips its own up
  /// event, emits each matching fallback release once, and returns `false`.
  @discardableResult
  func drainAndRelease(timeout: TimeInterval = 0.5, poster: ((HeldEvent) -> Void)? = nil) -> Bool {
    beginDrainRequest()
    defer { endDrainRequest() }
    let deadline = Date().addingTimeInterval(max(0, timeout))
    cond.lock()
    while inFlight > 0 {
      if !cond.wait(until: deadline) { break }
    }
    if active.isEmpty {
      let clean = inFlight == 0
      cond.unlock()
      return clean
    }
    // Only emit fallback release events for presses whose down event has already
    // been posted. Pending down events stay tracked (keeping `isHeld == true` and
    // returning `false`) so a fallback up can never fire before its down event.
    let postedKeys = active.filter { $0.value.posted }.keys.sorted()
    let postedEntries = postedKeys.compactMap { key -> (UInt64, Entry)? in
      guard let entry = active.removeValue(forKey: key) else { return nil }
      return (key, entry)
    }
    cond.unlock()

    var releasedCount = 0
    var failedEntries = [(UInt64, Entry)]()
    for (key, entry) in postedEntries {
      let ok: Bool
      if let poster {
        poster(entry.event)
        ok = true
      } else {
        ok = Self.postFallback(entry.event)
      }
      if ok {
        releasedCount += 1
      } else {
        failedEntries.append((key, entry))
      }
    }

    cond.lock()
    for (key, entry) in failedEntries {
      active[key] = entry
    }
    inFlight = max(0, inFlight - releasedCount)
    if inFlight == 0 { cond.broadcast() }
    cond.unlock()
    return false
  }
}

final class ActivityTap {
  #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
  var onEscape: (() -> Void)?
  var onTapLoss: (() -> Void)?
  /// Every non-own event, reduced for Live's takeover rule. Must stay cheap: no AX, no IO.
  var onHuman: ((LiveHumanEvent) -> Void)?
  #endif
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
    if type != .mouseMoved {
      if pointer {
        for pid in under { BackgroundFocusManager.shared.release(pid: pid, sendDeactivate: false) }
      } else if let front {
        BackgroundFocusManager.shared.release(pid: front, sendDeactivate: false)
      }
    }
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
  func stopAll() {
    BackgroundFocusManager.shared.releaseAll(sendDeactivate: true)
    all { $0.stop() }
  }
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
        BackgroundFocusManager.shared.release(pid: app.processIdentifier, sendDeactivate: false)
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
          #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
          owner.onTapLoss?()
          #endif
          owner.latch.count("tapDisabled")
          owner.all { $0.event(broken: true) }
          owner.recoverTap()
        } else {
          let own = event.getIntegerValueField(.eventSourceUnixProcessID) == Int64(ProcessInfo.processInfo.processIdentifier)
          let keyboard = type == .keyDown || type == .keyUp || type == .flagsChanged
          owner.latch.count((own ? "ownTagged" : "other") + (keyboard ? "Keyboard" : "Mouse"))
          #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
          if !own, type == .keyDown, event.getIntegerValueField(.keyboardEventKeycode) == 53,
            event.getIntegerValueField(.keyboardEventAutorepeat) == 0,
            event.flags.intersection([.maskControl, .maskCommand, .maskShift, .maskAlternate]).isEmpty {
            owner.onEscape?()
          }
          if !own, let hook = owner.onHuman, let human = LiveHumanEvent.from(type, event) { hook(human) }
          #endif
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
/// How input reaches the target window.
enum DeliveryMode: String {
  /// Posted straight to the app's process: the person's pointer, keyboard and front app stay put.
  case background
  /// Require the foreground window. Shortcuts stay scoped to that app.
  case foreground
}

/// Sends input to one verified window. Background delivery (SkyLight, posted to the app's process)
/// is the default and never moves the pointer or changes the front app. Foreground delivery uses the
/// real pointer and keyboard and happens only when an action passes foreground: true; background
/// never quietly turns into foreground.
final class Input {
  let ax: Accessibility
  let latch: Latch
  let fullAccess: Bool
  let trace: ActionTrace?
  private let source = CGEventSource(stateID: .privateState)
  init(ax: Accessibility, latch: Latch, fullAccess: Bool, trace: ActionTrace? = nil) {
    self.ax = ax
    self.latch = latch
    self.fullAccess = fullAccess
    self.trace = trace
  }

  static let backgroundUnavailable = "background_input_unavailable; this Mac's SkyLight input functions didn't load. Pass foreground: true to use the real pointer and keyboard"
  static let backgroundNeedsWindow = "background_needs_visible_window; the window is minimized or the app is hidden. Pass foreground: true to bring it forward"
  static let backgroundFocusFailed = "background_focus_failed; macOS refused to route input to this window in the background. Pass foreground: true to use the real pointer and keyboard"

  /// Background unless foreground was asked for. Refuses rather than falling back, so the person's
  /// pointer is never taken without an agent saying so.
  static func deliveryMode(foregroundRequested: Bool, skyLightAvailable: Bool, minimized: Bool, hidden: Bool) throws -> DeliveryMode {
    if foregroundRequested { return .foreground }
    guard skyLightAvailable else { throw Refusal(backgroundUnavailable) }
    guard !minimized, !hidden else { throw Refusal(backgroundNeedsWindow) }
    return .background
  }
  /// Input goes only to a window macOS confirmed it selected (status 0). Any other status, or no
  /// SkyLight at all, means the keys could land in whichever window that app last had selected.
  static func requireBackgroundFocus(_ status: Int32?) throws {
    guard status == 0 else { throw Refusal(backgroundFocusFailed) }
  }
  /// Decided before anything touches the app, so a refusal leaves everything as it was.
  func mode(for target: WindowTarget, foreground: Bool) throws -> DeliveryMode {
    try Self.deliveryMode(foregroundRequested: foreground, skyLightAvailable: SkyLight.isAvailable,
      minimized: BackgroundSupport.isMinimized(target.window), hidden: target.app.isHidden)
  }

  private func pause(_ seconds: Double) { Thread.sleep(forTimeInterval: seconds) }
  private func postGlobal(_ event: CGEvent?) throws {
    guard let event = event else { throw Refusal("event_creation_failed") }
    #if APEX_DRIVER_PRACTICE
    throw Refusal("not_allowed")
    #else
    event.post(tap: .cghidEventTap)
    #endif
  }
  private func postBackground(_ event: CGEvent?, pid: pid_t, attachAuth: Bool) throws {
    guard let event = event else { throw Refusal("event_creation_failed") }
    if !SkyLight.postToPid(pid, event: event, attachAuth: attachAuth) {
      event.postToPid(pid)
    }
  }
  private func validPoint(_ point: CGPoint, _ target: WindowTarget) throws {
    try InputRequest.point(point, in: target.frame)
  }
  /// On-screen windows front to back, with our own click-through cursor overlay marked so the walk looks past it.
  static func windowRows() -> [LiveClickAt.WindowRow] {
    let own = ProcessInfo.processInfo.processIdentifier
    let rows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    var count: UInt32 = 0
    var ids = [CGDirectDisplayID](repeating: 0, count: 16)
    CGGetActiveDisplayList(16, &ids, &count)
    let displays = ids.prefix(Int(count)).map { CGDisplayBounds($0) }
    return rows.compactMap { row in
      guard let bounds = row[kCGWindowBounds as String] as? NSDictionary, let frame = CGRect(dictionaryRepresentation: bounds)
      else { return nil }
      let number = row[kCGWindowNumber as String] as? Int ?? -1
      let pid = row[kCGWindowOwnerPID as String] as? Int32 ?? -1
      return LiveClickAt.WindowRow(number: number, pid: pid, layer: row[kCGWindowLayer as String] as? Int ?? 0,
        alpha: row[kCGWindowAlpha as String] as? Double ?? 1, frame: frame,
        isOverlay: pid == own && CursorOverlay.isOverlayWindow(number),
        passesThrough: row[kCGWindowOwnerName as String] as? String == "Dock" && (row[kCGWindowLayer as String] as? Int) == 20
          && displays.contains(frame))
    }
  }
  /// Front-most visible window at the point; refuse if it belongs to this helper (its own prompts).
  private func guardSelfApproval(_ point: CGPoint) throws {
    guard !fullAccess else { return }
    if let front = LiveClickAt.frontWindow(at: point, rows: Self.windowRows()),
      front.pid == ProcessInfo.processInfo.processIdentifier { throw Refusal("point_on_computer_use_prompt") }
  }
  /// Pixel ownership for a click or wheel event on a screenshot pixel: the first window at the point (front to
  /// back, past our cursor overlay) must be the bound window. Run right before every press.
  static func requireTopWindow(at point: CGPoint, windowID: CGWindowID) throws {
    try LiveClickAt.requireOwner(point, windowID: Int(windowID), rows: windowRows())
  }
  /// Common prologue. Background: verify, then make the window key for input without raising it.
  /// Foreground: bring the window in front, verify, and guard this helper's own prompts.
  private func prepare(_ target: WindowTarget, id: String, points: [CGPoint] = [], mode: DeliveryMode, beforeFocus: () throws -> Void = {}) throws {
    try latch.check(id)
    switch mode {
    case .background:
      try ax.verify(target)
      // Background events go only to the target process, so only the helper itself can be its own prompt.
      if !fullAccess && target.app.processIdentifier == ProcessInfo.processInfo.processIdentifier {
        throw Refusal("point_on_computer_use_prompt")
      }
      try beforeFocus()
      try Self.requireBackgroundFocus(
        BackgroundFocusManager.shared.activate(pid: target.app.processIdentifier, windowID: target.windowID)
      )
      pause(0.05) // let AppKit/Chromium update key-window routing
    case .foreground:
      BackgroundFocusManager.shared.release(pid: target.app.processIdentifier, sendDeactivate: false)
      try ax.focus(target)
      try ax.verify(target)
      for point in points { try guardSelfApproval(point) }
    }
  }
  private func mouseEvent(_ type: CGEventType, _ point: CGPoint, _ button: CGMouseButton) -> CGEvent? {
    let event = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: button)
    event?.flags = []
    return event
  }

  // A separate, move-only player preview. Both system input layers must
  // be neutral. This path never brings an app forward or posts a button.
  static func idlePointer(_ point: CGPoint? = nil,
    location: () -> CGPoint? = { CGEvent(source:nil)?.location },
    flags: (CGEventSourceStateID) -> CGEventFlags = CGEventSource.flagsState,
    down: (CGEventSourceStateID,CGMouseButton) -> Bool = { CGEventSource.buttonState($0,button:$1) }) -> Bool {
    let modifiers: CGEventFlags = [.maskCommand,.maskControl,.maskAlternate,.maskShift,.maskSecondaryFn]
    guard [CGEventSourceStateID.combinedSessionState,.hidSystemState].allSatisfy({ source in
      flags(source).intersection(modifiers).isEmpty &&
        [CGMouseButton.left,.right,.center].allSatisfy { !down(source,$0) }
    }) else { return false }
    guard let point else { return true }
    guard let actual = location() else { return false }
    return abs(point.x-actual.x) <= 0.5 && abs(point.y-actual.y) <= 0.5
  }

  /// Querying the HID and session state may take time. Check the live fence
  /// again *after* those reads, then mark only the event about to go out.
  static func commitPointer(idle: () -> Bool, finalCheck: () throws -> Void, willSend: () throws -> Void) throws {
    guard idle() else { throw Refusal("target_changed") }
    try finalCheck()
    try willSend()
  }

  #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
  /// Only the window-local mouse events carry the disposition. Never
  /// hold a modifier, send a shortcut, move the pointer or post globally.
  static func activeTabEvents(at point: CGPoint) throws -> (down: CGEvent,up: CGEvent) {
    guard point.x.isFinite, point.y.isFinite, point != CGPoint(x:-1,y:-1),
      let source = CGEventSource(stateID:.privateState),
      let down = CGEvent(mouseEventSource:source,mouseType:.leftMouseDown,mouseCursorPosition:point,mouseButton:.left),
      let up = CGEvent(mouseEventSource:source,mouseType:.leftMouseUp,mouseCursorPosition:point,mouseButton:.left)
    else { throw Refusal("event_creation_failed") }
    down.flags = [.maskCommand,.maskShift]
    up.flags = down.flags
    return (down,up)
  }

  func openActiveTab(at point: CGPoint, target: WindowTarget, id: String,
    beforeDown: () throws -> Void) throws {
    try validPoint(point,target)
    try ax.verify(target)
    try guardSelfApproval(point)
    let pair = try Self.activeTabEvents(at:point)
    let location = SkyLight.stampedWindowLocation(screen:point,windowOrigin:target.frame.origin)
    try SkyLight.postWindowClick(target.app.processIdentifier,windowID:target.windowID,
      location:location,down:pair.down,up:pair.up) {
      guard target.app.isActive, Self.idlePointer(), pair.down.flags == [.maskCommand,.maskShift],
        pair.up.flags == pair.down.flags else { throw Refusal("target_changed") }
      try latch.check(id)
      try beforeDown()
    }
  }

  func revealPlayer(at point: CGPoint, target: WindowTarget, id: String,
    beforePost: () throws -> Void) throws {
    try validPoint(point,target)
    try ax.verify(target)
    try guardSelfApproval(point)
    guard let event = mouseEvent(.mouseMoved,point,.left), Self.idlePointer() else { throw Refusal("target_changed") }
    try latch.check(id)
    try beforePost()
    try postGlobal(event)
    trace?.mark(.move)
    pause(0.02)
  }
  #endif

  /// `beforePost` (ApexDriver Live) runs after the window is prepared and immediately before the first event, and
  /// with the real pointer again right before every press; it throws to send nothing more.
  /// `willPress` records the actual down event after the move and all checks, excluding any primer.
  func click(at point: CGPoint, button: String, count: Int, target: WindowTarget, id: String, mode: DeliveryMode,
    keepPointer: Bool = false, keepFocus: Bool = false, finalCheck: () throws -> Void = { throw Refusal("target_changed") },
    willPress: () throws -> Void = {}, beforePost: () throws -> Void = {}) throws {
    guard let (down, up, mouse, buttonNumber): (CGEventType, CGEventType, CGMouseButton, Int64) = [
      "left": (.leftMouseDown, .leftMouseUp, .left, 0),
      "right": (.rightMouseDown, .rightMouseUp, .right, 1),
      "middle": (.otherMouseDown, .otherMouseUp, .center, 2),
    ][button] else { throw Refusal("invalid_arguments") }
    try InputRequest.click(button: button, count: count)
    try validPoint(point, target)
    if keepPointer || keepFocus {
      guard mode == .foreground, count == 1, mouse == .left, Self.idlePointer(keepPointer ? point : nil)
      else { throw Refusal("target_changed") }
      try ax.verify(target)
      try guardSelfApproval(point)
    } else {
      try ActionTrace.span(trace, .inputPrepare) { try prepare(target, id: id, points: [point], mode: mode) }
    }
    CursorOverlayIntegration.show(at: point, pid: target.app.processIdentifier, label: "Click", action: .point)
    latch.beginAction(id)
    defer { latch.endAction(id) }
    try beforePost()
    if mode == .background {
      let pid = target.app.processIdentifier
      let gestureID = SkyLight.nextGestureID()
      let steps = SkyLight.backgroundClickPlan(screen: point, windowOrigin: target.frame.origin,
        buttonNumber: buttonNumber, count: count)
      try Self.deliverBackgroundClick(
        steps: steps,
        downType: down,
        upType: up,
        mouseButton: mouse,
        pid: pid,
        windowID: target.windowID,
        windowOrigin: target.frame.origin,
        gestureID: gestureID,
        makeEvent: { type, pt, btn in self.mouseEvent(type, pt, btn) },
        post: { ev in try self.postBackground(ev, pid: pid, attachAuth: false) },
        check: { try self.latch.check(id) },
        willPress: willPress,
        markTrace: { kind, n in
          guard let trace = self.trace else { return }
          switch kind {
          case .move: trace.mark(.move)
          case .primerDown: trace.mark(.primerDown)
          case .primerUp: trace.mark(.primerUp)
          case .down: trace.mark(.pointerDown, n: n)
          case .up: trace.mark(.pointerUp, n: n)
          }
        },
        pause: self.pause
      )
      return
    }
    var activeClickToken: UInt64?
    try Self.pointerClick(count: count,
      move: {
        if keepPointer {
          guard Self.idlePointer(point) else { throw Refusal("target_changed") }
          return
        }
        try postGlobal(mouseEvent(.mouseMoved, point, .left))
        trace?.mark(.move)
      },
      beforePress: {
        try latch.check(id)
        try beforePost()
      },
      press: { i in
        guard let d = mouseEvent(down, point, mouse) else { throw Refusal("event_creation_failed") }
        d.setIntegerValueField(.mouseEventClickState, value: Int64(i))
        if keepPointer || keepFocus {
          try Self.commitPointer(idle:{ Self.idlePointer(point) },finalCheck:finalCheck,willSend:willPress)
        } else { try willPress() }
        let token = InputPressTracker.shared.beginMouseDown(upType: up, button: mouse, point: point, clickState: Int64(i), downPosted: false)
        do {
          try postGlobal(d)
          InputPressTracker.shared.markDownPosted(token)
          activeClickToken = token
        } catch {
          InputPressTracker.shared.cancelBeforePost(token)
          throw error
        }
        trace?.mark(.pointerDown, n: i)
      },
      release: { i in
        guard let token = activeClickToken else { return }
        activeClickToken = nil
        guard InputPressTracker.shared.claimRelease(token) else { return }
        var sent = false
        defer {
          if sent { InputPressTracker.shared.finishRelease(token) } else { InputPressTracker.shared.failRelease(token) }
        }
        let u = mouseEvent(up, point, mouse)
        u?.setIntegerValueField(.mouseEventClickState, value: Int64(i))
        try postGlobal(u)
        sent = true
        trace?.mark(.pointerUp, n: i)
      },
      pause: pause)
  }

  /// Background click loop with full InputPressTracker ownership for both primer
  /// and real presses so shutdown waits for or releases mouse-down once, ordered
  /// strictly after down is posted.
  static func deliverBackgroundClick(
    steps: [SkyLight.ClickStep],
    downType: CGEventType,
    upType: CGEventType,
    mouseButton: CGMouseButton,
    pid: pid_t,
    windowID: CGWindowID,
    windowOrigin: CGPoint,
    gestureID: Int64,
    makeEvent: (CGEventType, CGPoint, CGMouseButton) -> CGEvent?,
    post: (CGEvent) throws -> Void,
    check: () throws -> Void,
    willPress: () throws -> Void = {},
    markTrace: (SkyLight.ClickStepKind, Int) -> Void = { _, _ in },
    pause: (Double) -> Void,
    tracker: InputPressTracker = .shared
  ) throws {
    var activeToken: UInt64?
    var heldMeta: (eventType: CGEventType, button: CGMouseButton, step: SkyLight.ClickStep)?
    defer {
      if let token = activeToken, let held = heldMeta {
        activeToken = nil
        heldMeta = nil
        if tracker.claimRelease(token) {
          var sent = false
          defer {
            if sent { tracker.finishRelease(token) } else { tracker.failRelease(token) }
          }
          if let upEv = makeEvent(held.eventType, held.step.screenPoint, held.button) {
            SkyLight.stampMouseEvent(upEv, pid: pid, windowID: windowID, windowLocation: held.step.windowLocation,
              gestureID: gestureID, phase: 3, clickState: held.step.clickState,
              buttonNumber: held.step.buttonNumber, subtype: held.step.subtype)
            if (try? post(upEv)) != nil {
              sent = true
            }
          }
        }
      }
    }
    for step in steps {
      try check()
      let (eventType, cgButton): (CGEventType, CGMouseButton)
      switch step.kind {
      case .move: (eventType, cgButton) = (.mouseMoved, .left)
      case .primerDown: (eventType, cgButton) = (.leftMouseDown, .left)
      case .primerUp: (eventType, cgButton) = (.leftMouseUp, .left)
      case .down: (eventType, cgButton) = (downType, mouseButton)
      case .up: (eventType, cgButton) = (upType, mouseButton)
      }
      guard let ev = makeEvent(eventType, step.screenPoint, cgButton) else { throw Refusal("event_creation_failed") }
      SkyLight.stampMouseEvent(ev, pid: pid, windowID: windowID, windowLocation: step.windowLocation,
        gestureID: gestureID, phase: step.phase, clickState: step.clickState,
        buttonNumber: step.buttonNumber, subtype: step.subtype)
      switch step.kind {
      case .primerDown, .down:
        let isReal = step.kind == .down
        let releaseType: CGEventType = isReal ? upType : .leftMouseUp
        let releaseButton: CGMouseButton = isReal ? mouseButton : .left
        if isReal { try willPress() }
        let token = tracker.beginMouseDown(
          upType: releaseType,
          button: releaseButton,
          point: step.screenPoint,
          clickState: step.clickState,
          pid: pid,
          windowID: windowID,
          windowOrigin: windowOrigin,
          gestureID: gestureID,
          phase: 3,
          buttonNumber: step.buttonNumber,
          subtype: step.subtype,
          downPosted: false
        )
        do {
          try post(ev)
          tracker.markDownPosted(token)
          activeToken = token
          heldMeta = (releaseType, releaseButton, step)
        } catch {
          tracker.cancelBeforePost(token)
          throw error
        }
      case .primerUp, .up:
        if let token = activeToken {
          activeToken = nil
          heldMeta = nil
          guard tracker.claimRelease(token) else { return }
          var sent = false
          defer {
            if sent { tracker.finishRelease(token) } else { tracker.failRelease(token) }
          }
          try post(ev)
          sent = true
        } else {
          try post(ev)
        }
      case .move:
        try post(ev)
      }
      markTrace(step.kind, Int(step.clickState))
      if step.delayAfterSeconds > 0 { pause(step.delayAfterSeconds) }
    }
  }

  /// Background drag loop with full InputPressTracker ownership for both primer
  /// and main drag presses so shutdown waits for or releases mouse-down once,
  /// ordered strictly after down is posted.
  static func deliverBackgroundDrag(
    from: CGPoint,
    to: CGPoint,
    steps: Int = 12,
    pid: pid_t,
    windowID: CGWindowID,
    windowOrigin: CGPoint,
    gestureID: Int64,
    makeEvent: (CGEventType, CGPoint, CGMouseButton) -> CGEvent?,
    post: (CGEvent) throws -> Void,
    check: () throws -> Void,
    pause: (Double) -> Void,
    tracker: InputPressTracker = .shared
  ) throws {
    func send(_ type: CGEventType, at p: CGPoint, phase: Int64, clickState: Int64, subtype: Int64) throws {
      guard let ev = makeEvent(type, p, .left) else { throw Refusal("event_creation_failed") }
      let loc = SkyLight.stampedWindowLocation(screen: p, windowOrigin: windowOrigin)
      SkyLight.stampMouseEvent(ev, pid: pid, windowID: windowID, windowLocation: loc,
        gestureID: gestureID, phase: phase, clickState: clickState, buttonNumber: 0, subtype: subtype)
      try post(ev)
    }
    func releaseTracked(_ token: inout UInt64?, at p: CGPoint, phase: Int64, subtype: Int64) throws {
      guard let current = token else { return }
      token = nil
      guard tracker.claimRelease(current) else { return }
      var sent = false
      defer {
        if sent { tracker.finishRelease(current) } else { tracker.failRelease(current) }
      }
      try send(.leftMouseUp, at: p, phase: phase, clickState: 1, subtype: subtype)
      sent = true
    }

    let offScreen = CGPoint(x: -1, y: -1)
    try send(.mouseMoved, at: from, phase: 2, clickState: 0, subtype: 3)
    pause(0.015)

    // Primer press at (-1, -1)
    var primerToken: UInt64?
    defer {
      if let current = primerToken {
        primerToken = nil
        if tracker.claimRelease(current) {
          var sent = false
          defer {
            if sent { tracker.finishRelease(current) } else { tracker.failRelease(current) }
          }
          if (try? send(.leftMouseUp, at: offScreen, phase: 2, clickState: 1, subtype: 3)) != nil {
            sent = true
          }
        }
      }
    }
    let pToken = tracker.beginMouseDown(
      upType: .leftMouseUp,
      button: .left,
      point: offScreen,
      clickState: 1,
      pid: pid,
      windowID: windowID,
      windowOrigin: windowOrigin,
      gestureID: gestureID,
      phase: 2,
      buttonNumber: 0,
      subtype: 3,
      downPosted: false
    )
    do {
      try send(.leftMouseDown, at: offScreen, phase: 1, clickState: 1, subtype: 3)
      tracker.markDownPosted(pToken)
      primerToken = pToken
    } catch {
      tracker.cancelBeforePost(pToken)
      throw error
    }
    pause(0.001)
    try releaseTracked(&primerToken, at: offScreen, phase: 2, subtype: 3)
    pause(0.100)
    try check()

    // Main drag press
    var dragToken: UInt64?
    var lastPoint = from
    defer {
      if let current = dragToken {
        dragToken = nil
        if tracker.claimRelease(current) {
          var sent = false
          defer {
            if sent { tracker.finishRelease(current) } else { tracker.failRelease(current) }
          }
          if (try? send(.leftMouseUp, at: lastPoint, phase: 3, clickState: 1, subtype: 0)) != nil {
            sent = true
          }
        }
      }
    }
    let dToken = tracker.beginMouseDown(
      upType: .leftMouseUp,
      button: .left,
      point: from,
      clickState: 1,
      pid: pid,
      windowID: windowID,
      windowOrigin: windowOrigin,
      gestureID: gestureID,
      phase: 3,
      buttonNumber: 0,
      subtype: 0,
      downPosted: false
    )
    do {
      try send(.leftMouseDown, at: from, phase: 3, clickState: 1, subtype: 0)
      tracker.markDownPosted(dToken)
      dragToken = dToken
    } catch {
      tracker.cancelBeforePost(dToken)
      throw error
    }
    pause(0.030)
    for step in 1...steps {
      try check()
      let t = Double(step) / Double(steps)
      let p = CGPoint(x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t)
      lastPoint = p
      let posted = try tracker.withActiveMousePoint(dToken, point: p) {
        try send(.leftMouseDragged, at: p, phase: 3, clickState: 1, subtype: 0)
      }
      guard posted != nil else {
        dragToken = nil
        return
      }
      pause(step == steps ? 0.050 : 0.015)
    }
    lastPoint = to
    guard tracker.updateMousePoint(dToken, point: to) else {
      dragToken = nil
      return
    }
    try releaseTracked(&dragToken, at: to, phase: 3, subtype: 0)
  }

  /// The real-pointer half of `click`: move, let the pointer settle, then press and release `count` times.
  /// `beforePress` runs right before every press, after the pause in front of it: a global press goes to whatever
  /// is under the pointer, and another app coming forward in those 20 ms would take the click (review of 86083a27).
  /// Nothing runs between a press and its release, so a button is never left held down.
  static func pointerClick(count: Int, move: () throws -> Void, beforePress: () throws -> Void,
    press: (Int) throws -> Void, release: (Int) throws -> Void, pause: (Double) -> Void) throws {
    try move()
    pause(0.02)
    for i in 1...count {
      try beforePress()
      try press(i)
      pause(0.03)
      try release(i)
      if i < count { pause(0.06) }
    }
  }

  func drag(from: CGPoint, to: CGPoint, target: WindowTarget, id: String, mode: DeliveryMode) throws {
    try validPoint(from, target)
    try validPoint(to, target)
    try prepare(target, id: id, points: [from, to], mode: mode)
    CursorOverlayIntegration.show(at: from, pid: target.app.processIdentifier, label: "Drag", action: .point)
    latch.beginAction(id)
    defer { latch.endAction(id) }
    let steps = 12
    if mode == .background {
      let pid = target.app.processIdentifier
      let gestureID = SkyLight.nextGestureID()
      try Self.deliverBackgroundDrag(
        from: from,
        to: to,
        steps: steps,
        pid: pid,
        windowID: target.windowID,
        windowOrigin: target.frame.origin,
        gestureID: gestureID,
        makeEvent: { type, pt, btn in self.mouseEvent(type, pt, btn) },
        post: { ev in try self.postBackground(ev, pid: pid, attachAuth: false) },
        check: { try self.latch.check(id) },
        pause: self.pause
      )
      return
    }
    try postGlobal(mouseEvent(.mouseMoved, from, .left))
    pause(0.02)
    var fgToken: UInt64?
    var fgPoint = from
    defer {
      if let token = fgToken {
        fgToken = nil
        if InputPressTracker.shared.claimRelease(token) {
          var sent = false
          defer {
            if sent { InputPressTracker.shared.finishRelease(token) } else { InputPressTracker.shared.failRelease(token) }
          }
          if (try? postGlobal(mouseEvent(.leftMouseUp, fgPoint, .left))) != nil {
            sent = true
          }
        }
      }
    }
    let token = InputPressTracker.shared.beginMouseDown(upType: .leftMouseUp, button: .left, point: from, clickState: 1, downPosted: false)
    do {
      try postGlobal(mouseEvent(.leftMouseDown, from, .left))
      InputPressTracker.shared.markDownPosted(token)
      fgToken = token
    } catch {
      InputPressTracker.shared.cancelBeforePost(token)
      throw error
    }
    for step in 1...steps {
      try latch.check(id)
      let t = Double(step) / Double(steps)
      let p = CGPoint(x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t)
      fgPoint = p
      pause(0.015)
      let posted = try InputPressTracker.shared.withActiveMousePoint(token, point: p) {
        try postGlobal(mouseEvent(.leftMouseDragged, p, .left))
      }
      guard posted != nil else {
        fgToken = nil
        return
      }
    }
    fgPoint = to
    if let token = fgToken {
      fgToken = nil
      if InputPressTracker.shared.claimRelease(token) {
        var sent = false
        defer {
          if sent { InputPressTracker.shared.finishRelease(token) } else { InputPressTracker.shared.failRelease(token) }
        }
        try postGlobal(mouseEvent(.leftMouseUp, to, .left))
        sent = true
      }
    }
  }

  /// `beforePost` (ApexDriver Live) runs immediately before the pointer move and before every wheel event; it throws
  /// to send nothing more. `willScroll` records only the wheel events.
  func scroll(at point: CGPoint, direction: String, amount: Int, target: WindowTarget, id: String, mode: DeliveryMode,
    willScroll: () -> Void = {}, beforePost: () throws -> Void = {}) throws {
    try InputRequest.scroll(direction: direction, amount: amount)
    try validPoint(point, target)
    try prepare(target, id: id, points: [point], mode: mode)
    CursorOverlayIntegration.show(at: point, pid: target.app.processIdentifier, label: "Scroll", action: .scroll)
    latch.beginAction(id)
    defer { latch.endAction(id) }
    try beforePost()
    var dy: Int32 = 0, dx: Int32 = 0
    switch direction {
    case "up": dy = 3
    case "down": dy = -3
    case "left": dx = 3
    default: dx = -3
    }
    if mode == .background {
      let pid = target.app.processIdentifier
      let stamped = SkyLight.stampedWindowLocation(screen: point, windowOrigin: target.frame.origin)
      if let move = mouseEvent(.mouseMoved, point, .left) {
        SkyLight.stampMouseEvent(move, pid: pid, windowID: target.windowID, windowLocation: stamped,
          gestureID: SkyLight.nextGestureID(), phase: 2, clickState: 0, buttonNumber: 0, subtype: 3)
        try postBackground(move, pid: pid, attachAuth: false)
        pause(0.015)
      }
      for _ in 0..<amount {
        try latch.check(id)
        try beforePost()
        guard let ev = CGEvent(scrollWheelEvent2Source: source, units: .line, wheelCount: 2, wheel1: dy, wheel2: dx, wheel3: 0) else {
          throw Refusal("event_creation_failed")
        }
        ev.flags = []
        SkyLight.stampScrollEvent(ev, pid: pid, windowID: target.windowID, screenPoint: point, windowLocation: stamped)
        willScroll()
        try postBackground(ev, pid: pid, attachAuth: false)
        pause(0.025)
      }
      return
    }
    try postGlobal(mouseEvent(.mouseMoved, point, .left))
    pause(0.02)
    for _ in 0..<amount {
      try latch.check(id)
      try beforePost()
      let event = CGEvent(scrollWheelEvent2Source: source, units: .line, wheelCount: 2, wheel1: dy, wheel2: dx, wheel3: 0)
      willScroll()
      try postGlobal(event)
      pause(0.015)
    }
  }

  static func keyPair(code: UInt16, flags: CGEventFlags, source: CGEventSource?, mode: DeliveryMode) throws -> (CGEvent,CGEvent) {
    guard let down = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: true),
      let up = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: false)
    else { throw Refusal("event_creation_failed") }
    down.flags = flags
    // Some apps latch Command on background release. A foreground
    // shortcut must release all its own flags, without a modifier event.
    up.flags = mode == .background ? flags.subtracting(.maskCommand) : []
    return (down,up)
  }

  static func keyboardIdle(_ code: UInt16, flags: (CGEventSourceStateID) -> CGEventFlags = CGEventSource.flagsState,
    down: (CGEventSourceStateID,CGKeyCode) -> Bool = { CGEventSource.keyState($0,key:$1) }) -> Bool {
    let modifiers: CGEventFlags = [.maskCommand,.maskControl,.maskAlternate,.maskShift,.maskSecondaryFn]
    return [CGEventSourceStateID.combinedSessionState,.hidSystemState].allSatisfy {
      flags($0).intersection(modifiers).isEmpty && !down($0,code)
    }
  }

  /// Authentication may block. Check the keyboard, responder and the
  /// delivery fence inside the pair's last pre-down callback. No global
  /// shortcut or modifier event is posted, even on an unavailable route.
  static func shortcut(_ pid: pid_t, down: CGEvent, up: CGEvent, idle: () -> Bool,
    front: () -> Bool, beforePost: () throws -> Void, finalCheck: () throws -> Void,
    pair: @escaping (pid_t,CGEvent,CGEvent,() throws -> Void) throws -> Void = SkyLight.postKeyPair) throws {
    try pair(pid,down,up) {
      guard idle(), front() else { throw Refusal("foreground_keyboard_busy") }
      // The caller's last check includes the delivery fence and window
      // ownership after slow reads. Do not introduce a new AX wait after it.
      try beforePost()
      guard front(), idle() else { throw Refusal("foreground_keyboard_busy") }
      try finalCheck()
    }
  }

  private func press(code: UInt16, flags: CGEventFlags = [], pid: pid_t, mode: DeliveryMode,
    beforePost: () throws -> Void = {}, finalCheck: () throws -> Void = {}) throws {
    let (down,up) = try Self.keyPair(code:code,flags:flags,source:source,mode:mode)
    let upFlags = up.flags
    if mode == .background {
      try beforePost()
      let token = InputPressTracker.shared.beginKeyDown(keyCode: code, flags: upFlags, pid: pid, attachAuth: true, downPosted: false)
      var posted = false
      defer {
        if posted, InputPressTracker.shared.claimRelease(token) {
          defer { InputPressTracker.shared.finishRelease(token) }
          try? postBackground(up, pid: pid, attachAuth: true)
        }
      }
      do {
        try postBackground(down, pid: pid, attachAuth: true)
        InputPressTracker.shared.markDownPosted(token)
        posted = true
      } catch {
        InputPressTracker.shared.cancelBeforePost(token)
        throw error
      }
      pause(0.012)
      if InputPressTracker.shared.claimRelease(token) {
        defer { InputPressTracker.shared.finishRelease(token) }
        posted = false
        try postBackground(up, pid: pid, attachAuth: true)
      } else {
        posted = false
      }
      return
    }
    if !flags.isEmpty {
      #if APEX_DRIVER_PRACTICE
      throw Refusal("not_allowed")
      #else
      try Self.shortcut(pid,down:down,up:up,idle:{ Self.keyboardIdle(code) },
        front:{ NSWorkspace.shared.frontmostApplication?.processIdentifier == pid },beforePost:beforePost,finalCheck:finalCheck)
      return
      #endif
    }
    try beforePost()
    let token = InputPressTracker.shared.beginKeyDown(keyCode: code, flags: upFlags, downPosted: false)
    var posted = false
    defer {
      if posted, InputPressTracker.shared.claimRelease(token) {
        defer { InputPressTracker.shared.finishRelease(token) }
        try? postGlobal(up)
      }
    }
    do {
      try postGlobal(down)
      InputPressTracker.shared.markDownPosted(token)
      posted = true
    } catch {
      InputPressTracker.shared.cancelBeforePost(token)
      throw error
    }
    pause(0.03) // Chromium can drop a key whose up arrives with its down.
    if InputPressTracker.shared.claimRelease(token) {
      defer { InputPressTracker.shared.finishRelease(token) }
      posted = false
      try postGlobal(up)
    } else {
      posted = false
    }
  }

  /// Route once. Focus recovery is allowed only before selection or typing.
  /// Never use the clipboard or global shortcuts to replace the old value.
  func enter(_ driver: ApexDriver, ref: ElementRef, target: WindowTarget, id: String,
    check: () throws -> Void) throws -> String {
    var clicked = false
    do {
      let result = try performEntry(driver, ref: ref, target: target, id: id, clicked: &clicked, check: check)
      return clicked ? "focus_click=posted " + result : result
    } catch let error as Refusal where clicked {
      // A field click can trigger an app handler even when no key followed.
      let warning = error.code.contains("retry=unsafe") ? "" : "; retry=unsafe; read_screen before continuing"
      throw Refusal(error.code + "; focus_click=posted" + warning)
    }
  }

  private func performEntry(_ driver: ApexDriver, ref: ElementRef, target: WindowTarget, id: String,
    clicked: inout Bool, check: () throws -> Void) throws -> String {
    let owner = target.app.processIdentifier
    let mode = try mode(for: target, foreground: false)
    guard SkyLight.isKeyboardAuthAvailable else { throw Refusal("background_keyboard_auth_unavailable") }
    let field = try ax.entryField(target, ref, focused: false)
    guard let original = string(field, kAXValueAttribute), Array(original.utf16).hashValue == ref.valueHash
    else { throw Refusal("field_value_changed; read_screen again") }
    guard !original.utf16.elementsEqual(driver.text.utf16) else { throw Refusal("field_already_matches; no keys sent") }
    try prepare(target, id: id, mode: mode, beforeFocus: check)
    let root = AXUIElementCreateApplication(owner)
    let events = EntryEvents(root: root, field: field)
    func unchanged(focused: Bool) throws {
      try check()
      _ = try ax.entryField(target, ref, focused: focused)
      guard let current = string(field, kAXValueAttribute), current.utf16.elementsEqual(original.utf16)
      else { throw Refusal("field_value_changed; read_screen again") }
      try check()
    }
    func set(_ attribute: String, _ value: CFTypeRef, focused: Bool) throws {
      try unchanged(focused: focused)
      let result = AXUIElementSetAttributeValue(field, attribute as CFString, value)
      guard result == .success else { throw axRefusal("field_preparation_failed", result) }
    }
    func focus() throws -> ApexDriver.Focus {
      try check()
      return ax.entryFocus(root: root, window: target.window, field: field)
    }
    try ApexDriver.acquireFocus(read: focus, request: {
      try set(kAXFocusedAttribute, kCFBooleanTrue, focused: false)
    }, recover: {
      // A fresh Electron renderer can report AXFocused on the field while
      // its application still has neither a focused window nor a responder.
      guard ElectronAccess.bundled(target.app) else { throw Refusal("field_focus_changed") }
      let point = CGPoint(x: ref.frame.midX, y: ref.frame.midY)
      try validPoint(point, target)
      guard let down = mouseEvent(.leftMouseDown, point, .left),
        let up = mouseEvent(.leftMouseUp, point, .left) else { throw Refusal("event_creation_failed") }
      guard point != CGPoint(x: -1, y: -1) else { throw Refusal("field_focus_changed") }
      let location = SkyLight.stampedWindowLocation(screen: point, windowOrigin: target.frame.origin)
      try SkyLight.postWindowClick(owner, windowID: target.windowID, location: location, down: down, up: up) {
        try check()
        try ax.verify(target)
        _ = try self.mode(for: target, foreground: false)
        try unchanged(focused: false)
        var hit: AXUIElement?
        guard windowNumber(target.window) == target.windowID,
          attr(field, kAXFocusedAttribute) as? Bool == true, try focus() == .absent
        else { throw Refusal("field_focus_changed") }
        guard AXUIElementCopyElementAtPosition(root, Float(point.x), Float(point.y), &hit) == .success,
          same(hit, field) else { throw Refusal("field_hit_unverified") }
        try check()
      }
      clicked = true
      try check()
      try ax.verify(target)
      try unchanged(focused: false)
    }, wait: events.wait)
    var range = CFRange(location: 0, length: original.utf16.count)
    guard let selection = AXValueCreate(.cfRange, &range) else { throw Refusal("invalid_selection") }
    try set(kAXSelectedTextRangeAttribute, selection, focused: true)

    func inspect() throws -> ApexDriver.State {
      try check()
      _ = try ax.entryField(target, ref, focused: true)
      guard let value = string(field, kAXValueAttribute), let caret = selectedRange(field) else {
        throw Refusal("field_not_readable")
      }
      try check()
      return ApexDriver.State(value: value, selection: NSRange(location: caret.location, length: caret.length))
    }
    return try driver.replace(original: original, inspect: inspect, post: { key, expected in
      let code: CGKeyCode = key == .enter ? 36 : 0
      guard let down = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: true),
        let up = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: false)
      else { throw Refusal("event_creation_failed") }
      for event in [down, up] {
        event.flags = []
        if case let .text(chunk) = key {
          event.keyboardSetUnicodeString(stringLength: chunk.count, unicodeString: chunk)
        }
      }
      try SkyLight.postKeyPair(owner, down: down, up: up) {
        // Autocomplete can change a field without changing focus while macOS
        // prepares authentication. Never send a stale prefix or Return.
        try expected.validateDispatch(inspect())
        guard same(element(root, kAXFocusedWindowAttribute), target.window),
          same(element(root, kAXFocusedUIElementAttribute), field)
        else { throw Refusal("field_focus_changed") }
        try check()
      }
    }, wait: events.wait)
  }

  /// `beforePost` (ApexDriver Live) runs immediately before every key event pair, with the UTF-16 units that pair is
  /// about to type (a newline or tab as itself); it throws to stop typing.
  func type(_ rawText: String, target: WindowTarget, id: String, mode: DeliveryMode,
    beforePost: (_ pending: [UInt16]) throws -> Void = { _ in }) throws {
    // Treat CRLF and lone CR as one Return each.
    let text = rawText.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n")
    try InputRequest.type(text)
    try prepare(target, id: id, mode: mode)
    CursorOverlayIntegration.show(at: CGPoint(x: target.frame.midX, y: target.frame.midY),
      pid: target.app.processIdentifier, label: "Type", action: .type)
    latch.beginAction(id)
    defer { latch.endAction(id) }
    let pid = target.app.processIdentifier
    let maxChunk = mode == .background ? 16 : 20
    var chunk = [UniChar]()
    func flush() throws {
      guard !chunk.isEmpty else { return }
      try latch.check(id)
      try beforePost(chunk)
      guard let down = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: true),
        let up = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: false)
      else { throw Refusal("event_creation_failed") }
      down.flags = []
      up.flags = []
      down.keyboardSetUnicodeString(stringLength: chunk.count, unicodeString: chunk)
      up.keyboardSetUnicodeString(stringLength: chunk.count, unicodeString: chunk)
      if mode == .background {
        let token = InputPressTracker.shared.beginKeyDown(keyCode: 0, flags: [], unicode: chunk, pid: pid, attachAuth: true, downPosted: false)
        var posted = false
        defer {
          if posted, InputPressTracker.shared.claimRelease(token) {
            defer { InputPressTracker.shared.finishRelease(token) }
            try? postBackground(up, pid: pid, attachAuth: true)
          }
        }
        do {
          try postBackground(down, pid: pid, attachAuth: true)
          InputPressTracker.shared.markDownPosted(token)
          posted = true
        } catch {
          InputPressTracker.shared.cancelBeforePost(token)
          throw error
        }
        pause(0.008)
        if InputPressTracker.shared.claimRelease(token) {
          defer { InputPressTracker.shared.finishRelease(token) }
          posted = false
          try postBackground(up, pid: pid, attachAuth: true)
        } else {
          posted = false
        }
      } else {
        let token = InputPressTracker.shared.beginKeyDown(keyCode: 0, flags: [], unicode: chunk, downPosted: false)
        var posted = false
        defer {
          if posted, InputPressTracker.shared.claimRelease(token) {
            defer { InputPressTracker.shared.finishRelease(token) }
            try? postGlobal(up)
          }
        }
        do {
          try postGlobal(down)
          InputPressTracker.shared.markDownPosted(token)
          posted = true
        } catch {
          InputPressTracker.shared.cancelBeforePost(token)
          throw error
        }
        if InputPressTracker.shared.claimRelease(token) {
          defer { InputPressTracker.shared.finishRelease(token) }
          posted = false
          try postGlobal(up)
        } else {
          posted = false
        }
      }
      chunk.removeAll(keepingCapacity: true)
      pause(0.008)
    }
    for unit in text.utf16 {
      if unit == 10 || unit == 9 {
        try flush()
        try latch.check(id)
        try beforePost([unit])
        try press(code: unit == 10 ? 36 : 48, pid: pid, mode: mode)
        pause(0.008)
        continue
      }
      chunk.append(unit)
      if chunk.count >= maxChunk {
        // Don't split a surrogate pair across chunks.
        if UTF16.isLeadSurrogate(unit) { continue }
        try flush()
      }
    }
    try flush()
  }

  func key(_ name: String, target: WindowTarget, id: String, mode: DeliveryMode,
    finalCheck: () throws -> Void = {}, beforePost: () throws -> Void = {}) throws {
    let (code, flags) = try InputRequest.key(name)
    if mode == .foreground && !Self.keyboardIdle(code) { throw Refusal("foreground_keyboard_busy") }
    try prepare(target, id: id, mode: mode)
    latch.beginAction(id)
    defer { latch.endAction(id) }
    try press(code:code,flags:CGEventFlags(rawValue:flags),pid:target.app.processIdentifier,mode:mode,beforePost:beforePost,
      finalCheck:{ try self.latch.check(id); try finalCheck() })
  }

  #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
  /// The already focused recipient must stay in front on its own. Neither
  /// prepare() nor a global key may restore focus or replace a failed pair.
  func focusedReturn(target: WindowTarget, id: String, verify: () throws -> Void,
    recipient: () -> Bool, commit: () throws -> Void) throws {
    #if APEX_DRIVER_PRACTICE
    throw Refusal("not_allowed")
    #else
    try latch.check(id)
    try ax.verify(target)
    latch.beginAction(id)
    defer { latch.endAction(id) }
    let pid = target.app.processIdentifier
    try Self.sendDocumentReturn(pid,source:source,idle:{ Self.keyboardIdle($0) },
      front:{ NSWorkspace.shared.frontmostApplication?.processIdentifier == pid },
      verify:verify,recipient:recipient,commit:{ try self.latch.check(id); try commit() })
    #endif
  }

  static func sendDocumentReturn(_ pid: pid_t, source: CGEventSource?, idle: (UInt16) -> Bool,
    front: () -> Bool, verify: () throws -> Void, recipient: () -> Bool, commit: () throws -> Void,
    pair: @escaping (pid_t,CGEvent,CGEvent,() throws -> Void) throws -> Void = SkyLight.postKeyPair) throws {
    let (code,flags) = try InputRequest.key("Return")
    guard flags == 0, idle(code), front() else { throw Refusal("foreground_keyboard_busy") }
    let (down,up) = try keyPair(code:code,flags:[],source:source,mode:.foreground)
    try shortcut(pid,down:down,up:up,idle:{ idle(code) },front:front,
      beforePost:verify,finalCheck:{
        guard recipient() else { throw Refusal("field_focus_changed") }
        try commit()
      },pair:pair)
  }

  // Scoped Unicode input for an already focused, authenticated draft.
  // Build and authenticate both events before the final recipient check.
  // After key-down, release the same key in the same process even on Stop.
  func draftText(_ units: [UInt16], pid: pid_t, verify: () throws -> Void,
    recipient: () throws -> Void, commit: () throws -> Void) throws {
    #if APEX_DRIVER_PRACTICE
    throw Refusal("not_allowed")
    #else
    try Self.sendDraftText(units,pid:pid,source:source,idle:{ Self.keyboardIdle(0) },
      front:{ NSWorkspace.shared.frontmostApplication?.processIdentifier == pid },
      verify:verify,recipient:recipient,commit:commit)
    #endif
  }

  static func sendDraftText(_ units: [UInt16], pid: pid_t, source: CGEventSource?,
    idle: () -> Bool, front: () -> Bool, verify: () throws -> Void,
    recipient: () throws -> Void, commit: () throws -> Void,
    pair: @escaping (pid_t,CGEvent,CGEvent,() throws -> Void) throws -> Void = SkyLight.postKeyPair) throws {
    let value = String(decoding:units,as:UTF16.self)
    guard pid > 0, value.utf16.elementsEqual(units), value.rangeOfCharacter(from:.controlCharacters.union(.newlines)) == nil,
      idle(), front() else { throw Refusal("foreground_keyboard_busy") }
    let (down,up) = try Self.textPair(units,source:source)
    try shortcut(pid,down:down,up:up,idle:idle,front:front,beforePost:verify,finalCheck:{
      // A different editor in this same process can take focus while
      // the frontmost and keyboard state calls are in flight.
      try recipient()
      try commit()
    },pair:pair)
  }

  /// Live replace_field only (foreground). Posts one Unicode key event pair with the real keyboard;
  /// callers keep `units` ≤ 16 UTF-16 units. Additive: no existing signature or behaviour changed.
  func postForegroundText(_ units: [UInt16]) throws {
    try postTextPair(units, pid: nil, attachAuth: false) { try postGlobal($0) }
  }
  #if APEX_DRIVER_PRACTICE
  func postPracticeText(_ units: [UInt16], pid: pid_t) throws {
    try postTextPair(units, pid: pid, attachAuth: true) { try postBackground($0, pid: pid, attachAuth: true) }
  }
  #endif
  private func postTextPair(_ units: [UInt16], pid: pid_t?, attachAuth: Bool, post: (CGEvent) throws -> Void) throws {
    let (down,up) = try Self.textPair(units,source:source)
    let token = InputPressTracker.shared.beginKeyDown(keyCode: 0, flags: [], unicode: units, pid: pid, attachAuth: attachAuth, prebuiltUp: up, downPosted: false)
    var posted = false
    defer {
      if posted, InputPressTracker.shared.claimRelease(token) {
        defer { InputPressTracker.shared.finishRelease(token) }
        try? post(up)
      }
    }
    do {
      try post(down)
      InputPressTracker.shared.markDownPosted(token)
      posted = true
    } catch {
      InputPressTracker.shared.cancelBeforePost(token)
      throw error
    }
    if InputPressTracker.shared.claimRelease(token) {
      defer { InputPressTracker.shared.finishRelease(token) }
      posted = false
      try post(up)
    } else {
      posted = false
    }
  }

  private static func textPair(_ units: [UInt16], source: CGEventSource?) throws -> (CGEvent,CGEvent) {
    guard !units.isEmpty, units.count <= 16,
      let down = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: true),
      let up = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: false)
    else { throw Refusal("event_creation_failed") }
    down.flags = []; up.flags = []
    down.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
    up.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
    return (down,up)
  }
  #endif
}
