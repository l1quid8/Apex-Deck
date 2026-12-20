#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
import SpikeCore
@testable import SpikeApp

/// Optional local acceptance check. Only the new, empty profile can be bound.
/// No screenshots are written to disk or submitted to a provider.
final class BraveImageTests: XCTestCase {
  func testWindowImageAndPasswordRefusal() throws {
    guard ProcessInfo.processInfo.environment["APEX_DRIVER_TEST_BRAVE_IMAGE"] == "1" else {
      throw XCTSkip("Requires an unlocked Mac, Brave, AX and Screen Recording")
    }
    guard AXIsProcessTrusted(), CGPreflightScreenCaptureAccess() else { throw Refusal("no_permissions") }
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: root) }
    let page = root.appendingPathComponent("test.html")
    try """
    <title>Image check</title><body style="background:#1462ed"><button>Blue sky</button>
    <script>setTimeout(()=>{document.body.innerHTML='<input type="password" aria-label="Login">';document.title='Secure check'},8500)</script>
    """.write(to: page, atomically: true, encoding: .utf8)
    let child = Process()
    child.executableURL = URL(fileURLWithPath: "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser")
    child.arguments = ["--user-data-dir=" + root.appendingPathComponent("profile").path,
      "--no-first-run", "--no-default-browser-check", "--disable-background-networking", "--disable-sync",
      "--window-size=900,680", "--app=" + page.absoluteString]
    child.standardOutput = FileHandle.nullDevice
    child.standardError = FileHandle.nullDevice
    try child.run()
    defer { if child.isRunning { child.terminate() }; child.waitUntilExit() }
    let pid = child.processIdentifier
    let app = AXUIElementCreateApplication(pid)
    let backend = LiveHelperBackend(activity: nil, electron: ElectronAccess())
    defer { backend.close() }
    var view: UInt64 = 0
    var bound = false, sawBlue = false, sawSecure = false
    let deadline = ProcessInfo.processInfo.systemUptime + 16
    while child.isRunning, ProcessInfo.processInfo.systemUptime < deadline {
      RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.15))
      guard let window = BackgroundSupport.allWindows(root: app).first(where: {
        string($0, kAXTitleAttribute)?.contains("check") == true
      }), let number = windowNumber(window), let frame = rect(window),
        LiveHelperBackend.windowRows().contains(where: { $0.pid == pid && $0.windowID == number }) else { continue }
      if !bound {
        guard let info = try? backend.bindTarget(hint: LiveTargetHint(pid: pid, bundle: "com.brave.Browser", windowID: number)) else { continue }
        guard info.pid == pid else { throw Refusal("wrong_target") }
        bound = true
      }
      let scan = LiveProjector().read(window: window, windowID: number, frame: frame, checkImage: true, requireWebArea: true)
      let secure = scan.nodes.contains { Policy.protectedRole($0.role, $0.subrole) }
      view += 1
      let result = try backend.observe(view: view, detail: "ax+safe-image-v1", crop: nil, exempt: [])
      let image = result["image"] as? [String: String]
      if secure {
        XCTAssertFalse(scan.imageSafe)
        XCTAssertNil(image)
        sawSecure = true
        break
      }
      if sawBlue { continue }
      guard let b64 = image?["base64"], let data = Data(base64Encoded: b64),
        let bitmap = NSBitmapImageRep(data: data),
        let color = bitmap.colorAt(x: bitmap.pixelsWide / 2, y: bitmap.pixelsHigh / 2)?.usingColorSpace(.deviceRGB)
      else { continue }
      if color.blueComponent > 0.7 && color.redComponent < 0.3 {
        sawBlue = true
        XCTAssertEqual(result["image_size"] as? [Int], [bitmap.pixelsWide, bitmap.pixelsHigh])
      }
    }
    XCTAssertTrue(bound)
    XCTAssertTrue(sawBlue)
    XCTAssertTrue(sawSecure)
  }
}
#endif
