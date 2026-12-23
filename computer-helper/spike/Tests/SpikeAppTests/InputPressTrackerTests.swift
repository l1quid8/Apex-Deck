import CoreGraphics
import XCTest
@testable import SpikeApp

final class InputPressTrackerTests: XCTestCase {
  func testDrainWaitsForNormalReleaseWithoutFallbackUp() {
    let tracker = InputPressTracker()
    let token = tracker.beginMouseDown(upType: .leftMouseUp, button: .left, point: CGPoint(x: 10, y: 20), clickState: 1)
    XCTAssertTrue(tracker.isHeld)

    var fallbackCount = 0
    DispatchQueue.global().asyncAfter(deadline: .now() + 0.03) {
      XCTAssertTrue(tracker.claimRelease(token))
      tracker.finishRelease(token)
    }
    let clean = tracker.drainAndRelease(timeout: 0.5) { _ in
      fallbackCount += 1
    }
    XCTAssertTrue(clean)
    XCTAssertEqual(fallbackCount, 0)
    XCTAssertFalse(tracker.isHeld)
  }

  func testDrainEmitsFallbackUpOnceAndPreventsDuplicateAfterStalledClickResumes() {
    let tracker = InputPressTracker()
    let point = CGPoint(x: 42, y: 84)
    let token = tracker.beginMouseDown(upType: .leftMouseUp, button: .left, point: point, clickState: 2)

    var released: [InputPressTracker.HeldEvent] = []
    let clean = tracker.drainAndRelease(timeout: 0.05) { event in
      released.append(event)
    }
    XCTAssertFalse(clean)
    XCTAssertEqual(released.count, 1)
    if case let .mouse(press) = released[0] {
      XCTAssertEqual(press.upType, .leftMouseUp)
      XCTAssertEqual(press.button, .left)
      XCTAssertEqual(press.point, point)
      XCTAssertEqual(press.clickState, 2)
    } else {
      XCTFail("Expected mouse release event")
    }
    XCTAssertFalse(tracker.isHeld)

    // When the stalled click wakes up, it MUST see claimRelease == false and skip mouse-up.
    XCTAssertFalse(tracker.claimRelease(token))

    // Subsequent drain must not emit a duplicate mouse-up.
    let second = tracker.drainAndRelease(timeout: 0.05) { event in
      released.append(event)
    }
    XCTAssertTrue(second)
    XCTAssertEqual(released.count, 1)
  }

  func testDrainTracksKeyPressAndPreventsDuplicateKeyUp() {
    let tracker = InputPressTracker()
    let token = tracker.beginKeyDown(keyCode: 36, flags: [])
    XCTAssertTrue(tracker.isHeld)

    var released: [InputPressTracker.HeldEvent] = []
    let clean = tracker.drainAndRelease(timeout: 0.05) { event in
      released.append(event)
    }
    XCTAssertFalse(clean, "Shutdown must not report clean while a key is held down")
    XCTAssertEqual(released.count, 1)
    if case let .key(held) = released[0] {
      XCTAssertEqual(held.keyCode, 36)
      XCTAssertNil(held.pid)
    } else {
      XCTFail("Expected key release event")
    }
    XCTAssertFalse(tracker.isHeld)
    XCTAssertFalse(tracker.claimRelease(token))
  }
}
