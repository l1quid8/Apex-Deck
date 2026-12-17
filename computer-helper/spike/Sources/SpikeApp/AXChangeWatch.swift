import ApplicationServices
import Foundation
import SpikeCore

/// Wakes a checked action's wait as soon as the target app reports a change, so a quick effect is
/// sampled promptly instead of on the next 200 ms beat. Created per action and torn down with it.
/// Follows `EntryEvents`: the observer's source lives in a private run-loop mode that only this
/// object pumps, on the action's own thread, so no other queued work runs inside the wait.
/// The callback only signals; it makes no accessibility calls. If the observer can't be made,
/// `wait` just sleeps, so the check polls exactly as before (never an error).
final class AXChangeWatch: WakeSource {
  static let notifications: [String] = [
    kAXValueChangedNotification, kAXFocusedUIElementChangedNotification, kAXWindowCreatedNotification,
    kAXUIElementDestroyedNotification, kAXSelectedChildrenChangedNotification, kAXTitleChangedNotification,
    kAXSelectedTextChangedNotification,
  ]
  private static let mode = CFRunLoopMode("dev.apexdeck.ucu.change-watch" as CFString)
  private let signal = WakeSignal()
  private let loop = CFRunLoopGetCurrent()!
  private var observer: AXObserver?
  private var app: AXUIElement?
  private var subscribed: [String] = []

  init(pid: pid_t) {
    let app = AXUIElementCreateApplication(pid)
    var created: AXObserver?
    guard AXObserverCreate(pid, { _, _, _, refcon in
      guard let refcon else { return }
      Unmanaged<WakeSignal>.fromOpaque(refcon).takeUnretainedValue().signal()
    }, &created) == .success, let created else { return }
    let context = Unmanaged.passUnretained(signal).toOpaque()
    for name in Self.notifications where AXObserverAddNotification(created, app, name as CFString, context) == .success {
      subscribed.append(name)
    }
    guard !subscribed.isEmpty else { return }
    observer = created
    self.app = app
    CFRunLoopAddSource(loop, AXObserverGetRunLoopSource(created), Self.mode)
  }

  /// Blocks up to `timeout`, returning true as soon as a notification arrived.
  func wait(timeout: Double) -> Bool {
    guard observer != nil else { Thread.sleep(forTimeInterval: timeout); return false }
    if signal.wait(timeout: 0) { return true }
    // Handling a source ends the run; a handled notification has signalled by then.
    CFRunLoopRunInMode(Self.mode, timeout, true)
    return signal.wait(timeout: 0)
  }

  /// The checked action's wait: early on a signal, otherwise 200 ms polls up to `seconds`.
  func wait(_ seconds: Double) {
    ActionWait.wait(seconds, wake: self, now: { ProcessInfo.processInfo.systemUptime })
  }

  func stop() {
    guard let observer else { return }
    CFRunLoopRemoveSource(loop, AXObserverGetRunLoopSource(observer), Self.mode)
    if let app { for name in subscribed { AXObserverRemoveNotification(observer, app, name as CFString) } }
    self.observer = nil
  }

  deinit { stop() }
}
