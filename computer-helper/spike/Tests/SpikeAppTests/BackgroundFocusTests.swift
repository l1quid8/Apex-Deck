import AppKit
import CoreGraphics
import Foundation
import XCTest
@testable import SpikeApp

final class BackgroundFocusTests: XCTestCase {
  private final class FakeTap: FocusSuppressionTap {
    var isActive = true
    var suppressedCount = 0
    var stopCount = 0
    func stop() {
      isActive = false
      stopCount += 1
    }
  }

  private func makeExternalEvent(typeRaw: UInt, subtype: Int16, windowID: CGWindowID = 0) throws -> CGEvent {
    let eventType = try XCTUnwrap(NSEvent.EventType(rawValue: typeRaw))
    let nsEvent = try XCTUnwrap(NSEvent.otherEvent(
      with: eventType,
      location: .zero,
      modifierFlags: [],
      timestamp: 0,
      windowNumber: Int(windowID),
      context: nil,
      subtype: subtype,
      data1: 0,
      data2: 0
    ))
    return try XCTUnwrap(nsEvent.cgEvent)
  }

  func testPolicySuppressesExternalDeactivationAndFocusLossEvents() throws {
    let deactivated = try makeExternalEvent(typeRaw: 13, subtype: NSEvent.EventSubtype.applicationDeactivated.rawValue)
    XCTAssertTrue(BackgroundFocusPolicy.shouldSuppress(type: deactivated.type, event: deactivated))

    for subtype in [
      SkyLight.CPSSubtype.newFront,
      SkyLight.CPSSubtype.lostKeyFocus,
      SkyLight.CPSSubtype.keyFocusTaken,
      SkyLight.CPSSubtype.keyFocusChanged,
      SkyLight.CPSSubtype.lostTypingFocus,
      SkyLight.CPSSubtype.typingFocusChanged,
    ] {
      let ev = try makeExternalEvent(typeRaw: SkyLight.cpsNotificationEventTypeRawValue, subtype: subtype)
      XCTAssertTrue(BackgroundFocusPolicy.shouldSuppress(type: ev.type, event: ev), "subtype \(subtype)")
    }
  }

