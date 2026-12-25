#if APEX_DRIVER_DEV_LIVE
#if !DEBUG || !APEXDRIVER_PREVIEW || APEX_DRIVER_PRACTICE || APEX_DEV_HMR || APEX_NIGHTLY
#error("Driver Dev requires a standalone debug build")
#endif
import AppKit
import SpikeCore

/// `npm run driver:dev -- --live`: the shipped ApexDriver backend for one session, started by the Dev Island. It opens no
/// listener and admits no computer-use turn. stdin belongs to the child Host, stdout is the Island's own Stop.
enum DevHelper {
  private static let driver = DriverRegistry()
  private static let activity = ActivityTap(Latch())
  private static let electron = ElectronAccess()

  static func run() {
    signal(SIGPIPE, SIG_IGN)
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    guard Server.sessionAvailable(), AXIsProcessTrusted(), CGPreflightListenEventAccess(), CGPreflightScreenCaptureAccess() else {
      fputs("Driver Dev requires an unlocked Mac, Accessibility, Input Monitoring and Screen Recording.\n", stderr)
      exit(1)
    }
    driver.backendFactory = { LiveHelperBackend(activity: activity, electron: electron) }
    activity.onEscape = { driver.escape(at: ProcessInfo.processInfo.systemUptime) }
    activity.onTapLoss = { NSLog("[Driver Dev] lost input monitoring"); driver.stop(reason: .tapLoss) }
    activity.onHuman = { driver.human($0) }
    activity.start()
    guard activity.tap != nil else { finish() }
    DispatchQueue.global(qos: .userInitiated).async {
      // Any write or EOF on this private endpoint ends this single session.
      var byte: UInt8 = 0
      while read(STDOUT_FILENO, &byte, 1) < 0 && errno == EINTR {}
      finish()
    }
    DispatchQueue.global(qos: .userInitiated).async {
      defer { finish() }
      guard let line = Wire.firstLine(fd: STDIN_FILENO, limit: 1024, timeout: 5),
        let request = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
        request["method"] as? String == "driver/reserve", let params = request["params"] as? [String: Any],
        let session = DriverRegistry.session(params),
        driver.reserve(session, channel: STDIN_FILENO, lease: ActionLease()) else { return }
      Wire.lines(fd: STDIN_FILENO, limit: LiveSession.maxRequestLine) { driver.receive(session, $0) }
    }
    app.run()
  }

  private static func finish() -> Never {
    driver.stop()
    exit(0)
  }
}
#endif
