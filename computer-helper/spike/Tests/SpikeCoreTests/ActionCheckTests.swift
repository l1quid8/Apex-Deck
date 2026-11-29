import XCTest
@testable import SpikeCore

final class ActionCheckTests: XCTestCase {
  let flat = [UInt8](repeating: 40, count: 96 * 60)
  func view(_ pixels: [UInt8]? = nil, title: String = "Doc", role: String = "AXTextArea", value: Int? = 1, front: Int32 = 7) -> ActionView {
    ActionView(frontPID: front, frontName: front == 7 ? "TextEdit" : "Open and Save Panel Service", windowID: 3,
      windowTitle: title, windowCount: 1, focusedElement: 11, focusedRole: role, focusedValue: value, pixels: pixels)
  }
  func note(_ action: String, _ before: ActionView, _ after: ActionView) -> String {
    ActionCheck.note(action: action, target: "TextEdit", targetPID: 7, before: before, after: after)
  }

  func testVisibleEffectAddsNothing() {
    var moved = flat; for i in 0..<200 { moved[i] = 200 }
    XCTAssertEqual(note("scroll", view(flat), view(moved)), "")
    XCTAssertEqual(note("typing", view(flat, value: 1), view(flat, value: 2)), "")
    XCTAssertEqual(note("key press", view(flat, title: "Pull requests"), view(flat, title: "New Tab")), "")
  }
  func testIdenticalWindowSaysNoVisibleChange() {
    let text = note("click", view(flat), view(flat))
    XCTAssertTrue(text.hasPrefix("\nno_visible_change: TextEdit's window"), text)
    XCTAssertFalse(text.contains("No text field"))
  }
  func testCaretBlinkIsNotAChange() {
    var blink = flat; for i in 0..<10 { blink[i * 96] = 255 }  // 10 of 5,760 pixels
    XCTAssertFalse(ActionCheck.pixelsDiffer(flat, blink))
    XCTAssertTrue(note("click", view(flat), view(blink)).contains("no_visible_change"))
  }
  func testTypingWithoutTextFieldSaysSo() {
    let text = note("typing", view(flat, role: "AXWebArea"), view(flat, role: "AXWebArea"))
    XCTAssertTrue(text.contains("no_visible_change") && text.contains("No text field had focus"), text)
  }
  func testAnotherAppInFrontIsReported() {
    var moved = flat; for i in 0..<200 { moved[i] = 200 }
    let text = note("click", view(flat), view(moved, front: 9))
    XCTAssertTrue(text.contains("front_app_changed: Open and Save Panel Service is now in front, not TextEdit"), text)
    XCTAssertFalse(text.contains("no_visible_change"))
  }
  func testNoThumbnailAndNoTextChangeIsUnchecked() {
    XCTAssertNil(ActionCheck.changed(view(), view()))
    XCTAssertTrue(note("click", view(), view()).contains("change_not_checked"))
    XCTAssertEqual(ActionCheck.changed(view(), view(title: "Other")), true)
  }
  func testMismatchedThumbnailsCountAsChange() {
    XCTAssertTrue(ActionCheck.pixelsDiffer(flat, [UInt8](repeating: 40, count: 96 * 61)))
  }

