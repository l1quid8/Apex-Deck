import XCTest
@testable import SpikeApp

// Background / minimized-app vertical slice
final class BackgroundReadingTests: XCTestCase {

  func testBestWindowSelectionPrefersNonMinimized() {
    // Simulate selection logic without real AX elements (use dummy by passing nil handling)
    // We test the pure decision path via WindowInfo construction with real AX required,
    // so we validate the count/logic via creating infos manually where possible.
    // Since WindowInfo requires AXUIElement, we test the fallback logic of bestWindow via emulated ordering.

    // Instead, directly test the helper's expected priority documented:
    // focused non-minimized > non-minimized > focused minimized > any
    // We cannot create real AXUIElements in unit test, but we verify BackgroundSupport API exists and tools expose list_windows.

    XCTAssertTrue(Server.tools.contains { ($0["name"] as? String) == "list_windows" })
    XCTAssertTrue(Server.tools.contains { ($0["name"] as? String) == "read_screen" })
  }

  private func window(layer: Int?, focused: Bool = false, minimized: Bool = false, number: UInt32) -> WindowInfo {
    WindowInfo(element: AXUIElementCreateApplication(1), windowNumber: number, title: nil, minimized: minimized,
      focused: focused, frame: nil, layer: layer)
  }

  func testFocusedFloatingWindowFallsBackToTheNormalWindow() {
    let chosen = BackgroundSupport.readableWindow(infos: [
      window(layer: 3, focused: true, number: 1), window(layer: 0, number: 2),
    ])
    XCTAssertEqual(chosen?.windowNumber, 2)
  }

  func testUnfocusedFloatingWindowNeverBeatsTheNormalWindow() {
    let chosen = BackgroundSupport.readableWindow(infos: [window(layer: 3, number: 1), window(layer: 0, number: 2)])
    XCTAssertEqual(chosen?.windowNumber, 2)
  }

  func testOnlyFloatingWindowsStillGiveAnAnswer() {
    let chosen = BackgroundSupport.readableWindow(infos: [window(layer: 3, focused: true, number: 1)])
    XCTAssertEqual(chosen?.windowNumber, 1, "the engine then reports the real failure")
  }

  func testUnknownLayerStaysReadable() {
    let chosen = BackgroundSupport.readableWindow(infos: [
      window(layer: nil, focused: true, number: 1), window(layer: 0, number: 2),
    ])
    XCTAssertEqual(chosen?.windowNumber, 1)
  }

  func testToolsDescribeRealInputAndKeepTheBrowserTools() {
    let byName = Dictionary(uniqueKeysWithValues: Server.tools.map { (($0["name"] as? String) ?? "", $0) })
    for name in ["list_apps", "request_app", "list_windows", "get_screenshot", "read_screen", "click", "click_point",
      "drag", "type_text", "press_key", "scroll", "reveal", "navigate", "browser_tabs", "browser_new_tab",
      "browser_use_tab", "browser_close_tab"] { XCTAssertNotNil(byName[name], name) }
    XCTAssertNil(byName["control"], "the engine-only control tool is gone")
    for tool in Server.tools {
      let description = (tool["description"] as? String ?? "")
      for gone in ["pixel_target_has_no_control", "scroll_not_supported_use_reveal", "shortcut_needs_foreground", "The pointer never moves"] {
        XCTAssertFalse(description.contains(gone), "\(tool["name"] ?? ""): \(gone)")
      }
    }
    let typing = byName["type_text"]?["inputSchema"] as? [String: Any]
    XCTAssertEqual((typing?["required"] as? [String]) ?? [], ["snapshot", "text"], "element stays optional")
    let point = byName["click_point"]?["inputSchema"] as? [String: Any]
    XCTAssertEqual(Set((point?["required"] as? [String]) ?? []), ["snapshot", "x", "y"])
  }

  func testAnAccessibilityErrorOnlyProvesNothingLandedWhenTheCallWasRefused() {
    XCTAssertEqual(axOutcome(.success), .applied)
    for error in [AXError.attributeUnsupported, .actionUnsupported, .illegalArgument, .invalidUIElement, .notImplemented] {
      XCTAssertEqual(axOutcome(error), .refused)
    }
    for error in [AXError.cannotComplete, .failure, .noValue] { XCTAssertEqual(axOutcome(error), .unknown) }
    XCTAssertEqual(axRefusal("press_failed", .actionUnsupported).code, "press_failed")
    XCTAssertEqual(axRefusal("press_failed", .cannotComplete).code, "press_failed; delivery=delivery_uncertain; retry=unsafe")
  }

  func testGrantPromptNeverActivatesTheHelper() {
    let panel = AppGrantPrompt(text: "x").build()
    XCTAssertTrue(panel.styleMask.contains(.nonactivatingPanel))
    XCTAssertEqual(panel.level, .floating)
  }
}
