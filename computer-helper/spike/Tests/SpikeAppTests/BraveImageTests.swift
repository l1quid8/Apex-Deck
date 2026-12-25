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

  /// The browser's own address bar takes exactly the words, even when it would complete them from history, and Return
  /// goes to those words. Real keys (Delete and Return) reach only the new, empty profile's window.
  /// `APEX_DRIVER_TEST_BRAVE_ADDRESS`: a page served on this Mac, such as http://127.0.0.1:8765/index.html
  func testAddressBarTakesExactlyTheWords() throws {
    guard let address = ProcessInfo.processInfo.environment["APEX_DRIVER_TEST_BRAVE_ADDRESS"], address.hasPrefix("http://127.0.0.1:") else {
      throw XCTSkip("Requires an unlocked Mac, Brave, AX, Screen Recording and a page served on this Mac")
    }
    guard AXIsProcessTrusted(), CGPreflightScreenCaptureAccess() else { throw Refusal("no_permissions") }
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: root) }
    let child = Process()
    child.executableURL = URL(fileURLWithPath: "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser")
    child.arguments = ["--user-data-dir=" + root.path, "--no-first-run", "--no-default-browser-check",
      "--disable-background-networking", "--disable-sync", "--window-size=900,680", address]
    child.standardOutput = FileHandle.nullDevice
    child.standardError = FileHandle.nullDevice
    try child.run()
    defer { if child.isRunning { child.terminate() }; child.waitUntilExit() }
    let pid = child.processIdentifier, app = AXUIElementCreateApplication(pid)
    func pump(_ s: Double) { RunLoop.current.run(until: Date(timeIntervalSinceNow: s)) }
    func eventually<T>(_ what: String, _ read: () throws -> T?) throws -> T {
      let deadline = ProcessInfo.processInfo.systemUptime + 12
      repeat { if let v = try read() { return v }; pump(0.1) } while ProcessInfo.processInfo.systemUptime < deadline
      throw Refusal("timeout_" + what)
    }
    // Keys are refused unless something is watching for a person's own input.
    let watcher = ActivityTap(Latch())
    watcher.start()
    defer { watcher.tap.map(CFMachPortInvalidate) }
    let backend = LiveHelperBackend(activity: watcher, electron: ElectronAccess())
    defer { backend.close() }
    let (window, number): (AXUIElement, CGWindowID) = try eventually("window") {
      guard let w = BackgroundSupport.allWindows(root: app).first(where: { string($0, kAXTitleAttribute)?.contains("probe page") == true }),
        let n = windowNumber(w), LiveHelperBackend.windowRows().contains(where: { $0.pid == pid && $0.windowID == n }) else { return nil }
      return (w, n)
    }
    _ = try eventually("bind") { try? backend.bindTarget(hint: LiveTargetHint(pid: pid, bundle: "com.brave.Browser", windowID: number)) }
    var view: UInt64 = 0, act = 0
    func look() throws -> [String: Any] {
      view += 1
      return try backend.observe(view: view, detail: "ax+safe-image-v1", crop: nil, exempt: [])
    }
    func bar(_ seen: [String: Any]) -> [String: Any]? {
      (seen["elements"] as? [[String: Any]] ?? []).first { $0["role"] as? String == "AXTextField" && ($0["label"] as? String ?? "").contains("Address") }
    }
    func fill(_ words: String) throws {
      let ref: String = try eventually("bar") { try bar(look())?["ref"] as? String }
      try backend.revalidateReplacement(view: view, ref: ref, exempt: [], check: {})
      act += 1
      let proven = try backend.deliver(.replace(ref: ref, text: words), view: view, id: "address-\(act)", checkDelivery: { _ in })
      XCTAssertEqual(proven, true, "the words were proven to be there")
      let after = try look()
      XCTAssertTrue(after["withheld"] is NSNull || after["withheld"] == nil, "\(after["withheld"] ?? "")")
      XCTAssertEqual(bar(after)?["value"] as? String, words)
    }
    /// Return on its own, or into the bar, which its list of suggestions covers now.
    func enter(named: Bool) throws {
      let seen = try look()
      act += 1
      if named {
        let ref = try XCTUnwrap(bar(seen)?["ref"] as? String)
        XCTAssertThrowsError(try backend.revalidateClick(view: view, ref: ref, exempt: []), "the list covers it, so it is never clicked")
        try backend.revalidateReturn(view: view, ref: ref, exempt: [])
        _ = try backend.deliver(.pressKeyIn(ref: ref, keys: "return"), view: view, id: "address-\(act)", checkDelivery: { _ in })
      } else {
        try backend.revalidateWindow(view: view, exempt: [])
        _ = try backend.deliver(.pressKey(keys: "return"), view: view, id: "address-\(act)", checkDelivery: { _ in })
      }
    }
    func page() -> String? {
      LivePageTracker.document(window, isWebArea: { string($0, kAXRoleAttribute) == "AXWebArea" },
        children: { attr($0, kAXChildrenAttribute) as? [AXUIElement] ?? [] }).first.flatMap { LiveWebView.address($0)?.absoluteString }
    }
    for visit in ["?once", "", ""] {
      try fill(address + visit)
      try enter(named: visit.isEmpty)
      _ = try eventually("page") { page() == address + visit ? true : nil }
    }
    // Precondition: the browser does complete these words from its history.
    let field: AXUIElement = try eventually("field") {
      func find(_ e: AXUIElement, _ d: Int) -> AXUIElement? {
        let role = string(e, kAXRoleAttribute)
        if role == "AXTextField" { return e }
        guard d < 16, role != "AXWebArea" else { return nil }
        for c in attr(e, kAXChildrenAttribute) as? [AXUIElement] ?? [] { if let f = find(c, d + 1) { return f } }
        return nil
      }
      return find(window, 0)
    }
    XCTAssertEqual(AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue), .success)
    XCTAssertEqual(AXUIElementSetAttributeValue(field, kAXValueAttribute as CFString, "127.0" as CFString), .success)
    pump(0.3)
    XCTAssertNotEqual(string(field, kAXValueAttribute), "127.0", "the browser completes it")
    try fill("127.0")
    try enter(named: true)
    let went = try eventually("other page") { page().flatMap { $0 == address ? nil : $0 } }
    XCTAssertFalse(went.hasPrefix("http://127.0.0.1"), "Return went to the words, not to the completed address: \(went)")
  }
}
#endif
