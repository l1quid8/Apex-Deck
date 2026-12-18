import XCTest
@testable import SpikeCore

final class ActionWaitTests: XCTestCase {
  /// A signal source on a fake clock: signals at the listed times; waiting advances the clock.
  final class Fake: WakeSource {
    var t = 0.0
    var signalAt: [Double]
    var timeouts = [Double]()
    init(signalAt: [Double] = []) { self.signalAt = signalAt }
    func wait(timeout: Double) -> Bool {
      timeouts.append(timeout)
      let end = t + timeout
      if let s = signalAt.first, s <= end {
        t = max(t, s); signalAt.removeFirst(); return true
      }
      t = end; return false
    }
  }
  func testPollsAtTwoHundredMillisecondsUntilTheDeadline() {
    let f = Fake()
    XCTAssertEqual(ActionWait.wait(1, wake: f, now: { f.t }), .timedOut)
    XCTAssertEqual(f.timeouts.count, 5)
    XCTAssertTrue(f.timeouts.allSatisfy { $0 <= 0.2 + 1e-9 })
    XCTAssertEqual(f.t, 1, accuracy: 1e-9)
  }
  func testSignalShortensTheWait() {
    let f = Fake(signalAt: [0.3])
    XCTAssertEqual(ActionWait.wait(1, wake: f, now: { f.t }), .woke)
    XCTAssertLessThan(f.t, 0.5)
  }
  func testNeverRunsPastTheDeadline() {
    let f = Fake()
    _ = ActionWait.wait(0.25, wake: f, now: { f.t })
    XCTAssertEqual(f.t, 0.25, accuracy: 1e-9)
  }
  func testFloorKeepsASignalStormFromTightLooping() {
    let f = Fake(signalAt: [0.0])
    _ = ActionWait.wait(1, wake: f, now: { f.t })
    XCTAssertGreaterThanOrEqual(f.t, ActionWait.floor - 1e-9)
  }
  func testZeroSecondsReturnsAtOnce() {
    let f = Fake()
    XCTAssertEqual(ActionWait.wait(0, wake: f, now: { f.t }), .timedOut)
    XCTAssertTrue(f.timeouts.isEmpty)
  }
  func testWakeSignalCoalescesAndConsumes() {
    let s = WakeSignal()
    XCTAssertFalse(s.wait(timeout: 0.01))
    s.signal(); s.signal()
    XCTAssertTrue(s.wait(timeout: 0.01))
    XCTAssertFalse(s.wait(timeout: 0.01))
  }
}
