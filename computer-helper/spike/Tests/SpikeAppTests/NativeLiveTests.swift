import AppKit
import XCTest
import SpikeCore
@testable import SpikeApp

/// Drives a real app through the helper's tool path, in the background and then in the foreground.
/// The foreground half moves the real pointer, so it only runs when APEX_LIVE_NATIVE names a bundle ID.
final class NativeLiveTests: XCTestCase {
  private func liveServer(_ bundle: String) throws -> Server {
    let server = Server()
    let turn: [String: Any] = ["threadId": "thread", "participantId": "agent", "turnToken": String(repeating: "b", count: 64),
      "enabled": true, "effectiveAccess": "full", "grantScope": "scope"]
    _ = try server.turns.register(turn, control: -1)
    server.activeState.token = try server.turns.bind(turn, latch: server.latch)
    server.latch.setTap(true)
    server.ax.targetBundle = bundle
    server.activeState.target = bundle
    return server
  }
  private func text(_ result: [String: Any]) -> String {
    ((result["content"] as? [[String: Any]])?.first?["text"] as? String) ?? ""
  }
  func testReadScreenshotClickAndTypeThroughTheToolPath() throws {
    guard let bundle = ProcessInfo.processInfo.environment["APEX_LIVE_NATIVE"] else { throw XCTSkip("live only") }
    let server = try liveServer(bundle)
    let started = ProcessInfo.processInfo.systemUptime
    let reading = text(try server.call(["name": "read_screen", "arguments": [:]], id: "r1"))
    print("LIVE read_screen", bundle, "ms", Int((ProcessInfo.processInfo.systemUptime - started) * 1000), "bytes", reading.utf8.count)
    XCTAssertTrue(reading.hasPrefix("snapshot: "))
    guard #available(macOS 14.2, *) else { return }
    let shot = try server.call(["name": "get_screenshot", "arguments": [:]], id: "s1")
    let scope = try XCTUnwrap(server.activeState.imageScope)
    XCTAssertEqual((shot["content"] as? [[String: Any]])?.last?["type"] as? String, "image")
    let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
    let pointer = NSEvent.mouseLocation
    let quiet = try server.call(["name": "click_point", "arguments": ["snapshot": scope.snapshot, "x": Double(scope.width) / 2, "y": Double(scope.height) / 2]], id: "c0")
    XCTAssertTrue(text(quiet).hasPrefix("clicked (background)"), text(quiet))
    XCTAssertEqual(NSWorkspace.shared.frontmostApplication?.processIdentifier, front, "background leaves the front app alone")
    XCTAssertEqual(NSEvent.mouseLocation, pointer, "background leaves the pointer alone")
    _ = try server.call(["name": "get_screenshot", "arguments": [:]], id: "s2")
    let again = try XCTUnwrap(server.activeState.imageScope)
    let clicked = try server.call(["name": "click_point", "arguments": ["snapshot": again.snapshot, "x": Double(again.width) / 2, "y": Double(again.height) / 2, "foreground": true]], id: "c1")
    XCTAssertTrue(text(clicked).hasPrefix("clicked (foreground)"), text(clicked))
    XCTAssertEqual(NSWorkspace.shared.frontmostApplication?.bundleIdentifier, bundle, "foreground: true brings the target forward")
    let pressed = try server.call(["name": "press_key", "arguments": ["snapshot": again.snapshot, "key": "Escape"]], id: "k1")
    XCTAssertTrue(text(pressed).hasPrefix("pressed"))
  }
  /// The subrole decode and the ancestry walk against real elements. Most controls, and every
  /// application root, have no subrole at all: an app answers that with `noValue` or
  /// `attributeUnsupported`, and reading either as a failed read refuses every set_value.
  func testSafetyCheckAgreesWithRealElements() throws {
    guard ProcessInfo.processInfo.environment["APEX_LIVE_NATIVE"] != nil else { throw XCTSkip("live only") }
    let front = try XCTUnwrap(NSWorkspace.shared.frontmostApplication)
    let root = AXUIElementCreateApplication(front.processIdentifier)
    XCTAssertEqual(readString(root, kAXSubroleAttribute), .empty, "an app root has no subrole, it is not unreadable")
    XCTAssertEqual(readString(root, kAXRoleAttribute), .value(kAXApplicationRole))
    guard let window = element(root, kAXFocusedWindowAttribute) else { throw XCTSkip("no focused window") }
    if case .failed = readString(window, kAXSubroleAttribute) { XCTFail("a real window's subrole read failed") }
    // The point of the whole walk: a real chain has to reach the app's own root.
    XCTAssertTrue(safe(window, root: front.processIdentifier), "a real window's ancestry reaches its app root")
    XCTAssertFalse(safe(window, root: front.processIdentifier + 1), "another process's root is no stand-in")
  }
}
