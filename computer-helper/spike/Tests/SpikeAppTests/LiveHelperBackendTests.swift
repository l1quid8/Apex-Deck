#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
import SpikeCore
@testable import SpikeApp

final class LiveHelperBackendTests: XCTestCase {
  private func row(_ pid: Int32, layer: Int = 0, alpha: Double = 1, frame: CGRect = CGRect(x: 0, y: 0, width: 400, height: 300)) -> LiveTargetChoice.Row {
    LiveTargetChoice.Row(pid: pid, windowID: UInt32(pid) + 100, layer: layer, alpha: alpha, frame: frame)
  }
  private func choose(_ rows: [LiveTargetChoice.Row], _ bundles: [Int32: String]) -> LiveTargetChoice.Row? {
    LiveTargetChoice.choose(rows: rows, ownPID: 1, bundle: { bundles[$0] })
  }

  func testChoosesTheFrontMostAllowedWindow() {
    XCTAssertEqual(choose([row(10), row(11)], [10: "com.apple.calculator", 11: "com.apple.notes"])?.pid, 10)
  }

  func testSkipsTheDriversOwnSurfacesAndNonNormalWindows() {
    let rows = [row(1), row(2), row(3, layer: 25), row(4, alpha: 0), row(5, frame: .zero), row(6)]
    let bundles: [Int32: String] = [1: "dev.apexdeck.unified-computer-use", 2: "dev.apexdeck.driver", 3: "com.apple.notes",
      4: "com.apple.notes", 5: "com.apple.notes", 6: "com.apple.calculator"]
    XCTAssertEqual(choose(rows, bundles)?.pid, 6)
  }

  func testRefusesApexDeckSecuritySurfacesAndUnknownOwnersInsteadOfLookingBehindThem() {
    let behind = row(20)
    for bundle in ["dev.apexdeck.app", "dev.apexdeck.desktop", "com.apple.SecurityAgent", "com.apple.loginwindow",
      "com.apple.keychainaccess", "com.apple.Passwords", "com.apple.UserNotificationCenter"] {
      XCTAssertNil(choose([row(10), behind], [10: bundle, 20: "com.apple.calculator"]), bundle)
    }
    XCTAssertNil(choose([row(10), behind], [20: "com.apple.calculator"]))            // no bundle ID
    XCTAssertNil(choose([row(10), behind], [10: "not a bundle", 20: "com.apple.calculator"]))
    XCTAssertNil(choose([], [:]))
  }

  func testSystemSettingsIsAllowedButTheDriverAndLoginWindowStayRefused() {
    XCTAssertEqual(choose([row(10)], [10: "com.apple.systempreferences"])?.pid, 10)
    XCTAssertEqual(choose([row(10)], [10: "com.apple.Safari"])?.pid, 10)
    XCTAssertEqual(choose([row(10)], [10: "com.apple.finder"])?.pid, 10)
    XCTAssertTrue(LiveTargetChoice.allowed("com.apple.systempreferences"))
    XCTAssertFalse(LiveTargetChoice.allowed("dev.apexdeck.driver"))
    XCTAssertFalse(LiveTargetChoice.allowed("com.apple.loginwindow"))
    // The Driver's own surface is skipped (the app behind it decides), never a target.
    XCTAssertEqual(choose([row(2), row(3)], [2: "dev.apexdeck.driver", 3: "com.apple.systempreferences"])?.pid, 3)
  }

  private func hinted(_ rows: [LiveTargetChoice.Row], _ hint: LiveTargetHint, _ bundles: [Int32: String]) -> Result<LiveTargetChoice.Row, Refusal> {
    LiveTargetChoice.chooseHinted(rows: rows, hint: hint, bundle: { bundles[$0] })
  }

  func testHintPicksTheAppThePersonWasInNotTheFrontMostWindow() throws {
    let rows = [row(10), row(11)]
    let bundles: [Int32: String] = [10: "com.apple.safari", 11: "com.apple.systempreferences"]
    XCTAssertEqual(try hinted(rows, LiveTargetHint(pid: 11, bundle: "com.apple.systempreferences", windowID: nil), bundles).get().pid, 11)
    // A remembered window id wins over the app's front window.
    let second = LiveTargetChoice.Row(pid: 11, windowID: 999, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 0, width: 300, height: 300))
    XCTAssertEqual(try hinted([row(11), second], LiveTargetHint(pid: 11, bundle: "com.apple.systempreferences", windowID: 999), bundles).get().windowID, 999)
    // Each goal re-picks: a different hint gives a different app from the same window list.
    XCTAssertEqual(try hinted(rows, LiveTargetHint(pid: 10, bundle: "com.apple.Safari", windowID: nil), bundles).get().pid, 10)
  }

  func testHintFailsClosed() {
    let bundles: [Int32: String] = [10: "com.apple.safari", 11: "dev.apexdeck.driver", 12: "com.apple.loginwindow", 13: "com.apple.finder"]
    func code(_ r: Result<LiveTargetChoice.Row, Refusal>) -> String? { if case .failure(let e) = r { return e.code }; return nil }
    // pid reused by another app since the press
    XCTAssertEqual(code(hinted([row(10)], LiveTargetHint(pid: 10, bundle: "com.apple.notes", windowID: nil), bundles)), "target_gone")
    // no usable window
    XCTAssertEqual(code(hinted([row(10, alpha: 0), row(10, layer: 25)], LiveTargetHint(pid: 10, bundle: "com.apple.Safari", windowID: nil), bundles)), "target_gone")
    XCTAssertEqual(code(hinted([row(12)], LiveTargetHint(pid: 12, bundle: "com.apple.loginwindow", windowID: nil), bundles)), "target_refused")
    XCTAssertEqual(code(hinted([row(11)], LiveTargetHint(pid: 11, bundle: "dev.apexdeck.driver", windowID: nil), bundles)), "target_refused")
    // Finder is an app like any other
    XCTAssertNil(code(hinted([row(13)], LiveTargetHint(pid: 13, bundle: "com.apple.finder", windowID: nil), bundles)))
  }

  func testTargetErrorsAndDialAreRefusedBeforeBinding() {
    let backend = LiveHelperBackend(activity: nil)
    XCTAssertThrowsError(try backend.observe(view: 1, detail: "ax", crop: nil))
    XCTAssertThrowsError(try backend.dial(view: 1, ref: "e1", op: "begin", value: nil))
    XCTAssertThrowsError(try backend.deliver(.click(ref: "e1"), view: 1, id: String(repeating: "1", count: 32), guardOpen: {}))
    backend.abortDial(); backend.close(); backend.close()
  }

  func testShortCodeKeepsOnlyTheFirstToken() {
    XCTAssertEqual(LiveHelperBackend.shortCode(Refusal("field_changed_before_dispatch; read again")), "field_changed_before_dispatch")
    XCTAssertEqual(LiveHelperBackend.shortCode(NSError(domain: "x", code: 1)), "not_delivered")
  }
}
#endif
