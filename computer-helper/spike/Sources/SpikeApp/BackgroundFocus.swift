import AppKit
import CoreGraphics
import Foundation

/// Pure filtering policy for per-PID background focus suppression.
///
/// While an agent is driving a background app, macOS WindowServer delivers AppKit deactivation
/// and CoreProcessServices (CPS) focus-loss notifications to that process whenever another app
/// holds real frontmost focus or receives clicks. Suppressing those events *only* on the target
/// PID keeps background menus open and AppKit/Chromium controls accepting key and mouse input
/// without touching the person's frontmost application.
enum BackgroundFocusPolicy {
  static let appKitDefinedType: UInt32 = 13
  static let cpsNotificationType: UInt32 = UInt32(SkyLight.cpsNotificationEventTypeRawValue)

  /// Raw `CGEventField` holding the `NSEvent.EventSubtype` on `.appKitDefined` (type 13) events.
  static let appKitSubtypeField = CGEventField(rawValue: 99)!
  /// Raw `CGEventField` holding the unsigned 16-bit CPS subtype on type 21 events.
  static let cpsSubtypeField = CGEventField(rawValue: 64)!

  /// Event mask registered with `CGEvent.tapCreateForPid`.
  static let suppressedEventMask: CGEventMask =
    (CGEventMask(1) << appKitDefinedType) | (CGEventMask(1) << cpsNotificationType)

  /// CPS notification subtypes that strip key/typing focus or dismiss open menus in background apps.
  static let suppressedCPSSubtypes: Set<UInt16> = [
    UInt16(bitPattern: SkyLight.CPSSubtype.newFront),
    UInt16(bitPattern: SkyLight.CPSSubtype.lostKeyFocus),
    UInt16(bitPattern: SkyLight.CPSSubtype.keyFocusTaken),
    UInt16(bitPattern: SkyLight.CPSSubtype.keyFocusChanged),
    UInt16(bitPattern: SkyLight.CPSSubtype.lostTypingFocus),
    UInt16(bitPattern: SkyLight.CPSSubtype.typingFocusChanged),
  ]

  /// Pure decision helper so every event type, subtype, and self-tag case is unit-testable.
  static func shouldSuppress(
    eventTypeRaw: UInt32,
    appKitSubtype: Int64,
    cpsSubtype: Int64,
    userData: Int64
  ) -> Bool {
    // Never drop synthetic activation/deactivation events emitted by this helper itself.
    if userData == SkyLight.syntheticFocusEventTag { return false }
    if eventTypeRaw == appKitDefinedType {
      return appKitSubtype == Int64(NSEvent.EventSubtype.applicationDeactivated.rawValue)
    }
    if eventTypeRaw == cpsNotificationType {
      return suppressedCPSSubtypes.contains(UInt16(truncatingIfNeeded: cpsSubtype))
    }
    return false
  }

  static func shouldSuppress(type: CGEventType, event: CGEvent) -> Bool {
    shouldSuppress(
      eventTypeRaw: type.rawValue,
      appKitSubtype: event.getIntegerValueField(appKitSubtypeField),
      cpsSubtype: event.getIntegerValueField(cpsSubtypeField),
      userData: event.getIntegerValueField(.eventSourceUserData)
    )
  }
}

/// Abstract handle for a per-PID suppression tap, allowing deterministic tests without live taps.
protocol FocusSuppressionTap: AnyObject {
  var isActive: Bool { get }
  var suppressedCount: Int { get }
  func stop()
}

/// Live `CGEvent.tapCreateForPid` wrapper running on a dedicated background `CFRunLoop` thread.
///
/// The callback context (`CallbackBox`) is retained for the full lifetime of the run-loop thread
/// and released only *after* `CFRunLoopRun()` exits and the mach port is invalidated, so no
/// late callback can ever dereference freed memory.
final class LivePidEventTap: FocusSuppressionTap {
  private final class CallbackBox {
    private let lock = NSLock()
    private var _tap: CFMachPort?
    private var _suppressed = 0
    private var _stopped = false

    var suppressed: Int {
      lock.lock(); defer { lock.unlock() }
      return _suppressed
    }
    var isStopped: Bool {
      lock.lock(); defer { lock.unlock() }
      return _stopped
    }
    var tap: CFMachPort? {
      lock.lock(); defer { lock.unlock() }
      return _tap
    }
    func installTap(_ port: CFMachPort) -> Bool {
      lock.lock(); defer { lock.unlock() }
      guard !_stopped else { return false }
      _tap = port
      return true
    }
    func recordSuppressed() {
      lock.lock(); _suppressed += 1; lock.unlock()
    }
    func markStopped() -> CFMachPort? {
      lock.lock(); defer { lock.unlock() }
      _stopped = true
      let port = _tap
      _tap = nil
      return port
    }
  }

  private let lock = NSLock()
  private let box = CallbackBox()
  private var runLoop: CFRunLoop?
  private var _active = false

  var isActive: Bool {
    lock.lock(); defer { lock.unlock() }
    return _active && !box.isStopped
  }