  /// Runs the shared step order with fakes and records what happened, in order.
  func run(validate: @escaping () throws -> Void = {}, prepare: @escaping () -> Void = {},
    act: @escaping () -> Void = {}, state: Box) throws -> (ActionView, ActionView, ActionView?) {
    var clock = 0.0
    return try ActionCheck.run(targetPID: 7, validate: validate, focus: { state.log.append("focus"); state.front = 7 },
      prepare: { state.log.append("prepare"); prepare() },
      observe: { state.log.append("observe"); return state.current() },
      act: { state.log.append("act"); act() }, wait: { clock += $0 }, now: { clock })
  }
  final class Box {
    var log = [String](); var front: Int32? = 9; var focused = 11; var value = 1
    /// Front app for each observation after the baseline, in order (nil: macOS named none);
    /// `front` once these run out.
    var frontsAfter = [Int32?]()
    let flat = [UInt8](repeating: 40, count: 96 * 60)
    func current() -> ActionView {
      let observed = log.filter { $0 == "observe" }.count
      if observed >= 2, observed - 2 < frontsAfter.count { front = frontsAfter[observed - 2] }
      return ActionView(frontPID: front, frontName: front == nil ? "" : front == 7 ? "TextEdit" : "Spotlight", windowID: 3, windowTitle: "Doc", windowCount: 1, focusedElement: focused,
        focusedRole: "AXTextField", focusedValue: value, pixels: flat)
    }
  }
  func testRejectedCommandNeverFocuses() {
    let state = Box()
    XCTAssertThrowsError(try run(validate: { try InputRequest.key("NotAKey") }, state: state)) {
      XCTAssertEqual(($0 as? Refusal)?.code, "unsupported_key")
    }
    XCTAssertThrowsError(try run(validate: { try InputRequest.scroll(direction: "down", amount: 99) }, state: state))
    XCTAssertThrowsError(try run(validate: { try InputRequest.point(CGPoint(x: 500, y: 5), in: CGRect(x: 0, y: 0, width: 100, height: 100)) }, state: state))
    XCTAssertEqual(state.log, [], "a refused command must not bring the app forward")
    XCTAssertEqual(state.front, 9, "the person's app stays in front")
  }
  func testFieldClickIsInsideTheBaseline() throws {
    // A read-only field: clicking moves focus to it, typing changes nothing.
    let state = Box()
    let (before, after, _) = try run(prepare: { state.focused = 42 }, state: state)
    XCTAssertEqual(Array(state.log.prefix(4)), ["focus", "prepare", "observe", "act"])
    let text = ActionCheck.note(action: "typing", target: "TextEdit", targetPID: 7, before: before, after: after)
    XCTAssertTrue(text.contains("no_visible_change"), "focus moved by the click must not hide ignored typing: \(text)")
  }
  func testWorkingTypingAfterFieldClickAddsNothing() throws {
    let state = Box()
    let (before, after, _) = try run(prepare: { state.focused = 42 }, act: { state.value = 2 }, state: state)
    XCTAssertEqual(ActionCheck.note(action: "typing", target: "TextEdit", targetPID: 7, before: before, after: after), "")
  }
  func testThumbnailUsesTheObservedWindowNotTheFirst() {
    // Two windows of the same app, front to back; the action observed the second.
    let windows: [(UInt32, Int32)] = [(10, 7), (20, 7), (20, 8)]
    let chosen = ActionCheck.thumbnailWindow(windows, windowID: 20, pid: 7, id: { $0.0 }, owner: { $0.1 })
    XCTAssertEqual(chosen?.0, 20); XCTAssertEqual(chosen?.1, 7)
    XCTAssertNil(ActionCheck.thumbnailWindow(windows, windowID: 30, pid: 7, id: { $0.0 }, owner: { $0.1 }))
  }
  func testOffscreenTypingFieldIsRefusedBeforeFocus() {
    let state = Box(), window = CGRect(x: 0, y: 0, width: 100, height: 100)
    XCTAssertThrowsError(try run(validate: { try InputRequest.typing("hi", field: CGPoint(x: 50, y: 400), in: window) }, state: state)) {
      XCTAssertEqual(($0 as? Refusal)?.code, "point_outside_window")
    }
    XCTAssertEqual(state.log, [], "an offscreen field must not bring the app forward")
    XCTAssertEqual(state.front, 9)
    XCTAssertNoThrow(try InputRequest.typing("hi", field: CGPoint(x: 50, y: 50), in: window))
    XCTAssertNoThrow(try InputRequest.typing("hi", field: nil, in: window))
  }
  func testThumbnailFollowsTargetWindowNotFocusedDialog() {
    // A dialog (window 5) holds focus while the action targets the document behind it (window 3).
    var requested = [UInt32]()
    let focused = ActionView(windowID: 5, windowTitle: "Dialog")
    let seen = ActionCheck.observe(focused, targetWindowID: 3) { requested.append($0); return [1, 2, 3] }
    XCTAssertEqual(requested, [3], "pixels must come from the target window")
    XCTAssertEqual(seen.windowID, 5, "the focused window stays a separate signal")
    XCTAssertEqual(seen.pixels, [1, 2, 3])
  }
  func testAppThatBrieflyTookTheFrontIsStillReported() throws {
    // TextEdit is in front, another app takes the front on the first check after the click,
    // and TextEdit is back by the retry. The window never changes, so the loop retries.
    let state = Box(); state.frontsAfter = [9, 7]
    let (before, after, stray) = try run(state: state)
    XCTAssertEqual(after.frontPID, 7, "the last sample alone would hide the switch")
    XCTAssertEqual(stray?.frontPID, 9)
    let text = ActionCheck.note(action: "click", target: "TextEdit", targetPID: 7, before: before, after: after, strayFront: stray)
    XCTAssertTrue(text.contains("front_app_changed: Spotlight briefly came to the front during this click; TextEdit is in front again"), text)
    XCTAssertTrue(text.contains("no_visible_change"), text)
  }
  func testAppStillInFrontIsNotCalledBrief() throws {
    let state = Box(); state.frontsAfter = [9]
    let (before, after, stray) = try run(state: state)
    let text = ActionCheck.note(action: "click", target: "TextEdit", targetPID: 7, before: before, after: after, strayFront: stray)
    XCTAssertTrue(text.contains("Spotlight is now in front, not TextEdit"), text)
    XCTAssertFalse(text.contains("briefly"), text)
  }
  func testUnknownFrontSampleDoesNotHideALaterSwitch() throws {
    // TextEdit → unknown → Spotlight → TextEdit: the unknown sample must not take the slot.
    let state = Box(); state.frontsAfter = [nil, 9, 7]
    let (before, after, stray) = try run(state: state)
    XCTAssertEqual(stray?.frontPID, 9)
    let text = ActionCheck.note(action: "click", target: "TextEdit", targetPID: 7, before: before, after: after, strayFront: stray)
    XCTAssertTrue(text.contains("front_app_changed: Spotlight briefly came to the front during this click; TextEdit is in front again"), text)
  }
  func testUnknownFinalFrontIsNotCalledBack() throws {
    // TextEdit → Spotlight → unknown: nothing established that TextEdit came back.
    let state = Box(); state.frontsAfter = [9, nil]
    let (before, after, stray) = try run(state: state)
    XCTAssertNil(after.frontPID)
    let text = ActionCheck.note(action: "click", target: "TextEdit", targetPID: 7, before: before, after: after, strayFront: stray)
    XCTAssertTrue(text.contains("front_app_changed: Spotlight came to the front during this click, and the app in front now couldn't be determined"), text)
    XCTAssertFalse(text.contains("in front again"), text)
  }

