import SpikeCore
import AppKit
import CoreGraphics
import Darwin
import Foundation
import ObjectiveC

/// Private macOS SkyLight SPI bridge for background (no-focus-steal, no-cursor-warp) input.
///
/// Adapted from Cua Driver's MIT-licensed `skylight.rs` / `mouse.rs` / `keyboard.rs`:
/// - `SLEventPostToPid` posts synthesized mouse, scroll, and keyboard events directly to one
///   process without touching the global HID tap or moving the user's pointer.
/// - `SLSEventAuthenticationMessage` (attached for keyboard events on macOS 15+/27+) satisfies
///   WindowServer / Chromium's trusted-input gate for background keystrokes.
/// - `CGEventSetWindowLocation` + `SLEventSetIntegerValueField` stamp window routing fields
///   (`f0`, `f1`, `f3`, `f7`, `f40`, `f51`, `f58`, `f91`, `f92`) so Chromium/Brave and AppKit
///   hit-test and coalesce background mouse/scroll gestures.
/// - `SLPSPostEventRecordTo` sends a 248-byte focus record to the target window's PSN without
///   raising it or defocusing the user's frontmost window.
///
/// All symbols resolve lazily via `dlopen` + `dlsym`. If `SLEventPostToPid` is unavailable on a
/// future macOS release, callers fall back cleanly to foreground `CGEvent.post(tap: .cghidEventTap)`.
enum SkyLight {
  // MARK: - C function signatures

  private typealias PostToPidFn = @convention(c) (pid_t, CGEvent) -> Void
  private typealias SetAuthMsgFn = @convention(c) (CGEvent, AnyObject) -> Void
  private typealias SetWindowLocFn = @convention(c) (CGEvent, Double, Double) -> Void
  private typealias SetIntFieldFn = @convention(c) (CGEvent, UInt32, Int64) -> Void
  private typealias ConnectionIDFn = @convention(c) () -> UInt32
  private typealias GetWindowOwnerFn = @convention(c) (UInt32, UInt32, UnsafeMutablePointer<UInt32>) -> Int32
  private typealias GetConnectionPSNFn = @convention(c) (UInt32, UnsafeMutableRawPointer) -> Int32
  private typealias PostEventRecordToFn = @convention(c) (UnsafeRawPointer, UnsafePointer<UInt8>) -> Int32
  private typealias GetProcessForPIDFn = @convention(c) (pid_t, UnsafeMutableRawPointer) -> Int32
  private typealias FactoryMsgSendFn = @convention(c) (AnyClass, Selector, UnsafeMutableRawPointer, Int32, UInt32) -> Unmanaged<AnyObject>?

  /// Status returned by `SLPSPostEventRecordTo` when this process has no usable WindowServer connection.
  static let invalidConnectionStatus: Int32 = 1002

  /// Tag stamped into `.eventSourceUserData` on our own synthetic focus/activation events so
  /// the per-PID suppression tap never drops events emitted by this helper.
  static let syntheticFocusEventTag: Int64 = 0x4150_4558_464F_4353

  /// CoreGraphics / AppKit internal event type for CPS focus notifications (`kCGEventCPSNotification`).
  static let cpsNotificationEventTypeRawValue: UInt = 21

  /// CoreProcessServices focus-notification subtypes delivered on event type 21.
  enum CPSSubtype {
    static let newFront: Int16 = 2
    static let lostKeyFocus: Int16 = 0x1000
    static let keyFocusTaken: Int16 = 0x4000
    static let keyFocusReturned: Int16 = Int16(bitPattern: 0x8000)
    static let keyFocusChanged: Int16 = Int16(bitPattern: 0xF102)
    static let lostTypingFocus: Int16 = Int16(bitPattern: 0xF105)
    static let typingFocusChanged: Int16 = Int16(bitPattern: 0xF107)
  }

  /// AppKit activation modifier flags stamped on `.applicationActivated` events that name a window.
  static let activationWindowModifierFlags: UInt = 0xC0000

  // MARK: - Symbol resolution