  var suppressedCount: Int { box.suppressed }

  init(pid: pid_t) {
    let ready = DispatchSemaphore(value: 0)
    let box = self.box
    let thread = Thread { [weak self] in
      let retained = Unmanaged.passRetained(box)
      guard !box.isStopped, let port = CGEvent.tapCreateForPid(
        pid: pid,
        place: .headInsertEventTap,
        options: .defaultTap,
        eventsOfInterest: BackgroundFocusPolicy.suppressedEventMask,
        callback: { _, type, event, context in
          guard let context else { return Unmanaged.passUnretained(event) }
          let box = Unmanaged<CallbackBox>.fromOpaque(context).takeUnretainedValue()
          if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if !box.isStopped, let port = box.tap {
              CGEvent.tapEnable(tap: port, enable: true)
            }
            return Unmanaged.passUnretained(event)
          }
          guard !box.isStopped else { return Unmanaged.passUnretained(event) }
          if BackgroundFocusPolicy.shouldSuppress(type: type, event: event) {
            box.recordSuppressed()
            return nil
          }
          return Unmanaged.passUnretained(event)
        },
        userInfo: retained.toOpaque()
      ) else {
        retained.release()
        ready.signal()
        return
      }
      guard box.installTap(port), let owner = self else {
        CFMachPortInvalidate(port)
        retained.release()
        ready.signal()
        return
      }
      let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, port, 0)
      let rl = CFRunLoopGetCurrent()
      owner.lock.lock()
      let alreadyStopped = box.isStopped
      if !alreadyStopped {
        owner.runLoop = rl
        owner._active = true
      }
      owner.lock.unlock()
      if alreadyStopped {
        CFMachPortInvalidate(port)
        retained.release()
        ready.signal()
        return
      }
      CFRunLoopAddSource(rl, source, .commonModes)
      CGEvent.tapEnable(tap: port, enable: true)
      ready.signal()
      CFRunLoopRun()
      CFRunLoopRemoveSource(rl, source, .commonModes)
      CFMachPortInvalidate(port)
      if let self {
        self.lock.lock()
        self._active = false
        self.runLoop = nil
        self.lock.unlock()
      }
      retained.release()
    }
    thread.name = "apex-ucu.focus-tap.\(pid)"
    thread.qualityOfService = .userInteractive
    thread.start()
    _ = ready.wait(timeout: .now() + 0.25)
  }

  func stop() {
    let port = box.markStopped()
    lock.lock()
    let rl = runLoop
    _active = false
    runLoop = nil
    lock.unlock()
    if let port {
      CGEvent.tapEnable(tap: port, enable: false)
      CFMachPortInvalidate(port)
    }
    if let rl {
      CFRunLoopStop(rl)
      CFRunLoopWakeUp(rl)
    }
  }

  deinit {
    stop()
  }
}

/// Sustains synthetic background activation + per-PID deactivation/menu-dismissal suppression
/// for one target app at a time, and cleanly unwinds it on idle timeout, Stop, app switch, or
/// when the person activates or interacts with the target app themselves.
final class BackgroundFocusManager {
  static let shared = BackgroundFocusManager()
  static let defaultIdleTimeout: TimeInterval = 10.0

  private struct Session {
    let pid: pid_t
    var windowID: CGWindowID
    let tap: FocusSuppressionTap?
    let generation: UInt64
  }

  private let lock = NSLock()
  private let timerQueue = DispatchQueue(label: "unified-computer.background-focus.timer")
  private var active: Session?
  private var idleTimer: DispatchSourceTimer?
  private var nextGeneration: UInt64 = 0
  private var stopEpoch: UInt64 = 0

  private let makeTap: (pid_t) -> FocusSuppressionTap?
  private let activateWindow: (pid_t, CGWindowID) -> Int32?
  private let sendActivation: (pid_t, CGWindowID) -> Void
  private let sendDeactivation: (pid_t, CGWindowID) -> Void
  private let frontmostPID: () -> pid_t?
  private let isRunning: (pid_t) -> Bool
  private let idleTimeout: TimeInterval

  init(
    makeTap: @escaping (pid_t) -> FocusSuppressionTap? = { LivePidEventTap(pid: $0) },
    activateWindow: @escaping (pid_t, CGWindowID) -> Int32? = SkyLight.activateWithoutRaise,
    sendActivation: @escaping (pid_t, CGWindowID) -> Void = { _ = SkyLight.postSyntheticActivation(pid: $0, windowID: $1) },
    sendDeactivation: @escaping (pid_t, CGWindowID) -> Void = { _ = SkyLight.postSyntheticDeactivation(pid: $0, windowID: $1) },
    frontmostPID: @escaping () -> pid_t? = { NSWorkspace.shared.frontmostApplication?.processIdentifier },
    isRunning: @escaping (pid_t) -> Bool = { pid in
      NSRunningApplication(processIdentifier: pid).map { !$0.isTerminated } ?? false
    },
    idleTimeout: TimeInterval = BackgroundFocusManager.defaultIdleTimeout
  ) {
    self.makeTap = makeTap
    self.activateWindow = activateWindow
    self.sendActivation = sendActivation
    self.sendDeactivation = sendDeactivation
    self.frontmostPID = frontmostPID
    self.isRunning = isRunning
    self.idleTimeout = idleTimeout
  }

