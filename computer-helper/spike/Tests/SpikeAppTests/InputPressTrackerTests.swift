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

  func testDeliverPairIsTrackedByDrainAndNeverDuplicatesKeyUp() throws {
    let tracker = InputPressTracker()
    let down = try XCTUnwrap(CGEvent(keyboardEventSource: nil, virtualKey: 36, keyDown: true))
    let up = try XCTUnwrap(CGEvent(keyboardEventSource: nil, virtualKey: 36, keyDown: false))
    let enteredHold = DispatchSemaphore(value: 0)
    let releaseHold = DispatchSemaphore(value: 0)
    let done = DispatchSemaphore(value: 0)
    var events = [String]()
    let lock = NSLock()

    DispatchQueue.global().async {
      try? SkyLight.deliverPair(4242, down: down, up: up, check: {}, post: { _, event in
        lock.lock(); events.append(event.type == .keyDown ? "down" : "up"); lock.unlock()
      }, hold: {
        enteredHold.signal()
        releaseHold.wait()
      }, tracker: tracker)
      done.signal()
    }

    XCTAssertEqual(enteredHold.wait(timeout: .now() + 1.0), .success)
    XCTAssertTrue(tracker.isHeld, "deliverPair must be tracked between key-down and key-up")

    var fallbackCount = 0
    let clean = tracker.drainAndRelease(timeout: 0.05) { event in
      fallbackCount += 1
      if case let .key(held) = event {
        XCTAssertEqual(held.keyCode, 36)
        XCTAssertEqual(held.pid, 4242)
        XCTAssertNotNil(held.prebuiltUp)
      } else {
        XCTFail("Expected key release event from deliverPair")
      }
    }
    XCTAssertFalse(clean, "Shutdown must not report clean between key-down and key-up in deliverPair")
    XCTAssertEqual(fallbackCount, 1)
    XCTAssertFalse(tracker.isHeld)

    releaseHold.signal()
    XCTAssertEqual(done.wait(timeout: .now() + 1.0), .success)
    lock.lock()
    XCTAssertEqual(events, ["down"], "Stalled deliverPair must not post a duplicate key-up after drain released it")
    lock.unlock()
  }

  func testDrainReturnsNotCleanWhileClaimedReleaseIsUnfinished() {
    let tracker = InputPressTracker()
    let token = tracker.beginKeyDown(keyCode: 36, flags: [])
    XCTAssertTrue(tracker.claimRelease(token))
    XCTAssertTrue(tracker.isHeld, "Claimed release not yet finished must keep isHeld true")

    var fallbackCount = 0
    let clean = tracker.drainAndRelease(timeout: 0.05) { _ in
      fallbackCount += 1
    }
    XCTAssertFalse(clean, "Shutdown must not report clean while a claimed release is unfinished")
    XCTAssertEqual(fallbackCount, 0, "Must not emit duplicate fallback while caller owns release")
    XCTAssertTrue(tracker.isHeld)

    tracker.finishRelease(token)
    XCTAssertFalse(tracker.isHeld)
    XCTAssertTrue(tracker.drainAndRelease(timeout: 0.05) { _ in fallbackCount += 1 })
    XCTAssertEqual(fallbackCount, 0)
  }

  func testDrainNeverFiresFallbackUpBeforeDownInDeliverPair() throws {
    let tracker = InputPressTracker()
    let down = try XCTUnwrap(CGEvent(keyboardEventSource: nil, virtualKey: 36, keyDown: true))
    let up = try XCTUnwrap(CGEvent(keyboardEventSource: nil, virtualKey: 36, keyDown: false))
    let enteredDownPost = DispatchSemaphore(value: 0)
    let allowDownFinish = DispatchSemaphore(value: 0)
    let done = DispatchSemaphore(value: 0)
    var events = [String]()
    let lock = NSLock()

    DispatchQueue.global().async {
      try? SkyLight.deliverPair(4242, down: down, up: up, check: {}, post: { _, event in
        if event.type == .keyDown {
          enteredDownPost.signal()
          allowDownFinish.wait()
          lock.lock(); events.append("down"); lock.unlock()
        } else {
          lock.lock(); events.append("up"); lock.unlock()
        }
      }, hold: {}, tracker: tracker)
      done.signal()
    }

    XCTAssertEqual(enteredDownPost.wait(timeout: .now() + 1.0), .success)
    XCTAssertTrue(tracker.isHeld, "Pending down must keep isHeld true")

    var fallbackCount = 0
    let clean = tracker.drainAndRelease(timeout: 0.05) { _ in
      fallbackCount += 1
      lock.lock(); events.append("fallback_up"); lock.unlock()
    }
    XCTAssertFalse(clean, "Shutdown must not report clean while key-down is still pending")
    XCTAssertEqual(fallbackCount, 0, "Fallback key-up must NEVER fire before key-down")
    XCTAssertTrue(tracker.isHeld, "Pending down must remain held after drain timeout")

    allowDownFinish.signal()
    XCTAssertEqual(done.wait(timeout: .now() + 1.0), .success)
    XCTAssertFalse(tracker.isHeld)
    lock.lock()
    XCTAssertEqual(events, ["down", "up"], "Events must be strictly ordered down then up with zero duplicates")
    lock.unlock()
  }

  func testPendingKeyDownStaysHeldUntilMarkedPosted() {
    let tracker = InputPressTracker()
    let token = tracker.beginKeyDown(keyCode: 36, flags: [], downPosted: false)
    XCTAssertTrue(tracker.isHeld)

    var fallbackCount = 0
    XCTAssertFalse(tracker.drainAndRelease(timeout: 0.05) { _ in fallbackCount += 1 })
    XCTAssertEqual(fallbackCount, 0, "Must not emit fallback up before down is marked posted")
    XCTAssertTrue(tracker.isHeld)

    tracker.markDownPosted(token)
    XCTAssertFalse(tracker.drainAndRelease(timeout: 0.05) { _ in fallbackCount += 1 })
    XCTAssertEqual(fallbackCount, 1, "Fallback up should fire once after down is marked posted")
    XCTAssertFalse(tracker.isHeld)
  }
}