  private struct Symbols {
    let postToPid: PostToPidFn?
    let setAuthMsg: SetAuthMsgFn?
    let setWindowLoc: SetWindowLocFn?
    let setIntField: SetIntFieldFn?
    let connectionID: ConnectionIDFn?
    let getWindowOwner: GetWindowOwnerFn?
    let getConnectionPSN: GetConnectionPSNFn?
    let postEventRecordTo: PostEventRecordToFn?
    let getProcessForPID: GetProcessForPIDFn?
    let factoryMsgSend: FactoryMsgSendFn?
    let authMessageClass: AnyClass?
    let authMessageSelector: Selector

    init() {
      _ = dlopen("/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight", RTLD_LAZY | RTLD_GLOBAL)
      let rtldDefault = UnsafeMutableRawPointer(bitPattern: -2)
      func sym<T>(_ name: String, as type: T.Type) -> T? {
        dlsym(rtldDefault, name).map { unsafeBitCast($0, to: type) }
      }
      postToPid = sym("SLEventPostToPid", as: PostToPidFn.self)
      setAuthMsg = sym("SLEventSetAuthenticationMessage", as: SetAuthMsgFn.self)
      setWindowLoc = sym("CGEventSetWindowLocation", as: SetWindowLocFn.self)
      setIntField = sym("SLEventSetIntegerValueField", as: SetIntFieldFn.self)
      connectionID = sym("CGSMainConnectionID", as: ConnectionIDFn.self)
      getWindowOwner = sym("SLSGetWindowOwner", as: GetWindowOwnerFn.self)
      getConnectionPSN = sym("SLSGetConnectionPSN", as: GetConnectionPSNFn.self)
      postEventRecordTo = sym("SLPSPostEventRecordTo", as: PostEventRecordToFn.self)
      getProcessForPID = sym("GetProcessForPID", as: GetProcessForPIDFn.self)
      factoryMsgSend = sym("objc_msgSend", as: FactoryMsgSendFn.self)
      authMessageClass = NSClassFromString("SLSEventAuthenticationMessage")
      authMessageSelector = NSSelectorFromString("messageWithEventRecord:pid:version:")
    }
  }

  private static let symbols = Symbols()

  /// True when `SLEventPostToPid` resolved in `SkyLight.framework`.
  static var isAvailable: Bool { symbols.postToPid != nil }

  /// True when focus-without-raise SPIs resolved.
  static var isFocusWithoutRaiseAvailable: Bool {
    let hasPSN = (symbols.connectionID != nil && symbols.getWindowOwner != nil && symbols.getConnectionPSN != nil)
      || symbols.getProcessForPID != nil
    return hasPSN && symbols.postEventRecordTo != nil
  }

  /// True when `SLSEventAuthenticationMessage` factory is available for keyboard authentication.
  static var isKeyboardAuthAvailable: Bool {
    guard let cls = symbols.authMessageClass, symbols.setAuthMsg != nil, symbols.factoryMsgSend != nil else { return false }
    return (cls as AnyObject).responds(to: symbols.authMessageSelector)
  }

  // MARK: - Coordinate & payload planning (pure, unit-testable)

  /// On macOS 27+, WindowServer interprets `CGEventSetWindowLocation` on PID-routed mouse/scroll
  /// events as window-local coordinates. Earlier macOS releases derived local coordinates from
  /// the stamped screen point.
  static func windowLocationIsWindowLocal(majorVersion: Int = ProcessInfo.processInfo.operatingSystemVersion.majorVersion) -> Bool {
    majorVersion >= 27
  }

  /// Point to stamp with `CGEventSetWindowLocation` for a target point inside `windowFrame`.
  static func stampedWindowLocation(
    screen: CGPoint,
    windowOrigin: CGPoint,
    windowLocal: Bool = windowLocationIsWindowLocal()
  ) -> CGPoint {
    if screen.x == -1 && screen.y == -1 { return screen }
    return windowLocal ? CGPoint(x: screen.x - windowOrigin.x, y: screen.y - windowOrigin.y) : screen
  }

  /// 248-byte (`0xF8`) synthetic Carbon focus/defocus event record for `SLPSPostEventRecordTo`.
  /// - `0x04`: record size (`0xF8`)
  /// - `0x08`: event kind (`0x0D`)
  /// - `0x3C..0x3F`: little-endian `CGWindowID`
  /// - `0x8A`: `0x01` focus, `0x02` defocus
  static func focusRecord(windowID: CGWindowID, focus: Bool = true) -> [UInt8] {
    var buf = [UInt8](repeating: 0, count: 0xF8)
    buf[0x04] = 0xF8
    buf[0x08] = 0x0D
    buf[0x3C] = UInt8(windowID & 0xFF)
    buf[0x3D] = UInt8((windowID >> 8) & 0xFF)
    buf[0x3E] = UInt8((windowID >> 16) & 0xFF)
    buf[0x3F] = UInt8((windowID >> 24) & 0xFF)
    buf[0x8A] = focus ? 0x01 : 0x02
    return buf
  }

