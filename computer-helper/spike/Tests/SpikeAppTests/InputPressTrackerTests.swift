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

  func testDeliverWindowClickIsTrackedByDrainAndNeverDuplicatesMouseUp() throws {
    let tracker = InputPressTracker()
    let point = CGPoint(x: 120, y: 240)
    let down = try XCTUnwrap(CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: point, mouseButton: .left))
    let up = try XCTUnwrap(CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: point, mouseButton: .left))
    let enteredHold = DispatchSemaphore(value: 0)
    let releaseHold = DispatchSemaphore(value: 0)
    let done = DispatchSemaphore(value: 0)
    var events = [String]()
    let lock = NSLock()

    DispatchQueue.global().async {
      try? SkyLight.deliverWindowClick(5151, down: down, up: up, check: {}, post: { _, event in
        lock.lock(); events.append(event.type == .leftMouseDown ? "down" : "up"); lock.unlock()
      }, hold: {
        enteredHold.signal()
        releaseHold.wait()
      }, tracker: tracker)
      done.signal()
    }

    XCTAssertEqual(enteredHold.wait(timeout: .now() + 1.0), .success)
    XCTAssertTrue(tracker.isHeld, "deliverWindowClick must be tracked between mouse-down and mouse-up")

    var fallbackCount = 0
    let clean = tracker.drainAndRelease(timeout: 0.05) { event in
      fallbackCount += 1
      if case let .mouse(press) = event {
        XCTAssertEqual(press.pid, 5151)
        XCTAssertEqual(press.upType, .leftMouseUp)
        XCTAssertNotNil(press.prebuiltUp)
      } else {
        XCTFail("Expected mouse release event from deliverWindowClick")
      }
    }
    XCTAssertFalse(clean, "Shutdown must not report clean between mouse-down and mouse-up in deliverWindowClick")
    XCTAssertEqual(fallbackCount, 1)
    XCTAssertFalse(tracker.isHeld)

    releaseHold.signal()
    XCTAssertEqual(done.wait(timeout: .now() + 1.0), .success)
    lock.lock()
    XCTAssertEqual(events, ["down"], "Stalled deliverWindowClick must not post a duplicate mouse-up after drain released it")
    lock.unlock()
  }

  func testBackgroundClickIsTrackedByDrainAndNeverDuplicatesMouseUp() throws {
    let tracker = InputPressTracker()
    let point = CGPoint(x: 300, y: 180)
    let origin = CGPoint(x: 100, y: 50)
    let steps = SkyLight.backgroundClickPlan(screen: point, windowOrigin: origin, buttonNumber: 0, count: 1, windowLocal: true)
    let enteredRealHold = DispatchSemaphore(value: 0)
    let releaseRealHold = DispatchSemaphore(value: 0)
    let done = DispatchSemaphore(value: 0)
    var events = [String]()
    let lock = NSLock()
    var lastKind: CGEventType?

    DispatchQueue.global().async {
      try? Input.deliverBackgroundClick(
        steps: steps,
        downType: .leftMouseDown,
        upType: .leftMouseUp,
        mouseButton: .left,
        pid: 6161,
        windowID: 77,
        windowOrigin: origin,
        gestureID: 99,
        makeEvent: { type, pt, btn in
          CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: pt, mouseButton: btn)
        },
        post: { ev in
          lock.lock()
          lastKind = ev.type
          switch ev.type {
          case .mouseMoved: events.append("move")
          case .leftMouseDown: events.append(ev.location.x == -1 ? "primer_down" : "down")
          case .leftMouseUp: events.append(ev.location.x == -1 ? "primer_up" : "up")
          default: events.append("other")
          }
          lock.unlock()
        },
        check: {},
        pause: { delay in
          if delay == 0.028 && lastKind == .leftMouseDown {
            enteredRealHold.signal()
            releaseRealHold.wait()
          }
        },
        tracker: tracker
      )
      done.signal()
    }

    XCTAssertEqual(enteredRealHold.wait(timeout: .now() + 1.0), .success)
    XCTAssertTrue(tracker.isHeld, "Background click must be tracked between mouse-down and mouse-up")

    var fallbackCount = 0
    let clean = tracker.drainAndRelease(timeout: 0.05) { event in
      fallbackCount += 1
      if case let .mouse(press) = event {
        XCTAssertEqual(press.pid, 6161)
        XCTAssertEqual(press.windowID, 77)
        XCTAssertEqual(press.upType, .leftMouseUp)
        XCTAssertEqual(press.point, point)
        XCTAssertEqual(press.clickState, 1)
      } else {
        XCTFail("Expected mouse release event from background click")
      }
    }
    XCTAssertFalse(clean, "Shutdown must not report clean between mouse-down and mouse-up in background click")
    XCTAssertEqual(fallbackCount, 1)
    XCTAssertFalse(tracker.isHeld)

    releaseRealHold.signal()
    XCTAssertEqual(done.wait(timeout: .now() + 1.0), .success)
    lock.lock()
    XCTAssertEqual(events, ["move", "primer_down", "primer_up", "down"], "Stalled background click must not post a duplicate mouse-up after drain released it")
    lock.unlock()
  }

  func testBackgroundDragIsTrackedByDrainUpdatesPointAndNeverDuplicatesMouseUp() throws {
    let tracker = InputPressTracker()
    let from = CGPoint(x: 100, y: 100)
    let to = CGPoint(x: 200, y: 100)
    let origin = CGPoint(x: 0, y: 0)
    let enteredDragHold = DispatchSemaphore(value: 0)
    let releaseDragHold = DispatchSemaphore(value: 0)
    let done = DispatchSemaphore(value: 0)
    var events = [String]()
    let lock = NSLock()
    var draggedCount = 0

    DispatchQueue.global().async {
      try? Input.deliverBackgroundDrag(
        from: from,
        to: to,
        steps: 4,
        pid: 7171,
        windowID: 88,
        windowOrigin: origin,
        gestureID: 123,
        makeEvent: { type, pt, btn in
          CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: pt, mouseButton: btn)
        },
        post: { ev in
          lock.lock()
          switch ev.type {
          case .mouseMoved: events.append("move")
          case .leftMouseDown: events.append(ev.location.x == -1 ? "primer_down" : "down")
          case .leftMouseUp: events.append(ev.location.x == -1 ? "primer_up" : "up")
          case .leftMouseDragged:
            draggedCount += 1
            events.append("drag_\(draggedCount)")
          default: events.append("other")
          }
          lock.unlock()
        },
        check: {},
        pause: { _ in
          lock.lock(); let count = draggedCount; lock.unlock()
          if count == 1 {
            enteredDragHold.signal()
            releaseDragHold.wait()
          }
        },
        tracker: tracker
      )
      done.signal()
    }

    XCTAssertEqual(enteredDragHold.wait(timeout: .now() + 1.0), .success)
    XCTAssertTrue(tracker.isHeld, "Background drag must be tracked between mouse-down and mouse-up")

    var fallbackCount = 0
    let clean = tracker.drainAndRelease(timeout: 0.05) { event in
      fallbackCount += 1
      if case let .mouse(press) = event {
        XCTAssertEqual(press.pid, 7171)
        XCTAssertEqual(press.windowID, 88)
        XCTAssertEqual(press.upType, .leftMouseUp)
        XCTAssertEqual(press.point, CGPoint(x: 125, y: 100), "Fallback drag release should use the latest drag point")
      } else {
        XCTFail("Expected mouse release event from background drag")
      }
    }
    XCTAssertFalse(clean, "Shutdown must not report clean between mouse-down and mouse-up in background drag")
    XCTAssertEqual(fallbackCount, 1)
    XCTAssertFalse(tracker.isHeld)

    releaseDragHold.signal()
    XCTAssertEqual(done.wait(timeout: .now() + 1.0), .success)
    lock.lock()
    XCTAssertFalse(events.contains("up"), "Stalled background drag must not post a duplicate mouse-up after drain released it")
    XCTAssertFalse(events.contains("drag_2"), "Stalled background drag must not keep dragging after drain released it")
    XCTAssertFalse(events.contains("drag_3"), "Stalled background drag must not keep dragging after drain released it")
    XCTAssertFalse(events.contains("drag_4"), "Stalled background drag must not keep dragging after drain released it")
    lock.unlock()
  }

  func testBackgroundDragStopsMovingAfterDrainEmitsMouseUp() throws {
    let tracker = InputPressTracker()
    let from = CGPoint(x: 100, y: 100)
    let to = CGPoint(x: 200, y: 100)
    let origin = CGPoint(x: 0, y: 0)
    let enteredDragHold = DispatchSemaphore(value: 0)
    let releaseDragHold = DispatchSemaphore(value: 0)
    let done = DispatchSemaphore(value: 0)
    var events = [String]()
    let lock = NSLock()
    var draggedCount = 0

    DispatchQueue.global().async {
      try? Input.deliverBackgroundDrag(
        from: from,
        to: to,
        steps: 4,
        pid: 7172,
        windowID: 89,
        windowOrigin: origin,
        gestureID: 124,
        makeEvent: { type, pt, btn in
          CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: pt, mouseButton: btn)
        },
        post: { ev in
          lock.lock()
          if ev.type == .leftMouseDragged {
            draggedCount += 1
            events.append("drag_\(draggedCount)")
          } else if ev.type == .leftMouseUp && ev.location.x != -1 {
            events.append("up")
          }
          lock.unlock()
        },
        check: {},
        pause: { _ in
          lock.lock(); let count = draggedCount; lock.unlock()
          if count == 1 {
            enteredDragHold.signal()
            releaseDragHold.wait()
          }
        },
        tracker: tracker
      )
      done.signal()
    }

    XCTAssertEqual(enteredDragHold.wait(timeout: .now() + 1.0), .success)
    var fallbackCount = 0
    XCTAssertFalse(tracker.drainAndRelease(timeout: 0.05) { _ in fallbackCount += 1 })
    XCTAssertEqual(fallbackCount, 1)

    releaseDragHold.signal()
    XCTAssertEqual(done.wait(timeout: .now() + 1.0), .success)
    lock.lock()
    XCTAssertEqual(draggedCount, 1, "Zero drag events may be posted after shutdown emitted mouse-up")
    XCTAssertEqual(events, ["drag_1"])
    lock.unlock()
  }

  func testBackgroundDragMouseUpCreationFailureNeverReportsCleanShutdown() throws {
    let tracker = InputPressTracker()
    let from = CGPoint(x: 100, y: 100)
    let to = CGPoint(x: 200, y: 100)
    let origin = CGPoint(x: 0, y: 0)
    var thrown: Error?

    do {
      try Input.deliverBackgroundDrag(
        from: from,
        to: to,
        steps: 2,
        pid: 7173,
        windowID: 90,
        windowOrigin: origin,
        gestureID: 125,
        makeEvent: { type, pt, btn in
          // Fail creation for the real drag mouse-up (not the (-1, -1) primer).
          if type == .leftMouseUp && pt.x != -1 { return nil }
          return CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: pt, mouseButton: btn)
        },
        post: { _ in },
        check: {},
        pause: { _ in },
        tracker: tracker
      )
    } catch {
      thrown = error
    }

    XCTAssertNotNil(thrown, "Failed mouse-up creation must throw")
    XCTAssertTrue(tracker.isHeld, "Tracker must stay held when mouse-up creation fails")
    var fallbackCount = 0
    let clean = tracker.drainAndRelease(timeout: 0.05) { event in
      fallbackCount += 1
      if case let .mouse(press) = event {
        XCTAssertEqual(press.pid, 7173)
        XCTAssertEqual(press.upType, .leftMouseUp)
        XCTAssertEqual(press.point, to)
      } else {
        XCTFail("Expected retained mouse release event for recovery")
      }
    }
    XCTAssertFalse(clean, "Shutdown must NOT report clean when mouse-up creation failed")
    XCTAssertEqual(fallbackCount, 1, "Failed release must be retained so recovery drain can emit mouse-up")
    XCTAssertFalse(tracker.isHeld)
  }

  func testBackgroundDragSerializesMakeEventWithDrainRelease() throws {
    let tracker = InputPressTracker()
    let from = CGPoint(x: 100, y: 100)
    let to = CGPoint(x: 200, y: 100)
    let origin = CGPoint(x: 0, y: 0)
    let enteredMakeDrag = DispatchSemaphore(value: 0)
    let allowMakeDrag = DispatchSemaphore(value: 0)
    let drainFinished = DispatchSemaphore(value: 0)
    let done = DispatchSemaphore(value: 0)
    var events = [String]()
    let lock = NSLock()
    var draggedCount = 0

    DispatchQueue.global().async {
      try? Input.deliverBackgroundDrag(
        from: from,
        to: to,
        steps: 3,
        pid: 7174,
        windowID: 91,
        windowOrigin: origin,
        gestureID: 126,
        makeEvent: { type, pt, btn in
          if type == .leftMouseDragged {
            lock.lock(); let idx = draggedCount; lock.unlock()
            if idx == 1 {
              enteredMakeDrag.signal()
              allowMakeDrag.wait()
            }
          }
          return CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: pt, mouseButton: btn)
        },
        post: { ev in
          lock.lock()
          if ev.type == .leftMouseDragged {
            draggedCount += 1
            events.append("drag_\(draggedCount)")
          } else if ev.type == .leftMouseUp && ev.location.x != -1 {
            events.append("up")
          }
          lock.unlock()
        },
        check: {},
        pause: { _ in },
        tracker: tracker
      )
      done.signal()
    }

    // Wait until drag step 2 is paused inside makeEvent itself.
    XCTAssertEqual(enteredMakeDrag.wait(timeout: .now() + 1.0), .success)

    var drainReturnedClean: Bool?
    DispatchQueue.global().async {
      drainReturnedClean = tracker.drainAndRelease(timeout: 0.05) { _ in
        lock.lock(); events.append("fallback_up"); lock.unlock()
      }
      drainFinished.signal()
    }

    // Drain must wait while makeEvent/post holds the tracker lock (no premature mouse-up).
    XCTAssertEqual(drainFinished.wait(timeout: .now() + 0.08), .timedOut,
      "drainAndRelease must wait for the in-progress drag makeEvent/post to finish")

    allowMakeDrag.signal()
    XCTAssertEqual(drainFinished.wait(timeout: .now() + 1.0), .success)
    XCTAssertEqual(done.wait(timeout: .now() + 1.0), .success)
    XCTAssertEqual(drainReturnedClean, false)
    XCTAssertFalse(tracker.isHeld)

    lock.lock()
    let upIndex = events.firstIndex(of: "fallback_up")
    XCTAssertNotNil(upIndex)
    XCTAssertEqual(events, ["drag_1", "drag_2", "fallback_up"],
      "No drag event may be posted after shutdown emitted mouse-up")
    lock.unlock()
  }
}
