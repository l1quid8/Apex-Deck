#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
@testable import SpikeApp

final class LiveWindowRaiseTests: XCTestCase {
  private func run(guardOpen: () -> Bool = { true }, minimized: Bool = false, focusedRight: Bool = true,
    log: inout [String]) -> BrowserNavigation.Outcome {
    var sent: [String] = []
    var asked = false
    let outcome = BrowserNavigation.raise(guardOpen: guardOpen, isMinimized: { minimized },
      restore: { sent.append("restore") }, raise: { sent.append("raise") },
      setMain: { sent.append("main") }, setFocused: { sent.append("focused") },
      isFront: { asked && focusedRight }, requestFocus: { sent.append("front"); asked = true })
    log = sent
    return outcome
  }

  func testClosedGuardSendsNothing() {
    var log: [String] = []
    XCTAssertEqual(run(guardOpen: { false }, minimized: true, log: &log), .refused)
    XCTAssertEqual(log, [])
  }

  func testGuardClosingBetweenWritesStopsTheRest() {
    var log: [String] = []
    var checks = 0
    XCTAssertEqual(run(guardOpen: { checks += 1; return checks <= 2 }, log: &log), .uncertain)
    XCTAssertEqual(log, ["raise"])
  }

  func testMinimizedWindowIsRestoredBeforeRaising() {
    var log: [String] = []
    XCTAssertEqual(run(minimized: true, log: &log), .accepted(frontmost: true))
    XCTAssertEqual(log, ["restore", "raise", "main", "focused", "front"])
  }

  func testAnotherFocusedWindowIsNotFrontmost() {
    var log: [String] = []
    XCTAssertEqual(run(focusedRight: false, log: &log), .accepted(frontmost: false))
    XCTAssertEqual(log, ["raise", "main", "focused", "front"])
  }

  func testMissingWindowOrProcessIsRefused() throws {
    // This test process has no window with that number, and is not that app.
    let request = try XCTUnwrap(BrowserNavigation(launch: "com.apple.finder", window: .max,
      pid: ProcessInfo.processInfo.processIdentifier))
    XCTAssertEqual(request.open(guardOpen: { true }), .refused)
    XCTAssertNil(BrowserNavigation(launch: "com.apple.finder", window: 0, pid: 1))
    XCTAssertNil(BrowserNavigation(launch: "com.apple.finder", window: 1, pid: 0))
  }
}
#endif
