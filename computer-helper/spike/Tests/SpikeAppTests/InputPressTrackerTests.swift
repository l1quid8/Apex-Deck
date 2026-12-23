import CoreGraphics
import XCTest
@testable import SpikeApp

final class InputPressTrackerTests: XCTestCase {
  func testDrainWaitsForNormalReleaseWithoutFallbackUp() {
    let tracker = InputPressTracker()
    tracker.markDown(upType: .leftMouseUp, button: .left, point: CGPoint(x: 10, y: 20), clickState: 1)
    XCTAssertTrue(tracker.isHeld)

    var fallbackCount = 0
    DispatchQueue.global().asyncAfter(deadline: .now() + 0.03) {
      tracker.markUp()
    }
    let clean = tracker.drainAndRelease(timeout: 0.5) { _ in
      fallbackCount += 1
    }
    XCTAssertTrue(clean)
    XCTAssertEqual(fallbackCount, 0)
    XCTAssertFalse(tracker.isHeld)
  }

  func testDrainEmitsFallbackUpOnceWhenPressIsStuck() {
    let tracker = InputPressTracker()
    let point = CGPoint(x: 42, y: 84)
    tracker.markDown(upType: .leftMouseUp, button: .left, point: point, clickState: 2)

    var released: [InputPressTracker.HeldPress] = []
    let clean = tracker.drainAndRelease(timeout: 0.05) { press in
      released.append(press)
    }
    XCTAssertFalse(clean)
    XCTAssertEqual(released.count, 1)
    XCTAssertEqual(released.first?.upType, .leftMouseUp)
    XCTAssertEqual(released.first?.button, .left)
    XCTAssertEqual(released.first?.point, point)
    XCTAssertEqual(released.first?.clickState, 2)
    XCTAssertFalse(tracker.isHeld)

    // Subsequent drain must not emit a duplicate mouse-up.
    let second = tracker.drainAndRelease(timeout: 0.05) { press in
      released.append(press)
    }
    XCTAssertTrue(second)
    XCTAssertEqual(released.count, 1)
  }
}