  enum ClickStepKind: Equatable {
    case move
    case primerDown
    case primerUp
    case down
    case up
  }

  struct ClickStep: Equatable {
    let kind: ClickStepKind
    let screenPoint: CGPoint
    let windowLocation: CGPoint
    let clickState: Int64
    let phase: Int64
    let buttonNumber: Int64
    let subtype: Int64
    let delayAfterSeconds: Double
  }

  /// Builds the Chromium-compatible background click plan.
  ///
  /// For left clicks (where Chromium enforces a user-activation gate on background windows):
  /// 1. Stamped `mouseMoved` at target (`phase=2`, 15 ms settle).
  /// 2. Off-screen primer `leftMouseDown`/`leftMouseUp` at `(-1, -1)` (`phase=1/2`, 1 ms / 100 ms)
  ///    to satisfy Chromium's user-activation gate without hitting any DOM element.
  /// 3. Target down/up pair(s) for `1...count` (`phase=3`, 28 ms hold, 60 ms multi-click gap).
  ///
  /// For right/middle clicks, skips the left-button off-screen primer and sends the move primer
  /// followed by the stamped down/up pair(s).
  static func backgroundClickPlan(
    screen: CGPoint,
    windowOrigin: CGPoint,
    buttonNumber: Int64,
    count: Int,
    windowLocal: Bool = windowLocationIsWindowLocal()
  ) -> [ClickStep] {
    let clampedCount = max(1, count)
    let stamped = stampedWindowLocation(screen: screen, windowOrigin: windowOrigin, windowLocal: windowLocal)
    let offScreen = CGPoint(x: -1, y: -1)
    var steps: [ClickStep] = [
      ClickStep(kind: .move, screenPoint: screen, windowLocation: stamped,
        clickState: 0, phase: 2, buttonNumber: 0, subtype: 3, delayAfterSeconds: 0.015),
    ]
    if buttonNumber == 0 {
      steps.append(ClickStep(kind: .primerDown, screenPoint: offScreen, windowLocation: offScreen,
        clickState: 1, phase: 1, buttonNumber: 0, subtype: 3, delayAfterSeconds: 0.001))
      steps.append(ClickStep(kind: .primerUp, screenPoint: offScreen, windowLocation: offScreen,
        clickState: 1, phase: 2, buttonNumber: 0, subtype: 3, delayAfterSeconds: 0.100))
    }
    for i in 1...clampedCount {
      steps.append(ClickStep(kind: .down, screenPoint: screen, windowLocation: stamped,
        clickState: Int64(i), phase: 3, buttonNumber: buttonNumber, subtype: 3, delayAfterSeconds: 0.028))
      steps.append(ClickStep(kind: .up, screenPoint: screen, windowLocation: stamped,
        clickState: Int64(i), phase: 3, buttonNumber: buttonNumber, subtype: 3,
        delayAfterSeconds: i < clampedCount ? 0.060 : 0))
    }
    return steps
  }

  /// Unique gesture ID (`f58`) so WindowServer / Chromium coalesce all events in one click or drag.
  static func nextGestureID() -> Int64 {
    Int64(DispatchTime.now().uptimeNanoseconds & 0x7FFF_FFFF)
  }

  // MARK: - Low-level SPI calls

  /// Extract the embedded `SLSEventRecord *` from `__CGEvent` (`{CFRuntimeBase, uint32_t, SLSEventRecord *}`).
  /// On 64-bit macOS, `SLSEventRecord *` sits at offset 24.
  private static func extractEventRecord(_ event: CGEvent) -> UnsafeMutableRawPointer? {
    let raw = Unmanaged.passUnretained(event).toOpaque()
    for offset in [24, 32] {
      let addr = raw.advanced(by: offset).loadUnaligned(as: UInt64.self)
      if addr >= 0x1000, let ptr = UnsafeMutableRawPointer(bitPattern: UInt(addr)) {
        return ptr
      }
    }
    return nil
  }

