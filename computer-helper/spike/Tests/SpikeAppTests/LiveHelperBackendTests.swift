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

  func testRefusesSecuritySurfacesAndUnknownOwnersInsteadOfLookingBehindThem() {
    let behind = row(20)
    for bundle in ["com.apple.SecurityAgent", "com.apple.loginwindow",
      "com.apple.keychainaccess", "com.apple.Passwords", "com.apple.UserNotificationCenter"] {
      XCTAssertNil(choose([row(10), behind], [10: bundle, 20: "com.apple.calculator"]), bundle)
    }
    XCTAssertNil(choose([row(10), behind], [20: "com.apple.calculator"]))            // no bundle ID
    XCTAssertNil(choose([row(10), behind], [10: "not a bundle", 20: "com.apple.calculator"]))
    XCTAssertNil(choose([], [:]))
  }

  /// 2026-12-18: "how is it that apexdriver cannot use the mouse and keyboard for apex deck by my voice
  /// command?" Deck was refused (`target_refused`). It is an app like any other now; the Driver's own
  /// windows (Island, consent, Autopilot) and the UCU helper are still never targets.
  func testApexDeckIsATargetButTheDriversOwnSurfacesAreNot() {
    XCTAssertTrue(LiveTargetChoice.allowed("dev.apexdeck.app"))
    XCTAssertEqual(choose([row(10), row(20)], [10: "dev.apexdeck.app", 20: "com.apple.calculator"])?.pid, 10)
    XCTAssertEqual(try hinted([row(10)], LiveTargetHint(pid: 10, bundle: "dev.apexdeck.app", windowID: nil),
      [10: "dev.apexdeck.app"]).get().pid, 10)
    XCTAssertEqual(choose([row(2), row(3), row(10)], [2: "dev.apexdeck.driver", 3: "dev.apexdeck.unified-computer-use",
      10: "dev.apexdeck.app"])?.pid, 10)
    func code(_ r: Result<LiveTargetChoice.Row, Refusal>) -> String? { if case .failure(let e) = r { return e.code }; return nil }
    // A hint at the Driver itself is skipped by bindTarget before this; if one ever got here it stays refused.
    XCTAssertFalse(LiveTargetChoice.allowed("com.apple.SecurityAgent"))
    XCTAssertEqual(code(hinted([row(12)], LiveTargetHint(pid: 12, bundle: "com.apple.loginwindow", windowID: nil),
      [12: "com.apple.loginwindow"])), "target_refused")
  }

  /// The real layout on 2026-12-18 18:00 (front to back): full-screen Brave's two 40 px strips with no
  /// accessibility children, its 109 px toolbar window with no accessibility window at all, then the
  /// full-screen page, Deck, and Brave's normal YouTube window. The Driver bound the first strip and saw
  /// 0 elements on every YouTube step.
  private var fullScreenBrave: (rows: [LiveTargetChoice.Row], usable: Set<UInt32>) {
    let brave: Int32 = 44, deck: Int32 = 88
    let rows = [
      LiveTargetChoice.Row(pid: brave, windowID: 19184, layer: 0, alpha: 1, frame: CGRect(x: 0, y: -1120, width: 1920, height: 40)),
      LiveTargetChoice.Row(pid: brave, windowID: 19183, layer: 0, alpha: 1, frame: CGRect(x: 0, y: -1121, width: 1920, height: 41)),
      LiveTargetChoice.Row(pid: brave, windowID: 19479, layer: 0, alpha: 1, frame: CGRect(x: 0, y: -1080, width: 1920, height: 109)),
      LiveTargetChoice.Row(pid: brave, windowID: 19182, layer: 0, alpha: 1, frame: CGRect(x: 0, y: -1080, width: 1920, height: 1080)),
      LiveTargetChoice.Row(pid: deck, windowID: 19577, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 29, width: 1352, height: 761)),
      LiveTargetChoice.Row(pid: brave, windowID: 10433, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 29, width: 1352, height: 761)),
    ]
    // Only real windows have an accessibility window with something in it (the strips have none inside).
    return (rows, [19182, 19577, 10433])
  }

  func testFullScreenBrowserStripsAreNeverTheTarget() throws {
    let (rows, usable) = fullScreenBrave
    let bundles: [Int32: String] = [44: "com.brave.Browser", 88: "dev.apexdeck.app"]
    let pick = LiveTargetChoice.choose(rows: rows, ownPID: 1, bundle: { bundles[$0] }, usable: { usable.contains($0.windowID) })
    XCTAssertEqual(pick?.windowID, 19182, "the full-screen page, not a strip")
    let hint = LiveTargetHint(pid: 44, bundle: "com.brave.Browser", windowID: nil)
    XCTAssertEqual(try LiveTargetChoice.chooseHinted(rows: rows, hint: hint, bundle: { bundles[$0] },
      usable: { usable.contains($0.windowID) }).get().windowID, 19182)
    // A remembered strip is not a window either: the app's front-most real window wins.
    let rememberedStrip = LiveTargetHint(pid: 44, bundle: "com.brave.Browser", windowID: 19184)
    XCTAssertEqual(try LiveTargetChoice.chooseHinted(rows: rows, hint: rememberedStrip, bundle: { bundles[$0] },
      usable: { usable.contains($0.windowID) }).get().windowID, 19182)
    // A remembered real window still wins over the front one.
    let remembered = LiveTargetHint(pid: 44, bundle: "com.brave.Browser", windowID: 10433)
    XCTAssertEqual(try LiveTargetChoice.chooseHinted(rows: rows, hint: remembered, bundle: { bundles[$0] },
      usable: { usable.contains($0.windowID) }).get().windowID, 10433)
    // Size alone rules the strips out even when accessibility can't be asked.
    XCTAssertEqual(LiveTargetChoice.choose(rows: Array(rows.prefix(2)) + [rows[3]], ownPID: 1, bundle: { bundles[$0] })?.windowID, 19182)
  }

  func testAnAppWithOnlyStripsHasNoTarget() {
    let strip = LiveTargetChoice.Row(pid: 10, windowID: 1, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 0, width: 900, height: 32))
    func code(_ r: Result<LiveTargetChoice.Row, Refusal>) -> String? { if case .failure(let e) = r { return e.code }; return nil }
    XCTAssertEqual(code(LiveTargetChoice.chooseHinted(rows: [strip], hint: LiveTargetHint(pid: 10, bundle: "com.example.term", windowID: nil),
      bundle: { _ in "com.example.term" })), "target_gone")
    // An empty overlay of an allowed app is passed over for the window behind it.
    let empty = row(10)
    XCTAssertEqual(LiveTargetChoice.choose(rows: [empty, row(20)], ownPID: 1, bundle: { [10: "com.example.term", 20: "com.apple.notes"][$0] },
      usable: { $0.pid != 10 })?.pid, 20)
  }

  func testARefusedAppInFrontStillFailsClosedWhateverItsShape() {
    let securityStrip = LiveTargetChoice.Row(pid: 10, windowID: 1, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 0, width: 400, height: 30))
    XCTAssertNil(LiveTargetChoice.choose(rows: [securityStrip, row(20)], ownPID: 1,
      bundle: { [10: "com.apple.SecurityAgent", 20: "com.apple.notes"][$0] }))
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