  // Background delivery: the person's app (9, "Spotlight" here) is in front and must stay there.
  func runBackground(state: Box) throws -> (ActionView, ActionView, ActionView?) {
    var clock = 0.0
    return try ActionCheck.run(targetPID: 7, background: true, validate: {}, focus: { state.log.append("focus") },
      prepare: {}, observe: { state.log.append("observe"); return state.current() },
      act: { state.value = 2 }, wait: { clock += $0 }, now: { clock })
  }
  func testBackgroundLeavesPersonsAppInFrontWithNoNote() throws {
    let state = Box()  // front stays 9 throughout
    let (before, after, stray) = try runBackground(state: state)
    XCTAssertNil(stray)
    XCTAssertEqual(ActionCheck.note(action: "key press", target: "TextEdit", targetPID: 7, before: before, after: after,
      strayFront: stray, background: true), "")
  }
  func testBackgroundTargetPullingItselfForwardIsReported() throws {
    // Chromium's Cmd-T: the key went in the background, then the app activated itself.
    let state = Box(); state.frontsAfter = [7]
    let (before, after, stray) = try runBackground(state: state)
    let text = ActionCheck.note(action: "key press", target: "TextEdit", targetPID: 7, before: before, after: after,
      strayFront: stray, background: true)
    XCTAssertTrue(text.contains("front_app_changed: TextEdit came to the front during this key press, although the input was sent in the background. TextEdit brought itself forward."), text)
  }
  func testBackgroundBriefSwitchNamesThePersonsAppAsBack() throws {
    let state = Box(); state.frontsAfter = [7, 9]
    state.value = 1
    var clock = 0.0
    let (before, after, stray) = try ActionCheck.run(targetPID: 7, background: true, validate: {}, focus: {}, prepare: {},
      observe: { state.log.append("observe"); return state.current() }, act: {}, wait: { clock += $0 }, now: { clock })
    let text = ActionCheck.note(action: "click", target: "TextEdit", targetPID: 7, before: before, after: after,
      strayFront: stray, background: true)
    XCTAssertTrue(text.contains("front_app_changed: TextEdit briefly came to the front during this click; Spotlight is in front again."), text)
    XCTAssertFalse(text.contains("The input may have gone"), text)
  }
  func testForegroundTargetInFrontIsStillFine() {
    // The same front app that is a problem in background is the expected one in foreground.
    var moved = flat; for i in 0..<200 { moved[i] = 200 }
    XCTAssertEqual(ActionCheck.note(action: "click", target: "TextEdit", targetPID: 7, before: view(flat), after: view(moved)), "")
  }

