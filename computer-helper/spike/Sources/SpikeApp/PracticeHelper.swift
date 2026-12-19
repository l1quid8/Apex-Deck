#if APEX_DRIVER_PRACTICE
#if !DEBUG || !APEXDRIVER_PREVIEW || APEX_DEV_HMR || APEX_NIGHTLY
#error("Practice requires a standalone debug build")
#endif
import AppKit
import SpikeCore

/// Never starts Server, opens a listener, or admits a normal computer-use turn.
/// stdin belongs to the child host, stdout is the Island's independent stop socket.
enum PracticeHelper {
  private static let driver = DriverRegistry()
  private static let activity = ActivityTap(Latch())
  private static let fixture = Process()
  private static let executable = URL(fileURLWithPath: CommandLine.arguments[0])
    .deletingLastPathComponent().appendingPathComponent("Practice.app/Contents/MacOS/LiveFixture")

  static func matches(_ app: NSRunningApplication) -> Bool {
    fixture.isRunning && app.processIdentifier == fixture.processIdentifier && !app.isTerminated &&
      app.bundleIdentifier == "test.apexdriver.practice" && app.executableURL?.path == executable.path
  }

  // The app may still be presenting consent or restoring focus. Wait for the
  // specific child window, never choose another app based on z-order.
  static func readyWindow() throws -> LiveTargetChoice.Row {
    let until = ProcessInfo.processInfo.systemUptime + 3
    while fixture.isRunning && ProcessInfo.processInfo.systemUptime < until {
      let pid = fixture.processIdentifier
      if let app = NSRunningApplication(processIdentifier: pid), matches(app),
        let row = LiveHelperBackend.windowRows().first(where: { $0.pid == pid && $0.layer == 0 && $0.alpha > 0 }),
        BackgroundSupport.allWindows(root: AXUIElementCreateApplication(pid)).contains(where: {
          windowNumber($0) == row.windowID && string($0, kAXTitleAttribute) == "Driver Dev Practice" && rect($0) != nil
        }) { return row }
      Thread.sleep(forTimeInterval: 0.05)
    }
    throw Refusal("target_unavailable")
  }

  static func check(_ target: WindowTarget) throws {
    guard matches(target.app), windowNumber(target.window) == target.windowID,
      Server.sessionAvailable() else { throw Refusal("target_gone") }
  }

  static func run() {
    signal(SIGPIPE, SIG_IGN)
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    guard Server.sessionAvailable(), AXIsProcessTrusted(), CGPreflightListenEventAccess() else {
      fputs("Driver Dev requires an unlocked Mac, Accessibility and Input Monitoring.\n", stderr)
      exit(1)
    }
    fixture.executableURL = executable
    fixture.arguments = ["--practice", "--delay", "600"]
    fixture.standardInput = FileHandle.nullDevice
    fixture.standardOutput = FileHandle.nullDevice
    fixture.terminationHandler = { _ in NSLog("[Driver Dev] practice window exited"); driver.stop(); exit(0) }
    do { try fixture.run() } catch { fputs("Could not launch the practice window.\n", stderr); exit(1) }
    driver.backendFactory = { LiveHelperBackend(activity: activity) }
    activity.onEscape = { driver.escape(at: ProcessInfo.processInfo.systemUptime) }
    activity.onTapLoss = { NSLog("[Driver Dev] lost input monitoring"); driver.stop() }
    activity.onHuman = { driver.human($0) }
    activity.start()
    guard activity.tap != nil else { finish() }
    DispatchQueue.global(qos: .userInitiated).async {
      // Any write or EOF on this private endpoint revokes this single session.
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
        (try? readyWindow()) != nil,
        driver.reserve(session, channel: STDIN_FILENO, lease: ActionLease()) else { return }
      Wire.lines(fd: STDIN_FILENO, limit: LiveSession.maxRequestLine) { driver.receive(session, $0) }
    }
    app.run()
  }

  private static func finish() -> Never {
    driver.stop()
    if fixture.isRunning { fixture.terminate() }
    exit(0)
  }
}
#endif
