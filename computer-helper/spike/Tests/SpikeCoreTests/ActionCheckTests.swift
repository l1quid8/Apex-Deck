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
  func testPartialAccessibilityReadCannotProveAnEffectInEitherDirection() {
    var full = view()
    full.selection = [1, 0]
    let missing: [(inout ActionView) -> Void] = [
      { $0.windowID = nil }, { $0.windowTitle = "" }, { $0.windowCount = 0 },
      { $0.focusedElement = nil }, { $0.focusedRole = "" }, { $0.focusedValue = nil },
      { $0.selection = nil }, { $0 = ActionView() }
    ]
    for omit in missing {
      var partial = full
      omit(&partial)
      XCTAssertNil(ActionCheck.changed(full, partial))
      XCTAssertNil(ActionCheck.changed(partial, full))
    }
    var changed = full
    changed.windowID = nil
    changed.selection = [2, 0]
    XCTAssertEqual(ActionCheck.changed(full, changed), true)
    changed = full
    changed.windowCount = 2
    XCTAssertEqual(ActionCheck.changed(full, changed), true)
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

  // The fixture toggles every 100 ms. Starting 90 ms into a phase makes the old
  // quiet pair match and both later samples disagree after a 60 ms click.
  private func blinking(_ t: Double, count: Int = 180) -> [UInt8] {
    var pixels = flat
    if Int((t + 0.09) / 0.1).isMultiple(of: 2) {
      for i in 0..<count { pixels[i] = 180 }
    }
    return pixels
  }

  private func oneShot(_ pixels: (Double, Bool) -> [UInt8]?) throws -> Bool? {
    var time = 0.0, acted = false
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(pixels(time, acted)) }, act: { acted = true; time += 0.06 },
      wait: { time += $0 }, now: { time })
    return ActionCheck.changed(r.before, r.after)
  }

  func testOneShotRejectsBlinkThatFooledQuietPair() throws {
    let mask = ChangeEvidence.ambientMask(blinking(0), blinking(0.12))
    var old = ChangeEvidence.Persistence()
    for t in [0.43, 0.63] {
      old.add(hit: ChangeEvidence.pixelsDiffer(blinking(0), blinking(t), mask: mask), at: t)
    }
    XCTAssertTrue(old.confirmed)
    for phase in stride(from: 0.0, to: 0.2, by: 0.01) {
      XCTAssertEqual(try oneShot { t, _ in blinking(t + phase) }, false, "phase \(phase)")
    }
  }

  func testOneShotDetectsRealChangeUnderBlink() throws {
    let result = try oneShot { t, acted in
      var pixels = blinking(t)
      if acted { for i in 0..<100 { pixels[i] = 240 } }
      return pixels
    }
    XCTAssertEqual(result, true)
  }

  func testOneShotBusyWindowIsUnchecked() throws {
    XCTAssertNil(try oneShot { t, _ in blinking(t, count: flat.count / 4) })
  }

  func testOneShotKeepsSmallBlinkEdgeException() throws {
    let result = try oneShot { t, acted in
      var pixels = blinking(t)
      if acted { for i in 180..<204 { pixels[i] = 180 } }
      return pixels
    }
    XCTAssertEqual(result, false)
  }

  func testOneShotPartialReferenceIsUnchecked() throws {
    for missing in [nil, [UInt8](repeating: 0, count: 10)] {
      let result = try oneShot { t, acted in
        if acted { return [UInt8](repeating: 200, count: flat.count) }
        return t > 0 ? missing : flat
      }
      XCTAssertNil(result)
    }
  }

  func testOneShotCaptureTimeCountsTowardQuietWait() throws {
    var t = 0.0, captures = [Double](), acted = false
    _ = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: {
        if !acted { captures.append(t) }
        t += 0.06
        return self.view(self.flat)
      }, act: { acted = true }, wait: { t += $0 }, now: { t })
    XCTAssertEqual(captures.map { Int(($0 * 1000).rounded()) }, [0, 60, 130, 215, 310])
  }

  func testQuietCaptureFailureDoesNotFallBackToAFullObservation() throws {
    var time = 0.0, reads = 0, shots = 0
    let result = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { reads += 1; return self.view(self.flat) },
      quietThumbnail: { shots += 1; return shots == 3 ? nil : self.flat },
      act: {}, wait: { time += $0 }, now: { time })
    XCTAssertEqual(reads, 2)
    XCTAssertEqual(shots, 3)
    XCTAssertNil(ActionCheck.changed(result.before, result.after))
  }

  func testOnlyMatchingBackgroundTitleLabelIsExcluded() throws {
    let window = CGRect(x: 80, y: 100, width: 384, height: 240)
    let label = CGRect(x: 100, y: 108, width: 160, height: 16)
    func check(background: Bool = true, text: String = "Doc", frame: CGRect = label,
      content: Bool = false) throws -> Bool? {
      var time = 0.0, acted = false, shots = 0
      let result = try ActionCheck.run(targetPID: 7, background: background, validate: {}, focus: {},
        prepare: {}, observe: {
          var pixels = self.flat
          if acted {
            for x in 5..<45 { pixels[3 * 96 + x] = 190 }
            if content { for x in 45..<80 { pixels[3 * 96 + x] = 190 } }
          }
          var v = self.view(pixels)
          v.titleLabel = ActionView.TitleLabel(text: acted ? text : "Doc", frame: acted ? frame : label, window: window)
          return v
        }, quietThumbnail: { shots += 1; return self.flat }, act: { acted = true },
        wait: { time += $0 }, now: { time })
      XCTAssertEqual(shots, 4)
      return ActionCheck.changed(result.before, result.after)
    }
    XCTAssertEqual(try check(), false)
    XCTAssertEqual(try check(content: true), true)
    XCTAssertEqual(try check(background: false), true)
    XCTAssertEqual(try check(text: "Other"), true)
    XCTAssertEqual(try check(text: ""), true)
    XCTAssertEqual(try check(frame: label.offsetBy(dx: 4, dy: 0)), true)
    XCTAssertNil(ActionView.TitleLabel(text: "Doc", frame: .zero, window: window))
  }

  func testOneShotIgnoresWarmup() throws {
    var first = true
    let result = try oneShot { _, _ in
      defer { first = false }
      return first ? [UInt8](repeating: 0, count: flat.count) : flat
    }
    XCTAssertEqual(result, false)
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
    /// Front app for each observation after the action, in order (nil: macOS named none);
    /// `front` once these run out.
    var frontsAfter = [Int32?]()
    let flat = [UInt8](repeating: 40, count: 96 * 60)
    func current() -> ActionView {
      if log.contains("act"), !frontsAfter.isEmpty { front = frontsAfter.removeFirst() }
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
    XCTAssertEqual(Array(state.log.prefix(8)), ["focus", "prepare"] + Array(repeating: "observe", count: 5) + ["act"])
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
      act: { state.log.append("act"); state.value = 2 }, wait: { clock += $0 }, now: { clock })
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
      observe: { state.log.append("observe"); return state.current() }, act: { state.log.append("act") }, wait: { clock += $0 }, now: { clock })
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
      act: { state.log.append("act"); state.value = 2 }, wait: { clock += $0 }, now: { clock })
    XCTAssertEqual(before.frontPID, 9, "the baseline's front app is the one before the field click")
    XCTAssertEqual(before.focusedValue, 1)
    XCTAssertEqual(ActionCheck.restoreTo(targetPID: 7, original: before.frontPID, liveFront: after.frontPID), 9)
    let text = ActionCheck.note(action: "typing", target: "TextEdit", targetPID: 7, before: before, after: after,
      strayFront: stray, background: true)
    XCTAssertTrue(text.contains("front_app_changed: TextEdit came to the front during this typing"), text)
  }

  // PR 0: Server.checked wraps every ActionCheck.run closure in ActionTrace.span. These run the same
  // scenario with and without a trace and require that exactly the same work happens, in the same order.

  /// What one run did: every closure call in order, each wait asked for, and what came back.
  struct SpanOutcome {
    var log = [String](); var waits = [Double]()
    var before: ActionView?; var after: ActionView?; var stray: ActionView?; var error: String?
  }
  /// `ActionCheck.run` with each closure wrapped the way Server.checked wraps it, around a fake
  /// clock that only `wait` advances. `views(i)` is the i-th observation (0 is the baseline).
  func spanRun(_ trace: ActionTrace?, views: (Int) -> ActionView, validate: () throws -> Void = {},
    prepare: () throws -> Void = {}, act: () throws -> Void = {}) -> SpanOutcome {
    var out = SpanOutcome(), clock = 0.0, observed = 0
    var observes = ActionTrace.Counter(), waits = ActionTrace.Counter()
    do {
      let (before, after, stray) = try ActionCheck.run(targetPID: 7,
        validate: { try ActionTrace.span(trace, .validate) { out.log.append("validate"); try validate() } },
        focus: { ActionTrace.span(trace, .focus) { out.log.append("focus") } },
        prepare: { try ActionTrace.span(trace, .prepare) { out.log.append("prepare"); try prepare() } },
        observe: {
          ActionTrace.span(trace, .observe, n: observes.next()) {
            out.log.append("observe \(observed)"); defer { observed += 1 }; return views(observed)
          }
        },
        act: { try ActionTrace.span(trace, .act) { out.log.append("act"); try act() } },
        wait: { seconds in
          ActionTrace.span(trace, .wait, n: waits.next(), ms: Int((seconds * 1000).rounded())) {
            out.log.append("wait \(seconds)"); out.waits.append(seconds); clock += seconds
          }
        },
        now: { out.log.append("now"); return clock },
        recover: { original in
          ActionTrace.span(trace, .restore) { out.log.append(original == nil ? "recover nil" : "recover front") }
        })
      out.before = before; out.after = after; out.stray = stray
    } catch {
      out.error = (error as? Refusal)?.code ?? "\(error)"
    }
    return out
  }
  /// A trace whose own clock counts its reads and touches nothing else.
  func countingTrace() -> (ActionTrace, () -> Int) {
    var reads = 0
    let trace = ActionTrace(tool: "click", now: { reads += 1; return Double(reads) })
    return (trace, { reads })
  }
  func assertSameRun(_ plain: SpanOutcome, _ traced: SpanOutcome, file: StaticString = #filePath, line: UInt = #line) {
    XCTAssertEqual(plain.log, traced.log, "closure calls", file: file, line: line)
    XCTAssertEqual(plain.waits, traced.waits, "wait durations", file: file, line: line)
    XCTAssertEqual(plain.before, traced.before, "before", file: file, line: line)
    XCTAssertEqual(plain.after, traced.after, "after", file: file, line: line)
    XCTAssertEqual(plain.stray, traced.stray, "strayFront", file: file, line: line)
    XCTAssertEqual(plain.error, traced.error, "error", file: file, line: line)
  }
  /// Every start has a matching end (same phase and n) before the next start, observe and wait
  /// count 0, 1, 2…, wait ms are 250 then 200s, the starts follow the closure log, and the trace
  /// clock was read once per mark and nowhere else.
  func assertWellFormed(_ trace: ActionTrace, reads: Int, log: [String], file: StaticString = #filePath, line: UInt = #line) {
    let marks = trace.marks
    XCTAssertEqual(reads, marks.count, "one trace clock read per mark", file: file, line: line)
    XCTAssertEqual(marks.map(\.t), (0..<marks.count).map { Double($0 + 1) }, "marks in clock order", file: file, line: line)
    var open: TraceMark?
    for mark in marks {
      switch mark.edge {
      case .start:
        XCTAssertNil(open, "\(mark.phase) started inside \(open.map { "\($0.phase)" } ?? "")", file: file, line: line)
        open = mark
      case .end:
        XCTAssertEqual(open?.phase, mark.phase, "end matches start", file: file, line: line)
        XCTAssertEqual(open?.n, mark.n, "end n matches start n", file: file, line: line)
        XCTAssertNil(mark.ms, "ms is only on the start", file: file, line: line)
        open = nil
      case .point:
        XCTFail("ActionCheck.run wrapping writes no point marks", file: file, line: line)
      }
    }
    XCTAssertNil(open, "every start has an end", file: file, line: line)
    let starts = marks.filter { $0.edge == .start }
    let observeN = starts.filter { $0.phase == .observe }.map(\.n)
    XCTAssertEqual(observeN, (0..<observeN.count).map { Optional($0) }, "observe n", file: file, line: line)
    let waitStarts = starts.filter { $0.phase == .wait }
    XCTAssertEqual(waitStarts.map(\.n), (0..<waitStarts.count).map { Optional($0) }, "wait n", file: file, line: line)
    // Quiet captures precede the fixed 250 ms wait and 200 ms polls.
    let loggedWaits = log.filter { $0.hasPrefix("wait ") }.compactMap { Double($0.dropFirst(5)) }.map { Int(($0 * 1000).rounded()) }
    XCTAssertEqual(waitStarts.map(\.ms), loggedWaits.map { Optional($0) }, "wait ms", file: file, line: line)
    XCTAssertTrue(loggedWaits.first == 70 || loggedWaits.first == 250 || loggedWaits.isEmpty, "first wait", file: file, line: line)
    XCTAssertTrue(starts.allSatisfy { $0.phase == .wait || $0.ms == nil }, "ms only on waits", file: file, line: line)
    // The fake action clock (`now`) is not wrapped; everything else maps one-to-one onto a span.
    let phases: [String: TracePhase] = ["validate": .validate, "focus": .focus, "prepare": .prepare, "observe": .observe,
      "act": .act, "wait": .wait, "recover": .restore]
    let expected = log.compactMap { phases[String($0.split(separator: " ")[0])] }
    XCTAssertEqual(starts.map(\.phase.rawValue), expected.map(\.rawValue), "one span per closure call, in order", file: file, line: line)
  }
  /// Runs a scenario plain and traced, requires both to match, and returns the traced one.
  func compareTraced(views: (Int) -> ActionView, validate: () throws -> Void = {}, prepare: () throws -> Void = {},
    act: () throws -> Void = {}, file: StaticString = #filePath, line: UInt = #line) -> SpanOutcome {
    let plain = spanRun(nil, views: views, validate: validate, prepare: prepare, act: act)
    let (trace, reads) = countingTrace()
    let traced = spanRun(trace, views: views, validate: validate, prepare: prepare, act: act)
    assertSameRun(plain, traced, file: file, line: line)
    assertWellFormed(trace, reads: reads(), log: traced.log, file: file, line: line)
    return traced
  }
  func spanView(_ value: Int, pixels: [UInt8]? = [UInt8](repeating: 40, count: 96 * 60)) -> ActionView {
    ActionView(frontPID: 7, frontName: "TextEdit", windowID: 3, windowTitle: "Doc", windowCount: 1, focusedElement: 11,
      focusedRole: "AXTextField", focusedValue: value, pixels: pixels)
  }

  // Warm-up then four quiet captures. Check the schedule independently of clock-read count.
  let quietWaits = [0.07, 0.155 - 0.07, 0.25 - 0.155]
  var probe: [String] {
    var calls = ["validate", "focus", "prepare", "observe 0", "observe 1"]
    for (i, delay) in quietWaits.enumerated() {
      calls += ["wait \(delay)", "observe \(i + 2)"]
    }
    return calls + ["act"]
  }
  func testTracedRunMatchesWhenChangeIsSeenFirst() {
    let run = compareTraced(views: { spanView($0 < 5 ? 1 : 2) })
    XCTAssertEqual(run.log.filter { $0 != "now" }, probe + ["wait 0.25", "observe 5"])
    XCTAssertEqual(run.waits, quietWaits + [0.25])
    XCTAssertEqual(run.after?.focusedValue, 2)
    XCTAssertNil(run.stray); XCTAssertNil(run.error)
  }
  func testTracedRunMatchesWhenChangeAppearsOnThirdPoll() {
    let run = compareTraced(views: { spanView($0 >= 8 ? 2 : 1) })
    XCTAssertEqual(run.log.filter { $0 != "now" }, probe + ["wait 0.25", "observe 5",
      "wait 0.2", "observe 6", "wait 0.2", "observe 7", "wait 0.2", "observe 8"])
    XCTAssertEqual(run.waits, quietWaits + [0.25, 0.2, 0.2, 0.2])
    XCTAssertEqual(run.after?.focusedValue, 2)
  }
  func testTracedRunMatchesWhenNothingEverChanges() {
    // The fourth poll at 1.05 s after the click exhausts the one-second budget.
    let run = compareTraced(views: { _ in spanView(1) })
    XCTAssertEqual(run.waits, quietWaits + [0.25, 0.2, 0.2, 0.2, 0.2])
    XCTAssertEqual(run.log.filter { $0 != "now" }, probe + ["wait 0.25", "observe 5",
      "wait 0.2", "observe 6", "wait 0.2", "observe 7", "wait 0.2", "observe 8", "wait 0.2", "observe 9"])
    XCTAssertEqual(run.before?.focusedValue, run.after?.focusedValue)
    XCTAssertEqual(run.after?.pixelsConfirmed, false)
    XCTAssertEqual(ActionCheck.changed(run.before!, run.after!), false)
  }
  func testTracedRunMatchesWhenChangeCannotBeChecked() {
    // No thumbnails and the same accessibility view: changed is nil, so no probe and no polling.
    let run = compareTraced(views: { _ in spanView(1, pixels: nil) })
    XCTAssertEqual(run.log, ["validate", "focus", "prepare", "observe 0", "act", "now", "wait 0.25", "observe 1"])
    XCTAssertEqual(run.waits, [0.25])
    XCTAssertNil(ActionCheck.changed(run.before!, run.after!))
  }
  func testTracedRunMatchesWhenValidateThrows() {
    let run = compareTraced(views: { _ in spanView(1) }, validate: { throw Refusal("unsupported_key") })
    XCTAssertEqual(run.log, ["validate"])
    XCTAssertEqual(run.waits, [])
    XCTAssertEqual(run.error, "unsupported_key")
    XCTAssertNil(run.before)
  }
  func testTracedRunMatchesWhenPrepareOrActThrows() {
    let prepared = compareTraced(views: { _ in spanView(1) }, prepare: { throw Refusal("prepare_failed_example") })
    XCTAssertEqual(prepared.log, ["validate", "focus", "prepare", "recover nil"])
    XCTAssertEqual(prepared.error, "prepare_failed_example")
    let acted = compareTraced(views: { _ in spanView(1) }, act: { throw Refusal("typing_failed_example") })
    XCTAssertEqual(acted.log.filter { $0 != "now" }, probe + ["recover nil"])
    XCTAssertEqual(acted.error, "typing_failed_example")
    XCTAssertEqual(prepared.waits + acted.waits, quietWaits, "only the quiet waits")
  }
  func testSpanWithoutTraceOnlyRunsBody() {
    var runs = 0, reads = 0
    let clock: () -> Double = { reads += 1; return 0 }  // would be a trace's clock; nil path has no trace
    XCTAssertEqual(ActionTrace.span(nil, .act) { runs += 1; return 5 }, 5)
    XCTAssertEqual(runs, 1)
    XCTAssertThrowsError(try ActionTrace.span(nil, .act) { runs += 1; throw Refusal("act_failed_example") }) {
      XCTAssertEqual(($0 as? Refusal)?.code, "act_failed_example")
    }
    XCTAssertEqual(runs, 2, "a throwing body runs once")
    _ = spanRun(nil, views: { _ in spanView(1) })
    XCTAssertEqual(reads, 0, "no trace clock is read without a trace")
    _ = clock
  }

  /// Primitive review of c83f2a78: only the act's own effect verifies it.
  func testOnlyTheActsOwnEffectConfirmsIt() {
    let base = view()
    var title = base; title.windowTitle = "Other"
    var focus = base; focus.focusedElement = 12
    var selection = base; selection.selection = [1, 2]
    var windows = base; windows.windowCount = 2
    for kind in [ActionCheck.EffectKind.text, .key, .click, .scroll] {
      for unrelated in [title, focus, selection, windows] {
        XCTAssertNotEqual(ActionCheck.confirmed(kind, before: base, after: unrelated, strayFront: nil), true, "\(kind)")
      }
      // Another app in front at any sample: unknown, whatever else changed.
      var stray = base; stray.frontPID = 9; stray.focusedValue = 2
      XCTAssertNil(ActionCheck.confirmed(kind, before: base, after: stray, strayFront: stray))
      // No pixels and nothing at all changed: can't tell.
      XCTAssertNil(ActionCheck.confirmed(kind, before: base, after: base, strayFront: nil))
    }
    // The focused field's own value changing in place verifies a key, not a click or a scroll.
    var typed = base; typed.focusedValue = 2
    XCTAssertEqual(ActionCheck.confirmed(.key, before: base, after: typed, strayFront: nil), true)
    XCTAssertNotEqual(ActionCheck.confirmed(.click, before: base, after: typed, strayFront: nil), true)
    // A value change in a different focused element is not the key's.
    var moved = typed; moved.focusedElement = 12
    XCTAssertNotEqual(ActionCheck.confirmed(.key, before: base, after: moved, strayFront: nil), true)
    // The clicked element's own attribute changing verifies a click.
    var labelled = base; labelled.targetState = ["AXButton", nil, "Pause", nil, nil, "1"]
    var flipped = base; flipped.targetState = ["AXButton", nil, "Play", nil, nil, "1"]
    XCTAssertEqual(ActionCheck.confirmed(.click, before: labelled, after: flipped, strayFront: nil), true)
    // Primitive review of the 0a262acf candidate: a title or value read that failed on one side only is no change.
    var lostTitle = base; lostTitle.targetState = ["AXButton", nil, nil, nil, nil, "1"]
    XCTAssertNotEqual(ActionCheck.confirmed(.click, before: labelled, after: lostTitle, strayFront: nil), true)
    var field = base; field.targetState = ["AXTextField", nil, "To", nil, "bob", "1"]
    var lostValue = base; lostValue.targetState = ["AXTextField", nil, "To", nil, nil, "1"]
    var lostEnabled = base; lostEnabled.targetState = ["AXTextField", nil, "To", nil, "bob", nil]
    XCTAssertNotEqual(ActionCheck.confirmed(.click, before: field, after: lostValue, strayFront: nil), true)
    XCTAssertNotEqual(ActionCheck.confirmed(.click, before: field, after: lostEnabled, strayFront: nil), true)
    XCTAssertNotEqual(ActionCheck.confirmed(.click, before: field, after: field, strayFront: nil), true)
    var short = base; short.targetState = ["AXTextField", nil, "To", nil, "bob"]
    XCTAssertNotEqual(ActionCheck.confirmed(.click, before: field, after: short, strayFront: nil), true)
    // Primitive review of the 9b2760b5 candidate: focus on another window of the app is not an act's effect; a new
    // window it opened (one more than before, and focused) is.
    var otherWindow = base; otherWindow.windowID = 77
    XCTAssertNotEqual(ActionCheck.confirmed(.key, before: base, after: otherWindow, strayFront: nil), true)
    XCTAssertNotEqual(ActionCheck.confirmed(.click, before: base, after: otherWindow, strayFront: nil), true)
    var opened = otherWindow; opened.windowCount = 2
    XCTAssertEqual(ActionCheck.confirmed(.key, before: base, after: opened, strayFront: nil), true)
    XCTAssertEqual(ActionCheck.confirmed(.click, before: base, after: opened, strayFront: nil), true)
    // Pixels never verify any act: a held change is unknown; still pixels with nothing else is "no visible change".
    let changed = flat.enumerated().map { $0.offset < 2000 ? UInt8(200) : $0.element }
    var shot = base; shot.pixels = flat
    var after = base; after.pixels = changed; after.pixelsConfirmed = true
    for kind in [ActionCheck.EffectKind.text, .key, .click, .scroll] {
      XCTAssertNil(ActionCheck.confirmed(kind, before: shot, after: after, strayFront: nil, typed: "a"), "\(kind)")
    }
    var unjudged = after; unjudged.pixelsConfirmed = nil
    XCTAssertNil(ActionCheck.confirmed(.scroll, before: shot, after: unjudged, strayFront: nil))
    var still = base; still.pixels = flat; still.pixelsConfirmed = false
    XCTAssertEqual(ActionCheck.confirmed(.scroll, before: shot, after: still, strayFront: nil), false)
    // Still pixels and an unrelated AX change: unknown, never verified.
    var stillTitle = still; stillTitle.windowTitle = "Other"
    XCTAssertNil(ActionCheck.confirmed(.click, before: shot, after: stillTitle, strayFront: nil))
  }

  /// Primitive review of 0a262acf: a key that types a known character is verified only by exactly that character
  /// landing in place; a scroll only by its own scroll bar moving the requested way; an unreadable click target
  /// (nil signature) never.
  func testAKeysCharacterAScrollBarAndAReadableTargetAreTheOnlyProofs() {
    var base = view(); base.focusedElement = 5; base.windowID = 3; base.focusedText = "ab"; base.selection = [2, 0]
    base.focusedValue = 1
    var minus = base; minus.focusedText = "ab-"; minus.focusedValue = 2
    var draft = base; draft.focusedText = "unrelated draft"; draft.focusedValue = 3
    XCTAssertEqual(ActionCheck.confirmed(.key, before: base, after: minus, strayFront: nil, typed: "-"), true)
    XCTAssertNotEqual(ActionCheck.confirmed(.key, before: base, after: draft, strayFront: nil, typed: "-"), true)
    var low = base; low.targetScroll = 0.2
    var high = base; high.targetScroll = 0.5
    XCTAssertEqual(ActionCheck.confirmed(.scroll, before: low, after: high, strayFront: nil), true)
    XCTAssertNotEqual(ActionCheck.confirmed(.scroll, before: high, after: low, strayFront: nil), true)
    XCTAssertNotEqual(ActionCheck.confirmed(.scroll, before: low, after: low, strayFront: nil), true)
    XCTAssertNotEqual(ActionCheck.confirmed(.scroll, before: base, after: high, strayFront: nil), true)
    var readable = base; readable.targetState = ["AXButton", nil, "Send", nil, nil, "1"]
    XCTAssertNotEqual(ActionCheck.confirmed(.click, before: readable, after: base, strayFront: nil), true)
    XCTAssertEqual(LiveKeys.typedCharacter("minus"), "-")
    XCTAssertEqual(LiveKeys.typedCharacter("a"), "a")
    XCTAssertEqual(LiveKeys.typedCharacter("7"), "7")
    for none in ["shift+a", "cmd+minus", "tab", "return", "delete", "up", "f1"] { XCTAssertNil(LiveKeys.typedCharacter(none), none) }
  }

  /// Primitive review of the 9b2760b5 candidate: a field that took "hel" of "hello", or other text, counted as typed
  /// and armed the Return. Typing is verified only when the same field holds exactly the text before it with the
  /// typed text in place of the selection.
  func testTypingIsVerifiedOnlyByTheExactExpectedText() {
    var before = view(value: 1); before.focusedText = "Hi "; before.selection = [3, 0]
    func after(_ text: String?, element: Int = 11, window: UInt32 = 3) -> ActionView {
      var v = view(value: text?.hashValue ?? 1); v.focusedText = text; v.focusedElement = element; v.windowID = window
      return v
    }
    XCTAssertEqual(ActionCheck.confirmed(.text, before: before, after: after("Hi hello"), strayFront: nil, typed: "hello"), true)
    for wrong in ["Hi hel", "Hi hellp", "Hi hello ", "hello", "Hi hello.com"] {
      XCTAssertNotEqual(ActionCheck.confirmed(.text, before: before, after: after(wrong), strayFront: nil, typed: "hello"),
        true, wrong)
    }
    // Another field, another window, an unreadable value, or no typed text named: never verified.
    XCTAssertNotEqual(ActionCheck.confirmed(.text, before: before, after: after("Hi hello", element: 8), strayFront: nil,
      typed: "hello"), true)
    XCTAssertNotEqual(ActionCheck.confirmed(.text, before: before, after: after("Hi hello", window: 77), strayFront: nil,
      typed: "hello"), true)
    XCTAssertNotEqual(ActionCheck.confirmed(.text, before: before, after: after(nil), strayFront: nil, typed: "hello"), true)
    XCTAssertNotEqual(ActionCheck.confirmed(.text, before: before, after: after("Hi hello"), strayFront: nil), true)
    // The selection is replaced, in UTF-16 units; a selection that doesn't fit the text proves nothing.
    var selected = before; selected.focusedText = "a\u{1F600}b"; selected.selection = [1, 2]
    XCTAssertEqual(ActionCheck.expectedText(selected, typing: "x").map { String(utf16CodeUnits: $0, count: $0.count) }, "axb")
    selected.selection = [2, 5]
    XCTAssertNil(ActionCheck.expectedText(selected, typing: "x"))
    var unread = before; unread.selection = nil
    XCTAssertNil(ActionCheck.expectedText(unread, typing: "x"))
    // Primitive review of the ab9f59fb candidate: "hello" typed over its own selected "hello" leaves the field as it
    // was, which a dropped input looks like too, so it proves nothing. The same text typed at an empty caret does.
    var same = before; same.focusedText = "hello"; same.selection = [0, 5]
    XCTAssertFalse(ActionCheck.typedExactly(same, after("hello"), typed: "hello"))
    XCTAssertNotEqual(ActionCheck.confirmed(.text, before: same, after: after("hello"), strayFront: nil, typed: "hello"), true)
    XCTAssertNotEqual(ActionCheck.confirmed(.key, before: same, after: after("hello"), strayFront: nil, typed: "hello"), true)
    var empty = before; empty.focusedText = ""; empty.selection = [0, 0]
    XCTAssertTrue(ActionCheck.typedExactly(empty, after("hello"), typed: "hello"))
    var unknown = before; unknown.focusedText = nil
    XCTAssertFalse(ActionCheck.typedExactly(unknown, after("hello"), typed: "hello"))
  }

  /// The check waits for the exact text: a field still taking the keys is not judged half-typed.
  func testTheCheckWaitsForTheExactText() throws {
    var t = 0.0, samples = 0
    var before = view(value: 1); before.focusedText = ""; before.selection = [0, 0]
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: {
        samples += 1
        guard samples > 1 else { return before }
        let text = samples < 4 ? "hel" : "hello"
        var v = self.view(value: text.hashValue); v.focusedText = text; v.selection = [text.utf16.count, 0]; return v
      },
      act: {}, wait: { t += $0 }, now: { t },
      settled: { ActionCheck.typedExactly($0, $1, typed: "hello") })
    XCTAssertEqual(r.after.focusedText, "hello")
    XCTAssertEqual(ActionCheck.confirmed(.text, before: r.before, after: r.after, strayFront: nil, typed: "hello"), true)
  }
}