  /// Currently enforced background PID, if any (for diagnostics and tests).
  var activePID: pid_t? {
    lock.lock(); defer { lock.unlock() }
    return active?.pid
  }

  /// Whether a per-PID suppression tap is currently live for the active background session.
  var isTapActive: Bool {
    lock.lock(); let tap = active?.tap; lock.unlock()
    return tap?.isActive == true
  }

  /// Enforce synthetic background focus for `(pid, windowID)` and attach/refresh the per-PID
  /// deactivation & menu-dismissal suppression tap. Returns the `SLPSPostEventRecordTo` status
  /// (`0` on success) so callers preserve `Input.requireBackgroundFocus` semantics.
  @discardableResult
  func activate(pid: pid_t, windowID: CGWindowID) -> Int32? {
    // Release any session belonging to a different app first, outside the lock.
    let previous: Session?
    let needTap: Bool
    let startEpoch: UInt64
    lock.lock()
    startEpoch = stopEpoch
    if let current = active, current.pid != pid {
      previous = current
      active = nil
      cancelTimerLocked()
      needTap = true
    } else {
      previous = nil
      needTap = (active?.pid != pid) || (active?.tap?.isActive != true)
    }
    lock.unlock()

    if let previous {
      teardown(previous, sendDeactivate: true)
    }

    // Install per-PID tap before sending focus so immediate WindowServer deactivation cannot race.
    var createdTap: FocusSuppressionTap?
    if needTap {
      createdTap = makeTap(pid)
    }

    let status = activateWindow(pid, windowID)
    guard status == 0 else {
      createdTap?.stop()
      return status
    }

    if frontmostPID() != pid {
      sendActivation(pid, windowID)
    }

    let generation: UInt64
    var staleTap: FocusSuppressionTap?
    var abortedByStop = false
    lock.lock()
    if stopEpoch != startEpoch {
      abortedByStop = true
      staleTap = createdTap
      generation = 0
    } else {
      nextGeneration &+= 1
      generation = nextGeneration
      if let existing = active, existing.pid == pid {
        let keptTap = (existing.tap?.isActive == true) ? existing.tap : createdTap
        staleTap = (keptTap === existing.tap) ? createdTap : existing.tap
        active = Session(pid: pid, windowID: windowID, tap: keptTap, generation: generation)
      } else {
        staleTap = active?.tap
        active = Session(pid: pid, windowID: windowID, tap: createdTap, generation: generation)
      }
      scheduleIdleTimerLocked(generation: generation)
    }
    lock.unlock()

    staleTap?.stop()
    if abortedByStop, isRunning(pid), frontmostPID() != pid {
      sendDeactivation(pid, windowID)
    }
    return 0
  }

  /// Release background focus if `pid` is the currently enforced app.
  /// Pass `sendDeactivate: false` when the person activated/interacted with the app or when
  /// switching to foreground delivery so we never strip real foreground focus.
  func release(pid: pid_t, sendDeactivate: Bool) {
    lock.lock()
    guard let session = active, session.pid == pid else {
      lock.unlock()
      return
    }
    active = nil
    cancelTimerLocked()
    lock.unlock()
    teardown(session, sendDeactivate: sendDeactivate)
  }

  /// Release any active background focus session (used on Stop / takeover / shutdown).
  func releaseAll(sendDeactivate: Bool = true) {
    lock.lock()
    stopEpoch &+= 1
    let session = active
    active = nil
    cancelTimerLocked()
    lock.unlock()
    if let session {
      teardown(session, sendDeactivate: sendDeactivate)
    }
  }

  private func teardown(_ session: Session, sendDeactivate: Bool) {
    session.tap?.stop()
    guard sendDeactivate, isRunning(session.pid), frontmostPID() != session.pid else { return }
    sendDeactivation(session.pid, session.windowID)
  }

  private func cancelTimerLocked() {
    idleTimer?.cancel()
    idleTimer = nil
  }

  private func scheduleIdleTimerLocked(generation: UInt64) {
    cancelTimerLocked()
    guard idleTimeout > 0 else { return }
    let timer = DispatchSource.makeTimerSource(queue: timerQueue)
    timer.schedule(deadline: .now() + idleTimeout)
    timer.setEventHandler { [weak self] in
      self?.handleIdleTimeout(generation: generation)
    }
    idleTimer = timer
    timer.resume()
  }

  private func handleIdleTimeout(generation: UInt64) {
    lock.lock()
    guard let session = active, session.generation == generation else {
      lock.unlock()
      return
    }
    active = nil
    cancelTimerLocked()
    lock.unlock()
    teardown(session, sendDeactivate: true)
  }
}