  func testPolicyAllowsNonDeactivationAndHelperSyntheticEvents() throws {
    let activated = try makeExternalEvent(typeRaw: 13, subtype: NSEvent.EventSubtype.applicationActivated.rawValue, windowID: 42)
    XCTAssertFalse(BackgroundFocusPolicy.shouldSuppress(type: activated.type, event: activated))

    let moved = try makeExternalEvent(typeRaw: 13, subtype: NSEvent.EventSubtype.windowMoved.rawValue)
    XCTAssertFalse(BackgroundFocusPolicy.shouldSuppress(type: moved.type, event: moved))

    let focusReturned = try makeExternalEvent(typeRaw: SkyLight.cpsNotificationEventTypeRawValue, subtype: SkyLight.CPSSubtype.keyFocusReturned)
    XCTAssertFalse(BackgroundFocusPolicy.shouldSuppress(type: focusReturned.type, event: focusReturned))

    // Helper's own synthetic events carry syntheticFocusEventTag and must pass through untouched.
    for ev in [
      try XCTUnwrap(SkyLight.appActivatedEvent(windowID: 42)),
      try XCTUnwrap(SkyLight.appDeactivatedEvent()),
      try XCTUnwrap(SkyLight.keyFocusEvent(returned: true)),
      try XCTUnwrap(SkyLight.keyFocusEvent(returned: false)),
    ] {
      XCTAssertFalse(BackgroundFocusPolicy.shouldSuppress(type: ev.type, event: ev))
    }

    let mouse = try XCTUnwrap(CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: .zero, mouseButton: .left))
    XCTAssertFalse(BackgroundFocusPolicy.shouldSuppress(type: mouse.type, event: mouse))
  }

  func testManagerActivatesTapBeforeFocusReusesPerPIDAndSwitchesCleanly() {
    var events = [String]()
    var taps = [pid_t: [FakeTap]]()
    var front: pid_t? = 999

    let manager = BackgroundFocusManager(
      makeTap: { pid in
        events.append("tap:\(pid)")
        let t = FakeTap()
        taps[pid, default: []].append(t)
        return t
      },
      activateWindow: { pid, wid in
        events.append("focus:\(pid):\(wid)")
        return 0
      },
      sendActivation: { pid, wid in
        events.append("activate:\(pid):\(wid)")
      },
      sendDeactivation: { pid, wid in
        events.append("deactivate:\(pid):\(wid)")
      },
      frontmostPID: { front },
      isRunning: { _ in true },
      idleTimeout: 0
    )

    XCTAssertEqual(manager.activate(pid: 100, windowID: 10), 0)
    XCTAssertEqual(events, ["tap:100", "focus:100:10", "activate:100:10"])
    XCTAssertEqual(manager.activePID, 100)
    XCTAssertTrue(manager.isTapActive)

    // Same PID reuses existing healthy tap without creating a second one.
    XCTAssertEqual(manager.activate(pid: 100, windowID: 11), 0)
    XCTAssertEqual(taps[100]?.count, 1)
    XCTAssertEqual(events, ["tap:100", "focus:100:10", "activate:100:10", "focus:100:11", "activate:100:11"])

    // Switching to another PID tears down PID 100 and deactivates it before activating PID 200.
    XCTAssertEqual(manager.activate(pid: 200, windowID: 20), 0)
    XCTAssertEqual(taps[100]?.first?.stopCount, 1)
    XCTAssertEqual(manager.activePID, 200)
    XCTAssertEqual(events.suffix(4), ["deactivate:100:11", "tap:200", "focus:200:20", "activate:200:20"])

    // If PID 200 becomes the real frontmost app, releaseAll stops the tap but never deactivates it.
    front = 200
    manager.releaseAll(sendDeactivate: true)
    XCTAssertEqual(taps[200]?.first?.stopCount, 1)
    XCTAssertNil(manager.activePID)
    XCTAssertEqual(events.last, "activate:200:20")
  }

  func testFailedFocusNeverLeaksPerPIDTap() {
    var createdTap: FakeTap?
    var activated = false
    let manager = BackgroundFocusManager(
      makeTap: { _ in
        let t = FakeTap()
        createdTap = t
        return t
      },
      activateWindow: { _, _ in SkyLight.invalidConnectionStatus },
      sendActivation: { _, _ in activated = true },
      sendDeactivation: { _, _ in },
      frontmostPID: { 999 },
      isRunning: { _ in true },
      idleTimeout: 0
    )

    XCTAssertEqual(manager.activate(pid: 300, windowID: 30), SkyLight.invalidConnectionStatus)
    XCTAssertEqual(createdTap?.stopCount, 1)
    XCTAssertFalse(activated)
    XCTAssertNil(manager.activePID)
  }

  func testReleaseWithoutDeactivatePreservesRealUserFocus() {
    var deactivated = false
    var createdTap: FakeTap?
    let manager = BackgroundFocusManager(
      makeTap: { _ in let t = FakeTap(); createdTap = t; return t },
      activateWindow: { _, _ in 0 },
      sendActivation: { _, _ in },
      sendDeactivation: { _, _ in deactivated = true },
      frontmostPID: { 999 },
      isRunning: { _ in true },
      idleTimeout: 0
    )

    XCTAssertEqual(manager.activate(pid: 400, windowID: 40), 0)
    manager.release(pid: 400, sendDeactivate: false)
    XCTAssertEqual(createdTap?.stopCount, 1)
    XCTAssertFalse(deactivated)
    XCTAssertNil(manager.activePID)
  }

  func testAlreadyFrontmostTargetSkipsSyntheticActivation() {
    var sentActivation = false
    let manager = BackgroundFocusManager(
      makeTap: { _ in FakeTap() },
      activateWindow: { _, _ in 0 },
      sendActivation: { _, _ in sentActivation = true },
      sendDeactivation: { _, _ in },
      frontmostPID: { 500 },
      isRunning: { _ in true },
      idleTimeout: 0
    )

    XCTAssertEqual(manager.activate(pid: 500, windowID: 50), 0)
    XCTAssertFalse(sentActivation)
  }

  func testIdleTimerTearsDownAndDeactivatesBackgroundSession() {
    let done = expectation(description: "idle teardown")
    var createdTap: FakeTap?
    let manager = BackgroundFocusManager(
      makeTap: { _ in let t = FakeTap(); createdTap = t; return t },
      activateWindow: { _, _ in 0 },
      sendActivation: { _, _ in },
      sendDeactivation: { pid, wid in
        if pid == 600 && wid == 60 { done.fulfill() }
      },
      frontmostPID: { 999 },
      isRunning: { _ in true },
      idleTimeout: 0.05
    )

    XCTAssertEqual(manager.activate(pid: 600, windowID: 60), 0)
    wait(for: [done], timeout: 1.0)
    XCTAssertEqual(createdTap?.stopCount, 1)
    XCTAssertNil(manager.activePID)
  }

  func testStopMidActivationLeavesNoDanglingSession() {
    var createdTap: FakeTap?
    var deactivated = false
    var manager: BackgroundFocusManager!
    manager = BackgroundFocusManager(
      makeTap: { _ in let t = FakeTap(); createdTap = t; return t },
      activateWindow: { _, _ in
        // Simulate Stop arriving while activateWindow is in flight.
        manager.releaseAll(sendDeactivate: true)
        return 0
      },
      sendActivation: { _, _ in },
      sendDeactivation: { _, _ in deactivated = true },
      frontmostPID: { 999 },
      isRunning: { _ in true },
      idleTimeout: 0
    )

    XCTAssertEqual(manager.activate(pid: 700, windowID: 70), 0)
    XCTAssertEqual(createdTap?.stopCount, 1)
    XCTAssertNil(manager.activePID)
    XCTAssertTrue(deactivated)
  }

  func testLivePidEventTapStopIsIdempotentAndDoesNotHang() {
    let tap = LivePidEventTap(pid: ProcessInfo.processInfo.processIdentifier)
    tap.stop()
    tap.stop()
    XCTAssertFalse(tap.isActive)
  }
}