  /// Post `event` directly to `pid` via `SLEventPostToPid`.
  ///
  /// Pass `attachAuth: true` for keyboard events (required on macOS 14+/15+/27+ for Chromium
  /// renderers to accept background keystrokes) and `false` for mouse/scroll events (mouse events
  /// with an auth envelope bypass the event path Chromium's window handler observes).
  ///
  /// Returns `false` only if `SLEventPostToPid` is unavailable so the caller can fall back.
  @discardableResult
  static func postToPid(_ pid: pid_t, event: CGEvent, attachAuth: Bool) -> Bool {
    guard let postFn = symbols.postToPid else { return false }
    if attachAuth { _ = authenticate(event, pid: pid) }
    postFn(pid, event)
    return true
  }

  /// Prepare both events before posting either. A missing auth message must
  /// never leave a key down or silently downgrade an ApexDriver operation.
  private static func authenticate(_ event: CGEvent, pid: pid_t) -> Bool {
    guard let cls = symbols.authMessageClass, let setAuth = symbols.setAuthMsg,
      let msgSend = symbols.factoryMsgSend, (cls as AnyObject).responds(to: symbols.authMessageSelector),
      let record = extractEventRecord(event) else { return false }
    return autoreleasepool {
      guard let msg = msgSend(cls, symbols.authMessageSelector, record, pid, 0)?.takeUnretainedValue() else { return false }
      setAuth(event, msg)
      return true
    }
  }

  static func postKeyPair(_ pid: pid_t, down: CGEvent, up: CGEvent, check: () throws -> Void) throws {
    guard let post = symbols.postToPid, authenticate(down, pid: pid), authenticate(up, pid: pid)
    else { throw Refusal("background_keyboard_auth_unavailable") }
    try deliverPair(pid,down:down,up:up,check:check,post:post,hold:{ Thread.sleep(forTimeInterval:0.008) })
  }

  /// Once the primary key is down, only its matching release goes to
  /// this same process, including when a hold ends in cancellation.
  static func deliverPair(_ pid: pid_t, down: CGEvent, up: CGEvent, check: () throws -> Void,
    post: (pid_t,CGEvent) -> Void, hold: () throws -> Void,
    tracker: InputPressTracker = .shared) throws {
    try check()
    let keyCode = CGKeyCode(down.getIntegerValueField(.keyboardEventKeycode))
    let token = tracker.beginKeyDown(keyCode: keyCode, flags: up.flags, pid: pid, attachAuth: true, prebuiltUp: up, downPosted: false)
    var posted = false
    defer {
      if posted, tracker.claimRelease(token) {
        defer { tracker.finishRelease(token) }
        post(pid, up)
      }
    }
    post(pid, down)
    tracker.markDownPosted(token)
    posted = true
    try hold()
  }

  /// One window-local click for a hit-tested control. No move, off-screen
  /// primer, global input or fallback when routing symbols are unavailable.
  static func postWindowClick(_ pid: pid_t, windowID: CGWindowID, location: CGPoint,
    down: CGEvent, up: CGEvent, check: () throws -> Void) throws {
    guard let post = symbols.postToPid, symbols.setWindowLoc != nil, symbols.setIntField != nil,
      windowID != 0 else { throw Refusal("background_click_unavailable") }
    let gesture = nextGestureID()
    for event in [down, up] {
      stampMouseEvent(event, pid: pid, windowID: windowID, windowLocation: location,
        gestureID: gesture, phase: 3, clickState: 1, buttonNumber: 0, subtype: 3)
    }
    try deliverWindowClick(pid, down: down, up: up, check: check, post: post, hold: { Thread.sleep(forTimeInterval: 0.028) })
  }

  /// Tracks a window-local click in `InputPressTracker` so shutdown waits for or
  /// emits its stamped mouse-up exactly once, strictly after mouse-down posts.
  static func deliverWindowClick(_ pid: pid_t, down: CGEvent, up: CGEvent,
    check: () throws -> Void, post: (pid_t, CGEvent) -> Void, hold: () throws -> Void,
    tracker: InputPressTracker = .shared) throws {
    try check()
    let token = tracker.beginMouseDown(
      upType: up.type,
      button: .left,
      point: up.location,
      clickState: 1,
      pid: pid,
      prebuiltUp: up,
      downPosted: false
    )
    var posted = false
    defer {
      if posted {
        if tracker.claimRelease(token) {
          defer { tracker.finishRelease(token) }
          post(pid, up)
        }
      } else {
        tracker.cancelBeforePost(token)
      }
    }
    post(pid, down)
    tracker.markDownPosted(token)
    posted = true
    try hold()
  }

