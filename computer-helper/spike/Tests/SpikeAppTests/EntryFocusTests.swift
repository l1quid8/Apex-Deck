import XCTest
import SpikeCore
@testable import SpikeApp

final class EntryFocusTests: XCTestCase {
  func testFocusedFieldNeedsNoMutation() throws {
    try ApexDriver.acquireFocus(read: { .matched }, request: { XCTFail("already focused") },
      recover: { XCTFail("unexpected click") }, wait: { XCTFail("unexpected wait") })
  }

  func testNotificationsOnlyWakeTheVerifier() throws {
    var time = 0.0, requests = 0, wakes = 0
    try ApexDriver.acquireFocus(read: { wakes == 30 ? .matched : .absent },
      request: { requests += 1 }, recover: { XCTFail("early click") },
      wait: { wakes += 1; time += 0.001 }, now: { time })
    XCTAssertEqual(wakes, 30)
    XCTAssertEqual(requests, 1)
  }

  func testAbsentFocusCanRecoverOnceButMustReverify() throws {
    for succeeds in [true, false] {
      var time = 0.0, requests = 0, clicks = 0
      do {
        try ApexDriver.acquireFocus(read: { clicks == 1 && succeeds && time > 0.25 ? .matched : .absent },
          request: { requests += 1 }, recover: {
            XCTAssertGreaterThanOrEqual(time, 0.2)
            clicks += 1
          }, wait: { time += 0.02 }, now: { time })
        XCTAssertTrue(succeeds)
      } catch let refusal as Refusal {
        XCTAssertFalse(succeeds)
        XCTAssertEqual(refusal.code, "field_focus_changed")
      }
      XCTAssertEqual(requests, 1)
      XCTAssertEqual(clicks, 1)
      XCTAssertLessThan(time, 0.45)
    }
  }

  func testCompetingOrAmbiguousFocusNeverAuthorizesRecovery() {
    for otherAt in [0, 1, 5] {
      var reads = 0, time = 0.0
      XCTAssertThrowsError(try ApexDriver.acquireFocus(read: {
        defer { reads += 1 }
        return reads == otherAt ? .other : .absent
      }, request: {}, recover: { XCTFail("competing destination") },
        wait: { time += 0.02 }, now: { time }))
    }
  }

  func testCancellationOrFailedClickCheckStopsBeforeSelection() {
    for failAt in ["waiting", "hit_test", "after_click"] {
      var time = 0.0, clicks = 0
      XCTAssertThrowsError(try ApexDriver.acquireFocus(read: {
        if (time > 0 && failAt == "waiting") || clicks > 0 { throw Refusal("cancelled_or_stopped") }
        return .absent
      }, request: {}, recover: {
        if failAt == "hit_test" { throw Refusal("field_focus_changed") }
        clicks += 1
      }, wait: { time += 0.02 }, now: { time })) { error in
        XCTAssertEqual((error as? Refusal)?.code, failAt == "hit_test" ? "field_focus_changed" : "cancelled_or_stopped")
      }
      XCTAssertEqual(clicks, failAt == "after_click" ? 1 : 0)
    }
  }
}
