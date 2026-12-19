#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit

/// One ApexDriver session's hold on UCU's `ElectronAccess`: Electron apps (Deck, Slack, VS Code) and
/// Chromium pages read as their frame until it is switched on. An ApexDriver session is not a UCU turn,
/// so it pins its own tokens.
///
/// `hold` runs on the session's action queue; `close` runs on the registry's thread while the registry
/// holds its lock, so `close` never calls into an app: it unpins at once and hands the switch-off (the
/// accessibility writes) to `later`.
///
/// Each bind gets a fresh token, pinned and recorded before the switch, so a `close` that lands mid-switch
/// always finds it. Its unpin makes `ensure`'s own liveness check switch the app back off; if `ensure` is
/// already past that check, the release from `later` does it.
final class DriverPageAccess {
  private let electron: ElectronAccess
  private let later: (@escaping () -> Void) -> Void
  private let key = "driver:" + UUID().uuidString
  private let lock = NSLock()
  private var held: String?
  private var closed = false
  private var serial = 0

  init(_ electron: ElectronAccess,
    later: @escaping (@escaping () -> Void) -> Void = { DispatchQueue.global(qos: .utility).async(execute: $0) }) {
    self.electron = electron
    self.later = later
  }

  /// Switches `app`'s page tree on for this bind, then lets go of the previous bind's. Binding the same app
  /// again never switches it off in between.
  func hold(_ app: NSRunningApplication) {
    lock.lock()
    guard !closed else { lock.unlock(); return }
    serial += 1
    let token = "\(key):\(app.processIdentifier):\(serial)"
    let previous = held
    held = token
    electron.pin(token)
    lock.unlock()
    electron.ensure(app, token: token)
    if let previous { electron.unpin(previous); electron.release(previous) }
  }

  /// The session ended. Lock-only here; the switch-off runs later, off the caller's lock.
  func close() {
    lock.lock()
    closed = true
    let token = held
    held = nil
    lock.unlock()
    guard let token else { return }
    electron.unpin(token)
    later { [electron] in electron.release(token) }
  }
}
#endif