  /// Stamp `CGEventSetWindowLocation` on `event`.
  @discardableResult
  static func setWindowLocation(_ event: CGEvent, _ point: CGPoint) -> Bool {
    guard let fn = symbols.setWindowLoc else { return false }
    fn(event, Double(point.x), Double(point.y))
    return true
  }

  /// Stamp a raw SkyLight integer field (`f0`, `f1`, `f3`, `f7`, `f40`, `f51`, `f58`, `f91`, `f92`).
  @discardableResult
  static func setIntegerField(_ event: CGEvent, field: UInt32, value: Int64) -> Bool {
    guard let fn = symbols.setIntField else { return false }
    fn(event, field, value)
    return true
  }

  /// Stamp all background mouse-routing fields onto `event`.
  static func stampMouseEvent(
    _ event: CGEvent,
    pid: pid_t,
    windowID: CGWindowID,
    windowLocation: CGPoint,
    gestureID: Int64,
    phase: Int64,
    clickState: Int64,
    buttonNumber: Int64,
    subtype: Int64
  ) {
    setWindowLocation(event, windowLocation)
    let wid = Int64(windowID)
    setIntegerField(event, field: 0, value: phase)
    setIntegerField(event, field: 1, value: clickState)
    setIntegerField(event, field: 3, value: buttonNumber)
    setIntegerField(event, field: 7, value: subtype)
    setIntegerField(event, field: 40, value: Int64(pid))
    setIntegerField(event, field: 51, value: wid)
    setIntegerField(event, field: 58, value: gestureID)
    setIntegerField(event, field: 91, value: wid)
    setIntegerField(event, field: 92, value: wid)
  }

  /// Stamp background scroll-wheel routing fields onto `event`.
  static func stampScrollEvent(
    _ event: CGEvent,
    pid: pid_t,
    windowID: CGWindowID,
    screenPoint: CGPoint,
    windowLocation: CGPoint
  ) {
    event.location = screenPoint
    setWindowLocation(event, windowLocation)
    let wid = Int64(windowID)
    setIntegerField(event, field: 40, value: Int64(pid))
    setIntegerField(event, field: 51, value: wid)
    setIntegerField(event, field: 91, value: wid)
    setIntegerField(event, field: 92, value: wid)
  }

  /// Resolve the 8-byte Carbon ProcessSerialNumber owning `windowID` (falling back to `pid`).
  private static func processPSN(windowID: CGWindowID, pid: pid_t) -> [UInt8]? {
    var psn = [UInt8](repeating: 0, count: 8)
    if let connIDFn = symbols.connectionID,
      let getOwner = symbols.getWindowOwner,
      let getPSN = symbols.getConnectionPSN
    {
      let mainCID = connIDFn()
      var ownerCID: UInt32 = 0
      if getOwner(mainCID, windowID, &ownerCID) == 0, ownerCID != 0 {
        let ok = psn.withUnsafeMutableBytes { buf in
          getPSN(ownerCID, buf.baseAddress!) == 0
        }
        if ok { return psn }
      }
    }
    if let getPidPSN = symbols.getProcessForPID {
      let ok = psn.withUnsafeMutableBytes { buf in
        getPidPSN(pid, buf.baseAddress!) == 0
      }
      if ok { return psn }
    }
    return nil
  }

  /// Make `windowID` of `pid` AppKit-key for background input WITHOUT raising the window,
  /// switching Spaces, or sending a defocus record to the user's frontmost application.
  ///
  /// Returns the `OSStatus` from `SLPSPostEventRecordTo` (`0` on success), or `nil` if SPIs
  /// could not resolve.
  @discardableResult
  static func activateWithoutRaise(pid: pid_t, windowID: CGWindowID) -> Int32? {
    postFocusRecord(pid: pid, windowID: windowID, focus: true)
  }