  // asstra PR #110 finding 1: the person switching apps mid-action is theirs to keep.
  func testPersonsOwnSwitchIsNeverUndone() {
    XCTAssertNil(ActionCheck.restoreTo(targetPID: 7, original: 9, liveFront: 12))
    XCTAssertNil(ActionCheck.restoreTo(targetPID: 7, original: 9, liveFront: nil))
    XCTAssertNil(ActionCheck.restoreTo(targetPID: 7, original: 9, liveFront: 9))
    XCTAssertNil(ActionCheck.restoreTo(targetPID: 7, original: 7, liveFront: 7))
    XCTAssertNil(ActionCheck.restoreTo(targetPID: 7, original: nil, liveFront: 7))
    XCTAssertEqual(ActionCheck.restoreTo(targetPID: 7, original: 9, liveFront: 7), 9)
  }
  // asstra PR #110 re-review finding 1: the person switched to Mail while the last sample's
  // screenshot was being captured. That sample still says Brave; the live read says Mail.
  func testSwitchDuringScreenshotCaptureIsNotUndone() throws {
    let state = Box()  // Deck (9) in front
    var clock = 0.0
    var live: Int32 = 9
    let (before, after, _) = try ActionCheck.run(targetPID: 7, background: true, validate: {}, focus: {},
      front: { (state.front, "Deck") }, prepare: {},
      observe: {
        let view = state.current()
        if state.value == 2 { live = 12 }  // Brave was in front when sampled; Mail by the time capture returned
        return view
      },
      act: { state.value = 2; state.front = 7; live = 7 }, wait: { clock += $0 }, now: { clock })
    XCTAssertEqual(after.frontPID, 7, "the stale sample saw Brave")
    var activated = [Int32]()
    let line = ActionCheck.restore(targetPID: 7, original: before.frontPID, originalName: before.frontName,
      liveFront: { live }, activate: { activated.append($0); return true }, settled: { _ in (live, "Mail") })
    XCTAssertNil(line)
    XCTAssertEqual(activated, [], "Deck must not be reactivated over the person's Mail")
  }
  func testRestoreActivatesOnlyWhileTargetIsLiveInFront() {
    var activated = [Int32]()
    let line = ActionCheck.restore(targetPID: 7, original: 9, originalName: "Deck", liveFront: { 7 },
      activate: { activated.append($0); return true }, settled: { _ in (9, "Deck") })
    XCTAssertEqual(activated, [9])
    XCTAssertEqual(line, "front_app_restored: Deck was put back in front.")
    XCTAssertNil(ActionCheck.restore(targetPID: 7, original: 9, originalName: "Deck", liveFront: { 7 },
      activate: { _ in false }, settled: { _ in (7, "Brave") }), "a quit original app is not reported as restored")
  }
  // asstra PR #110 re-review finding 2: the field click raises Brave, then typing throws.
  func testFailedTypingAfterRaisingClickStillRestoresAndKeepsError() {
    let state = Box()  // Deck (9) in front
    var clock = 0.0
    var live: Int32 = 9
    var activated = [Int32]()
    var restoreLine: String?
    XCTAssertThrowsError(try ActionCheck.run(targetPID: 7, background: true, validate: {}, focus: {},
      front: { (live, "Deck") },
      prepare: { live = 7 },  // the field click raised Brave
      observe: { state.current() },
      act: { throw Refusal("typing_failed_example") }, wait: { clock += $0 }, now: { clock },
      recover: { original in
        restoreLine = ActionCheck.restore(targetPID: 7, original: original?.pid, originalName: original?.name ?? "",
          liveFront: { live }, activate: { activated.append($0); live = $0; return true }, settled: { _ in (live, "Deck") })
      })) { error in
      XCTAssertEqual((error as? Refusal)?.code, "typing_failed_example", "the original error comes back unchanged")
    }
    XCTAssertEqual(activated, [9])
    XCTAssertEqual(live, 9, "Deck ends up in front")
    XCTAssertEqual(restoreLine, "front_app_restored: Deck was put back in front.")
  }
  // asstra PR #110 re-review 3: the person clicks into Brave and types while the agent types there.
  // The helper stops with human_input_during_action and must leave Brave, the person's choice, in front.
  func testHumanTakeoverRefusalLeavesTargetInFront() {
    let latch = Latch(); latch.start(); latch.setTap(true); latch.setTarget(7)
    let hands = latch.handsMark()
    let state = Box()
    var clock = 0.0
    var live: Int32 = 9  // Deck in front
    var activated = [Int32]()
    var restoreLine: String?
    XCTAssertThrowsError(try ActionCheck.run(targetPID: 7, background: true, validate: {}, focus: {},
      front: { (live, "Deck") }, prepare: {}, observe: { state.current() },
      act: {
        latch.beginAction("a"); defer { latch.endAction("a") }
        live = 7  // the person clicked into Brave...
        latch.human(motion: false, frontmost: 7, under: [7], pointer: true)
        latch.human(motion: false, frontmost: 7)  // ...and typed
        try latch.check("a")
      }, wait: { clock += $0 }, now: { clock },
      recover: { original in
        restoreLine = ActionCheck.restore(targetPID: 7, original: original?.pid, originalName: original?.name ?? "",
          liveFront: { live }, tookOver: { latch.handsMoved(since: hands) }, targetName: "Brave Browser",
          activate: { activated.append($0); live = $0; return true }, settled: { _ in (live, "") })
      })) { error in
      XCTAssertEqual((error as? Refusal)?.code, "human_input_during_action")
    }
    XCTAssertEqual(activated, [], "Deck is never pulled over the person's Brave")
    XCTAssertEqual(live, 7, "Brave stays in front")
    XCTAssertEqual(restoreLine, "front_app_kept: the person used Brave Browser during this action, so it was left in front.")
  }
  // Brave raising itself on Cmd-T is an activation, not the person's hands, so Deck still comes back.
  func testTargetSelfActivationIsNotATakeover() {
    let latch = Latch(); latch.start(); latch.setTap(true); latch.setTarget(7)
    let hands = latch.handsMark()
    latch.activated(7)
    latch.human(motion: true, frontmost: 9)  // pointer drifting over Deck
    latch.human(motion: false, frontmost: 9)  // typing in Deck can't reach Brave
    XCTAssertFalse(latch.handsMoved(since: hands))
    var activated = [Int32]()
    let line = ActionCheck.restore(targetPID: 7, original: 9, originalName: "Deck", liveFront: { 7 },
      tookOver: { latch.handsMoved(since: hands) }, activate: { activated.append($0); return true }, settled: { _ in (9, "Deck") })
    XCTAssertEqual(activated, [9])
    XCTAssertEqual(line, "front_app_restored: Deck was put back in front.")
  }
  // asstra PR #110 re-review 4: Brave raises itself while the person scrolls over Deck. The scroll
  // went to Deck's window, so it is not the person choosing Brave, and Deck comes back.
  func testScrollOverOriginalAppWhileTargetIsFrontIsNotATakeover() {
    let latch = Latch(); latch.start(); latch.setTap(true); latch.setTarget(7)
    let hands = latch.handsMark()
    latch.activated(7)
    latch.human(motion: false, frontmost: 7, under: [9], pointer: true)
    XCTAssertFalse(latch.handsMoved(since: hands), "a scroll over Deck never reached Brave")
    var activated = [Int32]()
    var live: Int32 = 7
    let line = ActionCheck.restore(targetPID: 7, original: 9, originalName: "Deck", liveFront: { live },
      tookOver: { latch.handsMoved(since: hands) }, activate: { activated.append($0); live = $0; return true },
      settled: { _ in (live, "Deck") })
    XCTAssertEqual(activated, [9])
    XCTAssertEqual(live, 9, "Deck regains focus")
    XCTAssertEqual(line, "front_app_restored: Deck was put back in front.")
  }
  // The other half: a click that lands in Brave's window is the person taking Brave, so it stays.
  func testClickIntoTargetWhileTargetIsFrontIsATakeover() {
    let latch = Latch(); latch.start(); latch.setTap(true); latch.setTarget(7)
    let hands = latch.handsMark()
    latch.human(motion: false, frontmost: 7, under: [7], pointer: true)
    XCTAssertTrue(latch.handsMoved(since: hands))
    var activated = [Int32]()
    let line = ActionCheck.restore(targetPID: 7, original: 9, originalName: "Deck", liveFront: { 7 },
      tookOver: { latch.handsMoved(since: hands) }, targetName: "Brave Browser",
      activate: { activated.append($0); return true }, settled: { _ in (7, "") })
    XCTAssertEqual(activated, [], "Brave stays in front")
    XCTAssertEqual(line, "front_app_kept: the person used Brave Browser during this action, so it was left in front.")
  }
  func testFailedValidationNeverRecovers() {
    var recovered = false
    var clock = 0.0
    XCTAssertThrowsError(try ActionCheck.run(targetPID: 7, background: true, validate: { throw Refusal("unsupported_key") },
      focus: {}, front: { (9, "Deck") }, prepare: {}, observe: { ActionView() }, act: {},
      wait: { clock += $0 }, now: { clock }, recover: { _ in recovered = true }))
    XCTAssertFalse(recovered)
  }
  func testRestoreIsReportedOnlyWhenMacOSConfirmsIt() {
    XCTAssertEqual(ActionCheck.restoreNote(original: 9, originalName: "Deck", nowFront: 9, nowName: "Deck"),
      "front_app_restored: Deck was put back in front.")
    XCTAssertEqual(ActionCheck.restoreNote(original: 9, originalName: "Deck", nowFront: 7, nowName: "Brave Browser"),
      "front_app_not_restored: tried to put Deck back in front, but Brave Browser is in front.")
    XCTAssertEqual(ActionCheck.restoreNote(original: 9, originalName: "Deck", nowFront: nil, nowName: ""),
      "front_app_not_restored: tried to put Deck back in front, but the app in front couldn't be determined.")
  }
  // asstra PR #110 finding 2: a field click that raises the target must not become the baseline.
  func testFieldClickThatRaisesTargetIsStillReported() throws {
    let state = Box()  // person's app 9 in front
    var clock = 0.0
    let (before, after, stray) = try ActionCheck.run(targetPID: 7, background: true, validate: {}, focus: {},
      front: { (state.front, "Spotlight") },
      prepare: { state.front = 7 },  // the field click raised TextEdit, and it stays in front
      observe: { state.log.append("observe"); return state.current() },
      act: { state.value = 2 }, wait: { clock += $0 }, now: { clock })
    XCTAssertEqual(before.frontPID, 9, "the baseline's front app is the one before the field click")
    XCTAssertEqual(before.focusedValue, 1)
    XCTAssertEqual(ActionCheck.restoreTo(targetPID: 7, original: before.frontPID, liveFront: after.frontPID), 9)
    let text = ActionCheck.note(action: "typing", target: "TextEdit", targetPID: 7, before: before, after: after,
      strayFront: stray, background: true)
    XCTAssertTrue(text.contains("front_app_changed: TextEdit came to the front during this typing"), text)
  }
}
