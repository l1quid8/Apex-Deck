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
      "com.apple.systempreferences", "com.apple.keychainaccess", "com.apple.Passwords", "com.apple.UserNotificationCenter"] {
      XCTAssertNil(choose([row(10), behind], [10: bundle, 20: "com.apple.calculator"]), bundle)
    }
    XCTAssertNil(choose([row(10), behind], [20: "com.apple.calculator"]))            // no bundle ID
    XCTAssertNil(choose([row(10), behind], [10: "not a bundle", 20: "com.apple.calculator"]))
    XCTAssertNil(choose([], [:]))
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