  /// Send the matching defocus record (`0x8A = 0x02`) to `windowID` of `pid` when releasing
  /// synthetic background focus so the window returns cleanly to its inactive appearance.
  @discardableResult
  static func deactivateWithoutRaise(pid: pid_t, windowID: CGWindowID) -> Int32? {
    postFocusRecord(pid: pid, windowID: windowID, focus: false)
  }

  private static func postFocusRecord(pid: pid_t, windowID: CGWindowID, focus: Bool) -> Int32? {
    guard let postRecord = symbols.postEventRecordTo,
      let psn = processPSN(windowID: windowID, pid: pid)
    else { return nil }
    let record = focusRecord(windowID: windowID, focus: focus)
    return psn.withUnsafeBytes { psnBuf in
      record.withUnsafeBufferPointer { recBuf in
        postRecord(psnBuf.baseAddress!, recBuf.baseAddress!)
      }
    }
  }

  /// Synthetic AppKit `.appKitDefined` activation event telling the target process it is active
  /// with `windowID` key, tagged so our per-PID tap lets it through.
  static func appActivatedEvent(windowID: CGWindowID) -> CGEvent? {
    let flags = windowID == 0 ? NSEvent.ModifierFlags() : NSEvent.ModifierFlags(rawValue: activationWindowModifierFlags)
    guard let cg = NSEvent.otherEvent(
      with: .appKitDefined,
      location: .zero,
      modifierFlags: flags,
      timestamp: 0,
      windowNumber: Int(windowID),
      context: nil,
      subtype: NSEvent.EventSubtype.applicationActivated.rawValue,
      data1: 0,
      data2: 0
    )?.cgEvent else { return nil }
    cg.setIntegerValueField(.eventSourceUserData, value: syntheticFocusEventTag)
    return cg
  }

  /// Synthetic AppKit `.appKitDefined` deactivation event posted when releasing background focus.
  static func appDeactivatedEvent() -> CGEvent? {
    guard let cg = NSEvent.otherEvent(
      with: .appKitDefined,
      location: .zero,
      modifierFlags: [],
      timestamp: 0,
      windowNumber: 0,
      context: nil,
      subtype: NSEvent.EventSubtype.applicationDeactivated.rawValue,
      data1: 0,
      data2: 0
    )?.cgEvent else { return nil }
    cg.setIntegerValueField(.eventSourceUserData, value: syntheticFocusEventTag)
    return cg
  }

  /// Synthetic CPS key-focus notification (`kCPSNotifyKeyFocusReturned` or `kCPSNotifyKeyFocusTaken`).
  static func keyFocusEvent(returned: Bool) -> CGEvent? {
    guard let eventType = NSEvent.EventType(rawValue: cpsNotificationEventTypeRawValue),
      let cg = NSEvent.otherEvent(
        with: eventType,
        location: .zero,
        modifierFlags: [],
        timestamp: 0,
        windowNumber: 0,
        context: nil,
        subtype: returned ? CPSSubtype.keyFocusReturned : CPSSubtype.keyFocusTaken,
        data1: 0,
        data2: 0
      )?.cgEvent else { return nil }
    cg.setIntegerValueField(.eventSourceUserData, value: syntheticFocusEventTag)
    return cg
  }

  /// Tell `pid` via `SLEventPostToPid` that it is synthetically active and holds key focus,
  /// without raising its window or stealing the person's real frontmost app.
  @discardableResult
  static func postSyntheticActivation(pid: pid_t, windowID: CGWindowID) -> Bool {
    var posted = false
    if let activated = appActivatedEvent(windowID: windowID) {
      posted = postToPid(pid, event: activated, attachAuth: false) || posted
    }
    if let focusReturned = keyFocusEvent(returned: true) {
      posted = postToPid(pid, event: focusReturned, attachAuth: false) || posted
    }
    return posted
  }

  /// Cleanly unwind synthetic background activation on `pid` once background interaction ends.
  @discardableResult
  static func postSyntheticDeactivation(pid: pid_t, windowID: CGWindowID) -> Bool {
    var posted = false
    if let focusRemoved = keyFocusEvent(returned: false) {
      posted = postToPid(pid, event: focusRemoved, attachAuth: false) || posted
    }
    if let deactivated = appDeactivatedEvent() {
      posted = postToPid(pid, event: deactivated, attachAuth: false) || posted
    }
    _ = deactivateWithoutRaise(pid: pid, windowID: windowID)
    return posted
  }
}
