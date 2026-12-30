#if APEXDRIVER_PREVIEW && !APEX_NIGHTLY
import AppKit
import CoreMedia
import os
import ScreenCaptureKit
import XCTest
import SpikeCore
@testable import SpikeApp

final class LiveHelperBackendTests: XCTestCase {
  func testPixelActionRequiresTheOriginalRecipientNotJustTheSameRectangle() {
    let box = CGRect(x:10,y:30,width:90,height:18)
    let point = CGPoint(x:50,y:37)
    func state(_ label:String = "Draft", enabled:Bool = true) -> LiveExact {
      LiveExact(role:"AXButton",subrole:"",label:label,value:nil,enabled:enabled,title:label,description:nil)
    }
    let original = LiveEntry(handle:3,role:"AXButton",frame:box,signature:"approved",exact:state())
    func matches(_ hit:Int?, point now:CGPoint? = nil, frame:CGRect? = nil, role:String = "AXButton",
      signature:String = "approved", exact:LiveExact? = nil) -> Bool {
      LiveHelperBackend.pixelRecipient(original,point:now ?? point,hit:hit,frame:frame ?? box,
        role:role,signature:signature,exact:exact ?? state(),same:==)
    }
    XCTAssertTrue(matches(3))
    XCTAssertFalse(matches(nil))
    XCTAssertFalse(matches(4), "A new AX child must not receive the approved click")
    XCTAssertFalse(matches(3,point:CGPoint(x:box.maxX,y:box.midY)))
    XCTAssertFalse(matches(3,frame:box.offsetBy(dx:1,dy:0)))
    XCTAssertFalse(matches(3,role:"AXStaticText"))
    XCTAssertFalse(matches(3,signature:"other"))
    XCTAssertFalse(matches(3,exact:state("Send")))
    XCTAssertFalse(matches(3,exact:state(enabled:false)))
    XCTAssertFalse(LiveHelperBackend.pixelRecipient(original,point:point,hit:3,frame:box,
      role:"AXButton",signature:"approved",exact:nil,same:==))
  }

  func testANestedWheelOwnerUnderAnApprovedPixelCannotInheritTheOuterList() {
    let frame = CGRect(x:10,y:10,width:100,height:80)
    let exact = LiveExact(role:"AXList",subrole:"",label:"Items",value:nil,enabled:true,title:"Items",description:nil)
    let captured = LiveEntry(handle:1,role:"AXList",frame:frame,signature:"Items",exact:exact)
    for hit in [1,2] {
      XCTAssertEqual(LiveHelperBackend.pixelRecipient(captured,point:CGPoint(x:60,y:60),hit:hit,
        frame:frame,role:"AXList",signature:"Items",exact:exact,same:==), hit==1)
      XCTAssertEqual(LiveHelperBackend.wheelOwnerHolds(owner:1,ownerRole:"AXList",container:true,hit:hit,
        role:{_ in "AXList"},parent:{$0 == 2 ? 1 : nil},same:==),hit==1)
    }
  }

  func testARejectedCaptureCannotLendItsGenerationToANewBinding() throws {
    let slot = LiveCaptureSlot()
    let initial = try XCTUnwrap(slot.reserveGeneration())
    let old = LiveCapture(windowID:10,generation:initial)
    XCTAssertTrue(slot.install(old,onFrame:nil))
    let attempt = try XCTUnwrap(slot.reserveGeneration())
    let pending = LiveCapture(windowID:11,generation:attempt)
    XCTAssertTrue(slot.stage(pending,replacing:old))
    XCTAssertFalse(slot.promote(pending,replacing:old,continuity:0))
    slot.retire()
    let rebound = try XCTUnwrap(slot.reserveGeneration())
    XCTAssertGreaterThan(attempt,initial)
    XCTAssertGreaterThan(rebound,attempt)
    slot.shutdown()
    XCTAssertNil(slot.reserveGeneration())
  }

  func testNestedProjectionRespectsTheOuterTimeLimit() {
    XCTAssertEqual(LiveProjector.deadline(now:11,budget:0.32,outer:11.03),11.03)
    XCTAssertEqual(LiveProjector.deadline(now:11,budget:0.32,outer:10.9),10.9)
    XCTAssertEqual(LiveProjector.deadline(now:11,budget:0.32,outer:13),11.32)
    XCTAssertEqual(LiveProjector.deadline(now:11,budget:0.32,outer:nil),11.32)
  }

  func testAXRefreshCanReachALateControlListedWithAnImage() {
    let initial = LiveHelperBackend.observationOptions(detail: "ax+safe-image-v1")
    let refresh = LiveHelperBackend.observationOptions(detail: "ax")
    XCTAssertTrue(initial.image)
    XCTAssertFalse(refresh.image)
    XCTAssertEqual(initial.budget, 3)
    XCTAssertEqual(refresh.budget, initial.budget)
    XCTAssertEqual(LiveProjector.deadline(now: 10, budget: refresh.budget, outer: 12), 12)
  }

  func testLinkReadsRequireExactOwnershipOnBothSidesOfValidation() {
    typealias Hit = LiveHelperBackend.LinkHit
    let cases: [([Hit], Bool, Int)] = [
      ([.exact, .exact], true, 0),
      ([.backdrop, .exact, .exact], true, 1),
      ([.backdrop, .backdrop], false, 1),
      ([.backdrop, .blocked], false, 1),
      ([.blocked], false, 0),
      ([.exact, .backdrop], false, 0),
      ([.backdrop, .exact, .blocked], false, 1),
    ]
    for (sequence, allowed, waits) in cases {
      var hits = sequence, settled = 0, validated = 0
      let accepted: Void? = try? LiveHelperBackend.confirmLink(
        read: { hits.isEmpty ? .blocked : hits.removeFirst() },
        settle: { settled += 1 },
        validate: { validated += 1 })
      XCTAssertEqual(accepted != nil, allowed)
      XCTAssertEqual(settled, waits)
      XCTAssertEqual(validated, sequence.count - waits - 1)
      XCTAssertTrue(hits.isEmpty)
    }
    var hits: [Hit] = [.backdrop, .exact, .exact]
    XCTAssertThrowsError(try LiveHelperBackend.confirmLink(read: { hits.removeFirst() },
      settle: {}, validate: { throw Refusal("moved") }))
    XCTAssertEqual(hits, [.exact])
  }

  func testLinkLabelMayNotHideAnotherActionOrUnknownRole() {
    func classify(_ role: String?, _ actions: [String]?) -> LiveHelperBackend.LinkHit {
      LiveHelperBackend.linkHit(3, hit: 1, passiveRole: {
        $0 == 1 ? "AXStaticText" : LiveHelperBackend.passiveLinkPart(role: role, actions: actions)
      }, parent: { $0 + 1 }, same: ==)
    }
    XCTAssertEqual(classify("AXGroup", ["AXShowMenu", "AXScrollToVisible"]), .exact)
    XCTAssertEqual(classify("AXGroup", ["AXPress"]), .blocked)
    XCTAssertEqual(classify("AXGroup", nil), .blocked)
    XCTAssertEqual(classify(nil, []), .blocked)
    XCTAssertEqual(classify("AXButton", []), .blocked)
    XCTAssertEqual(classify("AXSecureTextField", []), .blocked)
    XCTAssertEqual(LiveHelperBackend.linkHit(3, hit: 1, passiveRole: { _ in "AXGroup" },
      parent: { _ in 2 }, same: ==), .backdrop)
    XCTAssertEqual(LiveHelperBackend.linkHit(3, hit: 1, passiveRole: { _ in "AXStaticText" },
      parent: { _ in 1 }, same: ==), .blocked)
  }

  func testReplacementWaitsForConfirmedSelectionBeforeSamplingTheBaseline() throws {
    var time = 0.0, selections = 0
    try LiveHelperBackend.prepareReplacement(stillOpen: {}, focus: { time < 0.02 ? .absent : .matched },
      unchanged: { true }, select: {
        XCTAssertGreaterThanOrEqual(time, 0.02)
        selections += 1
      }, selected: { time >= 0.06 }, now: { time }, sleep: { time += $0 })
    XCTAssertEqual(selections, 1)
    XCTAssertGreaterThanOrEqual(time, 0.06)
    var before = ActionView(windowID: 7, focusedElement: 2, selection: time >= 0.06 ? [0, 6] : [6, 0])
    before.focusedText = "agenda"
    var after = before
    after.focusedText = "plan"
    XCTAssertTrue(ActionCheck.typedExactly(before, after, typed: "plan"))
  }

  func testReplacementNeverWaitsThroughWrongFocusOrAChangedDraft() {
    for failure in ["other", "changed", "stop", "stopWhileWaiting", "timeout", "lost", "changedOnSelect"] {
      var time = 0.0, selected = false, stopped = false
      XCTAssertThrowsError(try LiveHelperBackend.prepareReplacement(stillOpen: {
        if stopped { throw LiveNotDelivered(code: "fence_closed") }
      }, focus: {
        if failure == "stop" { stopped = true }
        if failure == "stopWhileWaiting" { stopped = true; return .absent }
        if failure == "timeout" || (failure == "lost" && selected) { return .absent }
        return failure == "other" && time == 0 ? .other : .matched
      }, unchanged: { failure != "changed" && !(failure == "changedOnSelect" && selected) },
      select: { selected = true }, selected: { failure == "changedOnSelect" },
      now: { time }, sleep: { time += $0 }))
      XCTAssertEqual(selected, failure == "lost" || failure == "changedOnSelect", failure)
      XCTAssertLessThanOrEqual(time, failure == "timeout" ? 0.3 : 0, failure)
    }
  }

  /// A native field selects all it holds when it takes the keyboard. "Type urgent into Title" must not lose "Dentist".
  func testTypingIntoABoxThatSelectsEverythingKeepsWhatItHeld() throws {
    func run(_ selection: @escaping (Double, Bool) -> Int??, moves: Bool = true, stops: Bool = false) -> (moved: Int, code: String?, time: Double) {
      var time = 0.0, moved = 0
      do {
        try LiveHelperBackend.keepText(stillOpen: { if stops { throw LiveNotDelivered(code: "fence_closed") } },
          selected: { selection(time, moved > 0) }, toEnd: { moved += 1; return moves }, now: { time }, sleep: { time += $0 })
        return (moved, nil, time)
      } catch { return (moved, (error as? LiveNotDelivered)?.code, time) }
    }
    // Focus lands late with everything selected; the cursor moves once and is seen there before anything is typed.
    var r = run { time, moved in time < 0.06 ? .none : .some(moved && time >= 0.1 ? 0 : 7) }
    XCTAssertEqual(r.moved, 1); XCTAssertNil(r.code); XCTAssertGreaterThanOrEqual(r.time, 0.1)
    // Nothing selected, or a box that doesn't say: typed at its cursor, as before.
    for length in [0, nil] as [Int?] { r = run { _, _ in .some(length) }; XCTAssertEqual(r.moved, 0); XCTAssertNil(r.code) }
    // It won't move, or never shows that it did: nothing is typed.
    r = run({ _, _ in .some(7) }, moves: false); XCTAssertEqual(r.code, "selection_failed")
    r = run { _, _ in .some(7) }; XCTAssertEqual(r.code, "selection_unverified"); XCTAssertEqual(r.moved, 1)
    // Stop wins, and a keyboard that never arrives is left to the check before the first key.
    r = run({ _, _ in .some(7) }, stops: true); XCTAssertEqual(r.code, "fence_closed"); XCTAssertEqual(r.moved, 0)
    r = run { _, _ in .none }; XCTAssertNil(r.code); XCTAssertEqual(r.moved, 0); XCTAssertLessThanOrEqual(r.time, 0.55)
    XCTAssertTrue(LiveHelperBackend.startsOver(role: "AXTextField", subrole: "", label: "Address and search bar"))
    XCTAssertTrue(LiveHelperBackend.startsOver(role: "AXTextField", subrole: "AXSearchField", label: "Search"))
    XCTAssertFalse(LiveHelperBackend.startsOver(role: "AXTextField", subrole: "", label: "Address line 1"))
  }

  func testReplacementRefusesSelectionOrTextChangedDuringPreflight() {
    for changeSelection in [true, false] {
      var ready = false, posted = 0
      XCTAssertThrowsError(try LiveHelperBackend.replaceBatches("new", original: "old", approved: Array("old".utf16),
        inspect: {
          .init(value: ready && !changeSelection ? "upd" : "old",
            selection: NSRange(location: 0, length: ready && changeSelection ? 0 : 3))
        }, preflight: { ready = true }, post: { _ in posted += 1 })) { error in
          XCTAssertEqual((error as? LiveNotDelivered)?.code, "field_changed_before_dispatch")
        }
      XCTAssertEqual(posted, 0)
    }
  }

  func testReplacementPostsEachConfirmedBatchOnce() throws {
    let original = "agenda", replacement = String(repeating: "x", count: 17)
    var value = original, caret = NSRange(location: 0, length: original.utf16.count)
    var events = [String]()
    try LiveHelperBackend.replaceBatches(replacement, original: original, approved: Array(original.utf16),
      inspect: { .init(value: value, selection: caret) },
      preflight: { events.append("checked") }, post: { units in
        events.append("posted \(units.count)")
        value = (value as NSString).replacingCharacters(in: caret, with: String(decoding: units, as: UTF16.self))
        caret = NSRange(location: value.utf16.count, length: 0)
      })
    XCTAssertEqual(value, replacement)
    XCTAssertEqual(events, ["checked", "posted 16", "checked", "posted 1"])
  }

  func testReplacementRefusesBeforeTheFirstKeyAndNeverDowngradesAnAttempt() {
    for failure in ["original", "selection", "focus", "post", "second", "readback"] {
      var posted = 0, reads = 0
      let original = "old"
      let replacement = String(repeating: "x", count: 17)
      XCTAssertThrowsError(try LiveHelperBackend.replaceBatches(replacement,
        original: failure == "original" ? "changed" : original, approved: Array(original.utf16),
        inspect: {
          reads += 1
          if posted > 0 {
            if failure == "readback" { throw Refusal("field_not_readable") }
            return .init(value: String(replacement.prefix(16)), selection: NSRange(location: 16, length: 0))
          }
          return .init(value: original, selection: NSRange(location: 0, length: failure == "selection" && reads > 1 ? 1 : 3))
        }, preflight: {
          if failure == "focus" || (failure == "second" && posted != 0) { throw Refusal("field_focus_changed") }
        }, post: { _ in
          posted += 1
          if failure == "post" { throw Refusal("dispatch_failed") }
        })) { error in
          let expected = ["original": "field_changed", "selection": "field_changed_before_dispatch", "focus": "field_focus_changed"]
          if let code = expected[failure] {
            XCTAssertEqual(posted, 0)
            XCTAssertEqual((error as? LiveNotDelivered)?.code, code)
          } else {
            XCTAssertEqual(posted, 1)
            XCTAssertTrue((error as? Refusal)?.code.contains("delivery_uncertain") == true)
          }
        }
    }
  }

  private func samplePixels(width: Int = 96, height: Int = 64) throws -> CVPixelBuffer {
    var buffer: CVPixelBuffer?
    XCTAssertEqual(CVPixelBufferCreate(nil, width, height, kCVPixelFormatType_32BGRA, nil, &buffer), kCVReturnSuccess)
    return try XCTUnwrap(buffer)
  }

  private func thumbnailSample(patch: Int, grey: UInt8, width: Int = 96, height: Int = 64) throws -> CVPixelBuffer {
    let buffer = try samplePixels(width: width, height: height)
    XCTAssertEqual(CVPixelBufferLockBaseAddress(buffer, []), kCVReturnSuccess)
    defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
    let base = try XCTUnwrap(CVPixelBufferGetBaseAddress(buffer))
    for y in 0..<height {
      let row = base.advanced(by: y * CVPixelBufferGetBytesPerRow(buffer)).assumingMemoryBound(to: UInt8.self)
      for x in 0..<width {
        let shade: UInt8 = y * width + x < patch ? grey : 128
        row[4 * x] = shade; row[4 * x + 1] = shade; row[4 * x + 2] = shade; row[4 * x + 3] = 255
      }
    }
    return buffer
  }

  func testMinorCaptureJitterKeepsDecisionButRefreshesActionEvidence() throws {
    let capture = LiveCapture(windowID: 0)
    let revisions = OSAllocatedUnfairLock(initialState: [UInt64]())
    capture.onFrameChange = { _, revision in revisions.withLock { $0.append(revision) } }
    let quiet = try thumbnailSample(patch: 0, grey: 128)
    let shimmer = try thumbnailSample(patch: 48, grey: 130)
    for pixels in [quiet, shimmer, quiet, shimmer, quiet] {
      capture.receive(.complete, attachments: [.displayTime: mach_absolute_time(),
        .dirtyRects: [CGRect(x: 0, y: 0, width: 48, height: 1)]], pixels: pixels)
    }
    XCTAssertEqual(revisions.withLock { $0 }, [1], "Only the initial picture invalidates a decision")
    XCTAssertEqual(capture.revisions.sample, 5)
    let frames = try XCTUnwrap(capture.envelopeSnapshot()).frames
    XCTAssertEqual(frames.count, 5)
    XCTAssertNotEqual(frames.first?.pixels, frames.dropFirst().first?.pixels, "The raw thumbnails really changed")
    XCTAssertEqual(frames.first?.pixels, frames.last?.pixels)
  }

  func testPlannerNoticesOneStrongPixelAndItsReturnEvenWithoutDirtyMetadata() throws {
    let capture = LiveCapture(windowID: 0)
    let revisions = OSAllocatedUnfairLock(initialState: [UInt64]())
    capture.onFrameChange = { _, revision in revisions.withLock { $0.append(revision) } }
    let quiet = try thumbnailSample(patch: 0, grey: 128)
    let control = try thumbnailSample(patch: 1, grey: 255)
    for pixels in [quiet, control, control, quiet] {
      capture.receive(.complete, attachments: [.displayTime: mach_absolute_time()], pixels: pixels)
    }
    XCTAssertEqual(revisions.withLock { $0 }, [1, 2, 3])
    capture.receive(.complete, attachments: [:], pixels: quiet)
    capture.receive(.complete, attachments: [.displayTime: mach_absolute_time()], pixels: nil)
    capture.receive(.complete, attachments: [.displayTime: mach_absolute_time()], pixels: quiet)
    XCTAssertEqual(revisions.withLock { $0 }, [1, 2, 3, 4, 5, 6])
  }

  func testPlannerKeepsAnchorAcrossGradualDriftAndChecksSuddenReversals() {
    var decisions = LiveCapture.DecisionFrames()
    var frame = [UInt8](repeating: 128, count: 96 * 64)
    XCTAssertTrue(decisions.advance(frame))
    for delta in 1...12 {
      frame[0] = 128 + UInt8(delta)
      XCTAssertFalse(decisions.advance(frame))
    }
    frame[0] = 141
    XCTAssertTrue(decisions.advance(frame), "Gradual drift crossed the original anchor")
    frame[0] = 133
    XCTAssertFalse(decisions.advance(frame))
    frame[0] = 149
    XCTAssertTrue(decisions.advance(frame), "Jumped by 16 levels from the previous picture")
  }

  /// Live on 2026-12-22: a blinking text cursor voided every step in TextEdit.
  func testABlinkingCursorStopsBeingNewsAndNothingElseDoes() {
    let off = [UInt8](repeating: 128, count: 96 * 64)
    var on = off, fading = off
    for cell in [4000, 4096] { on[cell] = 20; fading[cell] = 70 }
    func blinking(until end: Double) -> (LiveCapture.DecisionFrames, news: [Double]) {
      var decisions = LiveCapture.DecisionFrames(), news = [Double]()
      for tick in 0..<Int(end * 10) {
        let now = Double(tick) / 10, phase = tick % 10
        if decisions.advance(phase < 5 ? off : phase == 5 ? fading : on, at: now) { news.append(now) }
      }
      return (decisions, news)
    }
    XCTAssertLessThanOrEqual(blinking(until: 6).news.last ?? 0, 1.5, "known after a blink or two")
    // Typing, a dialog or a control anywhere else is still news, whichever way the cursor is.
    for cell in [100, 4001] {
      var (decisions, _) = blinking(until: 6), typed = on
      typed[cell] = 20
      XCTAssertTrue(decisions.advance(typed, at: 6.1), "\(cell)")
    }
    // Something the cursor never looked like, right where it blinks, is news too, but only the first time.
    var (known, _) = blinking(until: 6), other = off
    other[4000] = 220
    XCTAssertTrue(known.advance(other, at: 6.1)); XCTAssertFalse(known.advance(on, at: 6.4)); XCTAssertFalse(known.advance(other, at: 6.7))
    // A control that changes once and stays, or comes back later, was never a cursor.
    var decisions = LiveCapture.DecisionFrames()
    XCTAssertTrue(decisions.advance(off, at: 0)); XCTAssertTrue(decisions.advance(on, at: 1))
    XCTAssertTrue(decisions.advance(off, at: 4)); XCTAssertTrue(decisions.advance(on, at: 8))
    // A bigger area that flashes, such as a banner, never becomes one.
    var banner = off; for cell in 0..<40 { banner[cell] = 20 }
    decisions = .init()
    for tick in 0..<20 { XCTAssertTrue(decisions.advance(tick % 2 == 0 ? off : banner, at: Double(tick) * 0.5)) }
    // Once the blinking stopped, the same cells count again.
    (decisions, _) = blinking(until: 6)
    XCTAssertFalse(decisions.advance(off, at: 6.2)); XCTAssertTrue(decisions.advance(on, at: 9))
  }

  /// Live on 2026-12-22: TextEdit's cursor fades, so ten looks a second almost never see the same shade twice, and the
  /// window counted as changed four times a second for as long as a task lasted.
  func testAFadingCursorIsKnownAfterOneBlinkWhateverShadeEachLookCatches() {
    let paper = [UInt8](repeating: 245, count: 96 * 64)
    func shade(_ now: Double) -> UInt8 {
      let phase = now.truncatingRemainder(dividingBy: 1.07)
      let ink = phase < 0.45 ? 1 : phase < 0.62 ? 1 - (phase - 0.45) / 0.17 : phase < 0.9 ? 0 : (phase - 0.9) / 0.17
      return UInt8(245 - 190 * ink)
    }
    var decisions = LiveCapture.DecisionFrames(), news = [Double]()
    for tick in 0..<80 {
      let now = Double(tick) * 0.101
      var frame = paper
      frame[3000] = shade(now); frame[3001] = UInt8(245 - (245 - Int(shade(now))) / 3)
      if decisions.advance(frame, at: now) { news.append(now) }
    }
    XCTAssertLessThanOrEqual(news.last ?? 0, 2.2, "\(news)")
    // Words appearing beside it, or anywhere else, are news at once.
    for cell in [3002, 10] {
      var known = decisions, frame = paper
      frame[cell] = 90
      XCTAssertTrue(known.advance(frame, at: 8.1), "\(cell)")
    }
  }

  func testPlannerRejectsAmbiguousEvidenceAndBroadLowContrastChanges() {
    let quiet = [UInt8](repeating: 128, count: 96 * 64)
    var decisions = LiveCapture.DecisionFrames()
    XCTAssertTrue(decisions.advance(quiet))
    XCTAssertFalse(decisions.advance(quiet))
    XCTAssertTrue(decisions.advance(nil))
    XCTAssertTrue(decisions.advance(nil))
    XCTAssertTrue(decisions.advance(quiet))
    XCTAssertTrue(decisions.advance([]))
    XCTAssertTrue(decisions.advance(quiet))
    XCTAssertTrue(decisions.advance(Array(quiet.dropLast(96))))
    for (count, delta) in [(19, 5), (185, 3), (922, 13)] {
      var animated = quiet
      for i in 0..<count { animated[i] += UInt8(delta) }
      XCTAssertTrue(decisions.advance(quiet))
      XCTAssertTrue(decisions.advance(animated))
    }
  }

  func testCancelledStreamStartCannotPublishOrKeepAnUnownedCapture() {
    for mode in ["early","late","failed","ok"] {
      var running = mode != "early", requests = 0, stops = 0
      var reply: ((Bool) -> Void)?
      var outcomes = [Bool]()
      LiveCapture.issueStart(current:{ running },start:{ finish in
        requests += 1
        reply = finish
      },retire:{ stops += 1 },done:{ outcomes.append($0) })
      if mode == "late" { running = false }
      reply?(mode != "failed")
      XCTAssertEqual(outcomes,[mode=="ok"],mode)
      XCTAssertEqual(requests,mode=="early" ? 0:1,mode)
      XCTAssertEqual(stops,mode=="late" ? 1:0,mode)
    }
  }

  func testDocumentStreamPromotionNeedsTwoUnbrokenStreamsAndOnlyPublishesTheActiveOne() throws {
    for mode in ["ok","closed","cancelled","oldGap","newGap","late","changed"] {
      let slot = LiveCaptureSlot()
      let seen = OSAllocatedUnfairLock(initialState:[UInt64]())
      let old = LiveCapture(windowID:0,generation:4), next = LiveCapture(windowID:0,generation:5)
      func frame(_ stream:LiveCapture) throws {
        let sample = try thumbnailSample(patch:0,grey:128)
        stream.receive(.complete,attachments:[.displayTime:mach_absolute_time(),.scaleFactor:1.0,.contentScale:1.0,
          .contentRect:CGRect(x:0,y:0,width:96,height:64).dictionaryRepresentation],pixels:sample)
      }
      XCTAssertTrue(slot.install(old) { g,_ in seen.withLock { $0.append(g) } })
      try frame(old)
      let continuity = try XCTUnwrap(old.continuity)
      XCTAssertTrue(slot.stage(next,replacing:old))
      if mode == "late" { slot.shutdown() }
      try frame(next)
      XCTAssertEqual(seen.withLock { $0 },[4])
      if mode == "oldGap" { old.receive(.blank,attachments:[:],pixels:nil);try frame(old) }
      if mode == "newGap" { next.receive(.blank,attachments:[:],pixels:nil);try frame(next) }
      if mode == "closed" { slot.shutdown() }
      if mode == "cancelled" { slot.discard(next) }
      let source = mode == "changed" ? LiveCapture(windowID:0,generation:7) : old
      XCTAssertEqual(slot.promote(next,replacing:source,continuity:continuity),mode == "ok",mode)
      XCTAssertEqual(seen.withLock { $0.contains(5) },mode == "ok",mode)
      if mode == "ok" {
        XCTAssertTrue(slot.current === next)
        XCTAssertNil(old.continuity)
        old.onFrameChange?(4,45)
        XCTAssertEqual(seen.withLock { $0 },[4,5])
      }
      slot.shutdown()
      XCTAssertNil(slot.current)
      XCTAssertNil(next.continuity)
      XCTAssertNil(old.continuity)
      XCTAssertFalse(slot.install(LiveCapture(windowID:0)) { _,_ in XCTFail() })
    }
  }

  func testStreamGeometryInvalidatesEvenWhenNoPixelsAreDirty() throws {
    let capture = LiveCapture(windowID: 0, generation: 9)
    let revisions = OSAllocatedUnfairLock(initialState: [UInt64]())
    capture.onFrameChange = { generation, revision in
      XCTAssertEqual(generation, 9)
      revisions.withLock { $0.append(revision) }
    }
    let quiet = try thumbnailSample(patch: 0, grey: 128)
    let large = try thumbnailSample(patch: 0, grey: 128, width: 192, height: 128)
    var info: [SCStreamFrameInfo: Any] = [.scaleFactor: 1.0, .contentScale: 1.0,
      .contentRect: CGRect(x: 0, y: 0, width: 96, height: 64).dictionaryRepresentation]
    func send(_ pixels: CVPixelBuffer, _ revision: UInt64) {
      info[.displayTime] = mach_absolute_time()
      capture.receive(.complete, attachments: info, pixels: pixels)
      XCTAssertEqual(revisions.withLock { $0.last }, revision)
      XCTAssertEqual(capture.envelopeSnapshot()?.frameCount, 1)
      info[.dirtyRects] = []
    }
    send(quiet, 1)
    let original = try XCTUnwrap(capture.continuity)
    send(large, 2)  // Same aspect ratio and thumbnail grid.
    XCTAssertNotEqual(capture.continuity, original)
    info[.scaleFactor] = 2.0
    send(large, 3)
    info[.contentScale] = 0.75
    send(large, 4)
    info[.contentRect] = CGRect(x: 0, y: 0, width: 80, height: 64)
    send(large, 5)
    info[.contentRect] = CGRect(x: 8, y: 0, width: 80, height: 64)
    send(large, 6)
    if #available(macOS 13.1, *) {
      info[.screenRect] = CGRect(x: 8, y: 0, width: 80, height: 64)
      send(large, 7)
      info[.screenRect] = CGRect(x: 18, y: 0, width: 80, height: 64)
      send(large, 8)
    }
  }

  func testStreamLossRetiresThePictureAndInvalidatesTheDecision() throws {
    let quiet = try thumbnailSample(patch: 0, grey: 128)
    for status in [SCFrameStatus.blank, .suspended, .started, .stopped] {
      let capture = LiveCapture(windowID: 0)
      let revisions = OSAllocatedUnfairLock(initialState: [UInt64]())
      capture.onFrameChange = { _, revision in revisions.withLock { $0.append(revision) } }
      let ticks = mach_absolute_time()
      capture.receive(.complete, attachments: [.displayTime: ticks], pixels: quiet)
      let beforeLoss = try XCTUnwrap(capture.continuity)
      capture.receive(.idle, attachments: [:], pixels: nil)
      XCTAssertEqual(beforeLoss, capture.continuity)
      XCTAssertEqual(revisions.withLock { $0 }, [1])
      capture.receive(status, attachments: [:], pixels: nil)
      XCTAssertNil(capture.continuity)
      XCTAssertEqual(revisions.withLock { $0 }, [1, 2])
      capture.receive(.complete, attachments: [.displayTime: ticks], pixels: quiet)
      XCTAssertNil(capture.freeze()?.sample)
      XCTAssertNil(capture.envelopeSnapshot()?.newestTime)
      XCTAssertNil(capture.latestFrame(after: 0)?.time)
      capture.receive(.complete, attachments: [.displayTime: mach_absolute_time()], pixels: quiet)
      XCTAssertEqual(revisions.withLock { $0 }, status == .stopped ? [1, 2] : [1, 2, 3])
      XCTAssertEqual(capture.envelopeSnapshot()?.frameCount, status == .stopped ? nil : 1)
      XCTAssertNotEqual(beforeLoss, capture.continuity)
    }
  }

  func testNativeContinuitySurvivesRepaintButExpiresWithTheCapture() throws {
    let capture = LiveCapture(windowID: 0)
    XCTAssertNil(capture.continuity)
    let dark = try thumbnailSample(patch: 0, grey: 40)
    let light = try thumbnailSample(patch: 0, grey: 210)
    capture.receive(.complete, attachments: [.displayTime:mach_absolute_time()], pixels: dark)
    let prior = try XCTUnwrap(capture.continuity)
    capture.receive(.complete, attachments: [.displayTime:mach_absolute_time()], pixels: light)
    XCTAssertEqual(capture.continuity, prior)
    capture.checkSilence(at: ProcessInfo.processInfo.systemUptime + LiveRevisions.failureAfter + 1)
    XCTAssertNil(capture.continuity)
    capture.receive(.complete, attachments: [.displayTime:mach_absolute_time()], pixels: light)
    XCTAssertNotEqual(try XCTUnwrap(capture.continuity), prior)
    capture.stop()
    XCTAssertNil(capture.continuity)
  }

  func testSilentStreamExpiresOnceUnlessAnIdleReportKeepsItCurrent() throws {
    let capture = LiveCapture(windowID: 0)
    let quiet = try thumbnailSample(patch: 0, grey: 128)
    let revisions = OSAllocatedUnfairLock(initialState: [UInt64]())
    capture.onFrameChange = { _, revision in revisions.withLock { $0.append(revision) } }
    let displayed = ProcessInfo.processInfo.systemUptime - 1
    let ticks = CMClockConvertHostTimeToSystemUnits(CMTime(seconds: displayed, preferredTimescale: 1_000_000_000))
    capture.receive(.complete, attachments: [.displayTime: ticks], pixels: quiet)
    capture.receive(.idle, attachments: [:], pixels: nil)
    capture.checkSilence(at: displayed + LiveRevisions.failureAfter + 0.1)
    XCTAssertEqual(revisions.withLock { $0 }, [1])
    let expired = ProcessInfo.processInfo.systemUptime + LiveRevisions.failureAfter + 0.1
    capture.checkSilence(at: expired)
    capture.checkSilence(at: expired + 1)
    let queued = CMClockConvertHostTimeToSystemUnits(CMTime(seconds: displayed + 0.5, preferredTimescale: 1_000_000_000))
    capture.receive(.complete, attachments: [.displayTime: queued], pixels: quiet)
    XCTAssertNil(capture.freeze()?.sample)
    XCTAssertNil(capture.envelopeSnapshot()?.newestTime)
    XCTAssertEqual(revisions.withLock { $0 }, [1, 2])
    capture.receive(.complete, attachments: [.displayTime: mach_absolute_time()], pixels: quiet)
    XCTAssertEqual(revisions.withLock { $0 }, [1, 2, 3])
  }

  func testMalformedGeometryOrLateFrameCannotRepopulateTheEnvelope() throws {
    let capture = LiveCapture(windowID: 0)
    let quiet = try thumbnailSample(patch: 0, grey: 128)
    let old = ProcessInfo.processInfo.systemUptime - LiveRevisions.failureAfter - 0.5
    let late = CMClockConvertHostTimeToSystemUnits(CMTime(seconds: old, preferredTimescale: 1_000_000_000))
    capture.receive(.complete, attachments: [.displayTime: late], pixels: quiet)
    XCTAssertNil(capture.latestFrame(after: 0)?.time)
    for var info: [SCStreamFrameInfo: Any] in [[.scaleFactor: Double.nan], [.contentScale: 0], [.contentRect: "bad"]] {
      capture.receive(.complete, attachments: [.displayTime: mach_absolute_time()], pixels: quiet)
      XCTAssertNotNil(capture.latestFrame(after: 0)?.time)
      info[.displayTime] = mach_absolute_time()
      capture.receive(.complete, attachments: info, pixels: quiet)
      XCTAssertNil(capture.freeze()?.sample)
      XCTAssertNil(capture.latestFrame(after: 0)?.time)
    }
  }

  func testWindowMovementAndHidingCannotReuseTheOldGeometry() throws {
    let capture = LiveCapture(windowID: 0)
    let quiet = try thumbnailSample(patch: 0, grey: 128)
    let revisions = OSAllocatedUnfairLock(initialState: [UInt64]())
    capture.onFrameChange = { _, revision in revisions.withLock { $0.append(revision) } }
    let frame = CGRect(x: 10, y: 20, width: 96, height: 64)
    capture.noteWindow(frame: frame, visible: true)
    capture.receive(.complete, attachments: [.displayTime: mach_absolute_time()], pixels: quiet)
    capture.noteWindow(frame: frame, visible: true)
    XCTAssertEqual(revisions.withLock { $0 }, [1])
    let moved = frame.offsetBy(dx: 5, dy: 0)
    capture.noteWindow(frame: moved, visible: true)
    XCTAssertNil(capture.freeze())
    XCTAssertNil(capture.envelopeSnapshot())
    capture.receive(.complete, attachments: [.displayTime: mach_absolute_time()], pixels: quiet)
    capture.noteWindow(frame: moved, visible: false)
    XCTAssertNil(capture.latestFrame(after: 0))
    XCTAssertEqual(revisions.withLock { $0 }, [1, 2, 3, 4])
  }

  func testDelayedCaptureCallbackCannotTurnAHoverIntoAPostPressFrame() throws {
    let capture = LiveCapture(windowID: 0)
    let displayed = ProcessInfo.processInfo.systemUptime - 0.2
    let ticks = CMClockConvertHostTimeToSystemUnits(CMTime(seconds: displayed, preferredTimescale: 1_000_000_000))
    capture.receive(.complete, attachments: [.displayTime: NSNumber(value: ticks)], pixels: try samplePixels())
    XCTAssertNil(capture.latestFrame(after: displayed + 0.1)?.time)
    XCTAssertEqual(try XCTUnwrap(capture.latestFrame(after: displayed - 0.1)?.time), displayed, accuracy: 0.000001)
    XCTAssertEqual(try XCTUnwrap(capture.revisions.lastCompleteFrameAt), displayed, accuracy: 0.000001)
  }

  func testUnusableDisplayTimeInvalidatesCachedEvidence() throws {
    let capture = LiveCapture(windowID: 0)
    let pixels = try samplePixels()
    for invalid in [nil, UInt64(0), UInt64.max] {
      capture.receive(.complete, attachments: [.displayTime: mach_absolute_time()], pixels: pixels)
      XCTAssertNotNil(capture.latestFrame(after: 0)?.time)
      capture.receive(.complete, attachments: invalid.map { [.displayTime: $0] } ?? [:], pixels: pixels)
      XCTAssertNil(capture.latestFrame(after: 0)?.time)
      XCTAssertNil(capture.envelopeSnapshot()?.newestTime)
      XCTAssertNil(capture.freeze()?.sample)
    }
  }

  func testRepeatedAndOlderDisplayTimesCannotRefreshEvidence() throws {
    let capture = LiveCapture(windowID: 0)
    let pixels = try samplePixels()
    let now = mach_absolute_time()
    for ticks in [now, now, now - 1_000] {
      capture.receive(.complete, attachments: [.displayTime: ticks], pixels: pixels)
    }
    XCTAssertEqual(capture.revisions.sample, 1)
    XCTAssertEqual(capture.envelopeSnapshot()?.frameCount, 1)
  }

  func testScreenshotScanRefusesSecureOrIncompleteTreesBeforeTheElementCap() {
    for (role, subrole) in [("AXTextField", "AXSecureTextField"), ("AXSecureTextField", ""),
      ("AXGroup", "AXPassword"), ("", "")] {
      var scan = LiveProjector.ImageScan()
      for _ in 0...LiveObservationBuilder.maxElements { scan.visit("AXButton", "") }
      XCTAssertTrue(scan.safe)
      scan.visit(role, subrole)
      scan.visit("AXButton", "")
      XCTAssertFalse(scan.safe)
    }
    var scan = LiveProjector.ImageScan()
    scan.visit("AXToolbar", "")
    XCTAssertTrue(scan.permitsImage(requireWebArea: false))
    XCTAssertFalse(scan.permitsImage(requireWebArea: true))
    scan.visit("AXWebArea", "")
    XCTAssertTrue(scan.permitsImage(requireWebArea: true))
    scan.incomplete()
    XCTAssertFalse(scan.permitsImage(requireWebArea: true))
    XCTAssertFalse(scan.safe)
    XCTAssertEqual(scan.skipReason(requireWebArea: true), .incompleteAX)
  }

  func testImageScanReportsExactSkipReasonsAndPriority() {
    var missingPage = LiveProjector.ImageScan()
    missingPage.visit("AXToolbar", "")
    XCTAssertEqual(missingPage.skipReason(requireWebArea: true), .missingWebArea)
    XCTAssertNil(missingPage.skipReason(requireWebArea: false))
    XCTAssertEqual(missingPage.skipReason(requireWebArea: false, childSurfaces: 1), .childSurface)

    var timedOut = LiveProjector.ImageScan()
    timedOut.incomplete(.timeout)
    XCTAssertTrue(timedOut.timedOut)
    XCTAssertFalse(timedOut.safe)
    XCTAssertEqual(timedOut.skipReason(requireWebArea: false), .timeout)
    // A protected field discovered later still takes priority over an earlier limit/timeout.
    timedOut.visit("AXSecureTextField", "")
    XCTAssertEqual(timedOut.skipReason(requireWebArea: false), .protectedRole)

    var nodeLimited = LiveProjector.ImageScan()
    nodeLimited.incomplete(.nodeLimit)
    XCTAssertFalse(nodeLimited.timedOut)
    XCTAssertEqual(nodeLimited.skipReason(requireWebArea: false), .nodeLimit)

    var depthLimited = LiveProjector.ImageScan()
    depthLimited.incomplete(.depthLimit)
    XCTAssertFalse(depthLimited.timedOut)
    XCTAssertEqual(depthLimited.skipReason(requireWebArea: false), .depthLimit)

    var axFailed = LiveProjector.ImageScan()
    axFailed.incomplete(.incompleteAX)
    XCTAssertEqual(axFailed.skipReason(requireWebArea: false), .incompleteAX)
  }

  func testTimedOutPixelRecheckKeepsTheAXProjectionUnlessTheWindowChanged() throws {
    let frame = CGRect(x: 0, y: 0, width: 500, height: 400)
    let handle = AXUIElementCreateSystemWide()
    let node = LiveNode(role: "AXButton", label: "Next", frame: CGRect(x: 10, y: 10, width: 40, height: 30),
      actions: ["AXPress"], handle: handle)
    let original = LiveAXRead(windowID: 7, frame: frame, elements: [(handle, "AXButton")], childSurfaces: 0)
    let before = LiveProjector.Read(nodes: [node], ax: original, imageSafe: true)
    var partial = original
    partial.elements = []
    func recheck(_ ax: LiveAXRead<AXUIElement>) -> LiveProjector.PixelCheck {
      let after = LiveProjector.Read(nodes: [], ax: ax, imageSkipReason: .timeout, timedOut: true)
      return before.pixelCheck(sampleWindowFrame: frame, after: after)
    }
    XCTAssertEqual(recheck(partial), .textOnly(.timeout))
    XCTAssertFalse(before.canTryStreamOCR(wantImage: true, skipped: .timeout))
    var table = ViewTable<AXUIElement>()
    let projection = try LiveProjector().project(view: 1, scene: 1, app: "Test", title: "Test",
      read: before, frozen: nil, wantImage: true, withheld: nil, table: &table)
    XCTAssertNil(projection.image)
    XCTAssertEqual(projection.elements.map(\.label), ["Next"])
    let complete = LiveProjector.Read(nodes: [], ax: partial, imageSafe: true)
    XCTAssertEqual(before.pixelCheck(sampleWindowFrame: frame, after: complete), .withheld(.incoherent))
    partial.childSurfaces = 1
    XCTAssertEqual(recheck(partial), .withheld(.modalInserted))
    partial.childSurfaces = 0
    partial.windowID = 8
    XCTAssertEqual(recheck(partial), .withheld(.incoherent))
    partial.windowID = 7
    partial.frame.origin.x += 10
    XCTAssertEqual(recheck(partial), .withheld(.incoherent))
  }

  func testStreamOCRRequiresTwoSafeReadsEvenForAXOnlyRequests() {
    let frame = CGRect(x: 0, y: 0, width: 300, height: 300)
    let ax = LiveAXRead<AXUIElement>(windowID: 1, frame: frame, elements: [], childSurfaces: 0)
    let safe = LiveProjector.Read(nodes: [], ax: ax, imageSafe: true)
    XCTAssertTrue(safe.canTryStreamOCR(wantImage: false, skipped: nil))
    XCTAssertTrue(safe.canTryStreamOCR(wantImage: true, skipped: .captureFailed))
    XCTAssertFalse(safe.canTryStreamOCR(wantImage: true, skipped: nil))
    XCTAssertEqual(safe.pixelCheck(sampleWindowFrame: frame, after: safe), .safe)
    // A protected group outside the projection need not change the element list.
    for cause in [LiveProjector.ImageSkipReason.protectedRole, .incompleteAX, .timeout, .nodeLimit, .depthLimit,
      .missingWebArea, .childSurface] {
      let unsafe = LiveProjector.Read(nodes: [], ax: ax, imageSkipReason: cause, timedOut: cause == .timeout)
      XCTAssertFalse(unsafe.canTryStreamOCR(wantImage: false, skipped: nil))
      XCTAssertFalse(safe.canTryStreamOCR(wantImage: true, skipped: cause))
      XCTAssertEqual(unsafe.pixelCheck(sampleWindowFrame: frame, after: safe), .textOnly(cause))
      XCTAssertEqual(safe.pixelCheck(sampleWindowFrame: frame, after: unsafe), .textOnly(cause))
    }
  }

  func testProjectorBatchValueClassificationAndNodeCap() {
    XCTAssertEqual(LiveProjector.maxNodes, 40_000)
    func subrole(_ value: AnyObject) -> String? {
      let (status, result) = LiveProjector.NodeRead.decode(value)
      return LiveProjector.decodeSubrole(status: status, value: result)
    }
    XCTAssertEqual(subrole("AXSearchField" as CFString), "AXSearchField")
    XCTAssertEqual(subrole(NSNull()), "")
    var point = CGPoint(x: 10, y: 20)
    let pointValue = AXValueCreate(.cgPoint, &point)!
    XCTAssertEqual(LiveProjector.NodeRead.decode(pointValue).0, .success)
    XCTAssertNil(subrole(pointValue))
    for absentError in [AXError.noValue, AXError.attributeUnsupported] {
      var err = absentError
      XCTAssertEqual(subrole(AXValueCreate(.axError, &err)!), "")
    }
    for failedError in [AXError.cannotComplete, AXError.invalidUIElement, AXError.failure] {
      var err = failedError
      XCTAssertNil(subrole(AXValueCreate(.axError, &err)!))
    }
    XCTAssertNil(LiveProjector.decodeSubrole(status: .cannotComplete, value: nil))
    XCTAssertNil(LiveProjector.decodeSubrole(status: .failure, value: nil))
    XCTAssertNil(LiveProjector.decodeSubrole(status: .success, value: NSNumber(value: 1)))
    XCTAssertEqual(LiveProjector.decodeSubrole(status: .attributeUnsupported, value: nil), "")
    XCTAssertEqual(LiveProjector.decodeSubrole(status: .noValue, value: nil), "")
    XCTAssertEqual(LiveProjector.decodeSubrole(status: .success, value: "AXSecureTextField" as CFString), "AXSecureTextField")
  }

  func testDisplayMetadataNeverRequestsValueForProtectedFields() {
    for keys in [LiveProjector.NodeRead.keys, LiveProjector.NodeRead.coherenceKeys] {
      XCTAssertFalse(keys.contains(kAXValueAttribute))
      XCTAssertFalse(keys.contains(kAXPlaceholderValueAttribute))
      XCTAssertTrue(keys.contains(kAXRoleAttribute))
      XCTAssertTrue(keys.contains(kAXSubroleAttribute))
      XCTAssertTrue(keys.contains(kAXChildrenAttribute))
    }
    for (role, subrole) in [("AXSecureTextField", ""), ("AXTextField", "AXSecureTextField"),
      ("AXTextField", "password"), ("AXTextField", nil), ("", ""), ("", nil)] as [(String, String?)] {
      XCTAssertNil(LiveProjector.displayValue(role: role, subrole: subrole) {
        XCTFail("read a protected value"); return "value"
      })
      XCTAssertEqual(LiveProjector.label(role: role, subrole: subrole, title: nil, description: nil) {
        XCTFail("read a protected placeholder"); return "hint"
      }, "")
    }
    XCTAssertEqual(LiveProjector.displayValue(role: "AXTextField", subrole: "") { "hello" }, "hello")
  }

  func testLiveReadAndLiveStateBlockProtectedAndUnreadableSubroleValues() {
    let protectedCases: [(String, String?)] = [
      ("AXSecureTextField", ""),
      ("AXTextField", "AXSecureTextField"),
      ("AXTextField", "password"),
      ("AXTextField", nil),
      ("", ""),
      ("", nil),
    ]
    let ordinary = LiveExact(role: "AXTextField", subrole: "", label: "Field", value: "hello", enabled: true,
      title: "Field", description: nil)

    for (role, subrole) in protectedCases {
      var readValueCalled = false
      var readPlaceholderCalled = false
      let read = LiveHelperBackend.buildLiveRead(
        readRole: role,
        subrole: subrole,
        enabledRead: true,
        readTitle: { nil },
        readDescription: { nil },
        readPlaceholder: { readPlaceholderCalled = true; return "Password" },
        readValue: { readValueCalled = true; return "secret" }
      )
      XCTAssertFalse(readValueCalled, "liveRead must not read value for \(role)/\(String(describing: subrole))")
      XCTAssertFalse(readPlaceholderCalled, "liveRead must not read placeholder for \(role)/\(String(describing: subrole))")
      XCTAssertNil(read.exact.value, "\(role)/\(String(describing: subrole))")
      if subrole == nil {
        XCTAssertFalse(read.subroleReadable)
        XCTAssertTrue(read.secure)
        XCTAssertFalse(read.exact.subroleReadable)
        XCTAssertFalse(LiveHelperBackend.exactHolds(read.exact, read.exact))
        XCTAssertFalse(LiveHelperBackend.exactHolds(ordinary, read.exact))
        XCTAssertFalse(LiveHelperBackend.exactHolds(read.exact, ordinary))
      }

      var stateValueCalled = false
      let state = LiveHelperBackend.buildLiveState(
        readRole: role,
        subrole: subrole,
        readTitle: { "Title" },
        readDescription: { nil },
        readValue: { stateValueCalled = true; return "secret" },
        readEnabled: { true }
      )
      XCTAssertFalse(stateValueCalled, "liveState must not read value for \(role)/\(String(describing: subrole))")
      if role.isEmpty || subrole == nil {
        XCTAssertNil(state)
      } else {
        XCTAssertEqual(state?.count, 6)
        XCTAssertNil(state?[4])
      }
    }

    // Nil role also fails closed in liveState without reading value.
    var nilRoleValueCalled = false
    XCTAssertNil(LiveHelperBackend.buildLiveState(
      readRole: nil,
      subrole: "",
      readTitle: { nil },
      readDescription: { nil },
      readValue: { nilRoleValueCalled = true; return "secret" },
      readEnabled: { true }
    ))
    XCTAssertFalse(nilRoleValueCalled)

    // Genuinely absent subrole ("") still works for normal fields and preserves nil slot 1 in liveState.
    let normalRead = LiveHelperBackend.buildLiveRead(
      readRole: "AXTextField",
      subrole: LiveProjector.decodeSubrole(status: .noValue, value: nil),
      enabledRead: true,
      readTitle: { "Field" },
      readDescription: { nil },
      readPlaceholder: { "Enter text" },
      readValue: { "hello" }
    )
    XCTAssertTrue(normalRead.subroleReadable)
    XCTAssertFalse(normalRead.secure)
    XCTAssertEqual(normalRead.exact.value, Array("hello".utf16))
    XCTAssertTrue(LiveHelperBackend.exactHolds(normalRead.exact, normalRead.exact))

    let normalButtonState = LiveHelperBackend.buildLiveState(
      readRole: "AXButton",
      subrole: LiveProjector.decodeSubrole(status: .attributeUnsupported, value: nil),
      readTitle: { "OK" },
      readDescription: { nil },
      readValue: { "1" },
      readEnabled: { true }
    )
    XCTAssertEqual(normalButtonState, ["AXButton", nil, "OK", nil, "1", "1"])

    let searchState = LiveHelperBackend.buildLiveState(
      readRole: "AXTextField",
      subrole: LiveProjector.decodeSubrole(status: .success, value: "AXSearchField" as CFString),
      readTitle: { "Find" },
      readDescription: { nil },
      readValue: { "abc" },
      readEnabled: { true }
    )
    XCTAssertEqual(searchState, ["AXTextField", "AXSearchField", "Find", nil, "abc", "1"])
  }

  func testCaptureSizeRoundsSoItNeverFallsShortOfTheGeometry() throws {
    var checked = 0
    for w in stride(from: 301.0, through: 977.0, by: 23.7) {
      for h in stride(from: 211.0, through: 903.0, by: 29.1) {
        for scale in [1.0, 2.0, 1280.0 / max(w, h), 0.64] {
          let size = LiveCapture.pixelSize(CGSize(width: w, height: h), scale: scale)
          XCTAssertEqual(size.width, Int((w * scale).rounded()))
          XCTAssertEqual(size.height, Int((h * scale).rounded()))
          let s = min(Double(size.width) / w, Double(size.height) / h)
          XCTAssertNoThrow(try LiveGeometry(windowFrame: CGRect(x: 0, y: 0, width: w, height: h), scale: s,
            imageSize: IntSize(size.width, size.height), generation: 1), "\(w)x\(h)@\(scale)")
          checked += 1
        }
      }
    }
    XCTAssertGreaterThan(checked, 800)
    XCTAssertEqual(LiveCapture.pixelSize(CGSize(width: 0.2, height: 0.2), scale: 1).width, 1)
  }

  /// Words are read off the stream only while its picture has the window's own shape.
  func testAVeryWideOrTallWindowKeepsItsShapeInTheStream() {
    func size(_ width: Double, _ height: Double, scale: CGFloat = 2) -> [Int] {
      let size = LiveCapture.streamSize(CGSize(width: width, height: height), scale: scale)
      return [size.width, size.height]
    }
    XCTAssertEqual(size(3008, 1692), [4096, 2304])
    XCTAssertEqual(size(1000, 2560), [1600, 4096])
    XCTAssertEqual(size(5120, 2880), [4096, 2304], "too big both ways")
    XCTAssertEqual(size(2048, 1000), [4096, 2000], "just fits")
    XCTAssertEqual(size(1200, 800), [2400, 1600])
    XCTAssertEqual(size(9000, 0.4, scale: 1), [4096, 1])
  }

  /// The crop is cut here from a whole-window capture, so it can't depend on what space `sourceRect` uses.
  func testCropCutsTheWindowSpotOutOfTheWholeCapture() throws {
    // A 2x capture of a 100 x 60 pt content: each pixel's red channel is its x, green its y.
    let w = 200, h = 120
    var bytes = [UInt8](repeating: 255, count: w * h * 4)
    for y in 0..<h { for x in 0..<w { let i = (y * w + x) * 4; bytes[i] = UInt8(x); bytes[i + 1] = UInt8(y) } }
    let provider = CGDataProvider(data: Data(bytes) as CFData)!
    let image = CGImage(width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4,
      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
      provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)!
    let cut = try XCTUnwrap(LiveCapture.crop(image, rect: CGRect(x: 10, y: 20, width: 16, height: 8), scale: 2))
    XCTAssertEqual(cut.width, 32); XCTAssertEqual(cut.height, 16)
    let data = try XCTUnwrap(cut.dataProvider?.data) as Data
    XCTAssertEqual(data[0], 20); XCTAssertEqual(data[1], 40)   // top-left of the cut is (20, 40) in pixels
    // The whole window fits exactly; a cut past the edge (the window grew) is refused, one rounding pixel is not.
    XCTAssertNotNil(LiveCapture.crop(image, rect: CGRect(x: 0, y: 0, width: 100, height: 60), scale: 2))
    XCTAssertNotNil(LiveCapture.crop(image, rect: CGRect(x: 0.4, y: 0, width: 100, height: 60), scale: 2))
    XCTAssertNil(LiveCapture.crop(image, rect: CGRect(x: 10, y: 0, width: 100, height: 60), scale: 2))
  }

  func testAPixelActDeliversTheSyntheticEntryNeverATableLookup() throws {
    let handle = AXUIElementCreateSystemWide()
    let entry = LiveEntry(handle: handle, role: "AXGroup", frame: CGRect(x: 0, y: 0, width: 50, height: 50), signature: "s",
      recognized: LiveRecognized(point: CGPoint(x: 7, y: 8), box: .zero, text: "", backingRole: "AXGroup", backingFrame: .zero,
        backingSignature: "s"))
    let ref = LiveClickAt.pseudoRef([30, 40])
    let resolved: (view: UInt64, ref: String, point: CGPoint, entry: LiveEntry<AXUIElement>?)? = (4, ref, CGPoint(x: 7, y: 8), entry)
    let none: (String) throws -> LiveEntry<AXUIElement> = { _ in XCTFail("table lookup"); throw Refusal("unknown_ref") }
    for act in [LiveAct.clickAt(at: [30, 40]), .scrollAt(at: [30, 40], direction: "down", steps: 1), .typeTextAt(at: [30, 40], text: "x")] {
      let spot = try LiveHelperBackend.spot(for: act, view: 4, resolved: resolved, lookup: none)
      XCTAssertEqual(spot.point, CGPoint(x: 7, y: 8)); XCTAssertNotNil(spot.entry?.recognized)
    }
    // Another pixel, another view, nothing resolved, or a ref act answered by a pixel entry: stale.
    for (act, view, r) in [(LiveAct.clickAt(at: [31, 40]), UInt64(4), resolved), (.clickAt(at: [30, 40]), 5, resolved),
      (.clickAt(at: [30, 40]), 4, nil), (.click(ref: "e1"), 4, resolved)] {
      XCTAssertThrowsError(try LiveHelperBackend.spot(for: act, view: view, resolved: r, lookup: none)) {
        XCTAssertEqual(($0 as? LiveNotDelivered)?.code, "stale")
      }
    }
    // Keyboard acts name nothing and refuse a leftover resolution.
    XCTAssertNil(try LiveHelperBackend.spot(for: .pressKey(keys: "cmd+t"), view: 4, resolved: nil, lookup: none).entry)
    XCTAssertThrowsError(try LiveHelperBackend.spot(for: .pressKey(keys: "cmd+t"), view: 4, resolved: resolved, lookup: none))
  }

  /// typeTextAt clicks first and types only when focus went into an editable field that holds the click.
  func testTypeTextAtRefusesWhenTheClickDidNotLandInAnEditableField() {
    let spot = CGPoint(x: 100, y: 100), field = CGRect(x: 80, y: 90, width: 120, height: 24)
    XCTAssertTrue(LiveHelperBackend.clickedInto(spot, focused: field, editable: true, inWindow: true))
    XCTAssertFalse(LiveHelperBackend.clickedInto(spot, focused: field, editable: false, inWindow: true))           // a button kept focus
    XCTAssertFalse(LiveHelperBackend.clickedInto(spot, focused: field, editable: true, inWindow: false))           // another window
    XCTAssertFalse(LiveHelperBackend.clickedInto(CGPoint(x: 400, y: 100), focused: field, editable: true, inWindow: true))  // the address bar kept focus
    XCTAssertFalse(LiveHelperBackend.clickedInto(spot, focused: nil, editable: true, inWindow: true))
  }

  func testOnlyAnApprovedReadCanProjectBoundWindowPixels() throws {
    let context = try XCTUnwrap(CGContext(data: nil, width: 120, height: 80, bitsPerComponent: 8,
      bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
    let frame = CGRect(x: 10, y: 30, width: 120, height: 80)
    let shot = FrozenSample(image: try XCTUnwrap(context.makeImage()), windowFrame: frame, scale: 1, sample: 1, scene: 1)
    for (requested, safe, withheld, expected) in [(true, true, false, true), (false, true, false, false),
      (true, false, false, false), (true, true, true, false)] {
      var table = ViewTable<AXUIElement>()
      let read = LiveProjector.Read(nodes: [], ax: LiveAXRead(windowID: 1, frame: frame, elements: [], childSurfaces: 0),
        imageSafe: safe)
      let obs = try LiveProjector().project(view: 1, scene: 1, app: "Sample", title: "Sample", read: read,
        frozen: shot, wantImage: requested, withheld: withheld ? .occluded : nil, table: &table)
      XCTAssertEqual(obs.image != nil, expected)
      if let jpeg = obs.image {
        XCTAssertEqual(jpeg.format, "jpeg")
        let data = try XCTUnwrap(Data(base64Encoded: jpeg.base64))
        XCTAssertNotNil(NSImage(data: data))
      }
    }
  }

  private func row(_ pid: Int32, layer: Int = 0, alpha: Double = 1, frame: CGRect = CGRect(x: 0, y: 0, width: 400, height: 300)) -> LiveTargetChoice.Row {
    LiveTargetChoice.Row(pid: pid, windowID: UInt32(pid) + 100, layer: layer, alpha: alpha, frame: frame)
  }
  private func choose(_ rows: [LiveTargetChoice.Row], _ bundles: [Int32: String]) -> LiveTargetChoice.Row? {
    LiveTargetChoice.choose(rows: rows, ownPID: 1, bundle: { bundles[$0] })
  }

  func testPreservationOnlyProbesTheSameForegroundWindow() {
    let pinned = row(2)
    let sibling = LiveTargetChoice.Row(pid: 2, windowID: 99, layer: 0, alpha: 1, frame: pinned.frame)
    var probes: [UInt32] = []
    func keep(_ rows: [LiveTargetChoice.Row], readable: Bool = true) -> LiveTargetChoice.Row? {
      LiveTargetChoice.preserved(rows: rows, ownPID: 1, pid: 2, windowID: pinned.windowID,
        bundle: { [2: "com.apple.TextEdit", 3: "com.apple.Safari", 4: "com.apple.SecurityAgent"][$0] },
        usable: { probes.append($0.windowID); return readable })
    }
    XCTAssertNil(keep([row(3), pinned]))
    XCTAssertNil(keep([sibling, pinned]))
    XCTAssertNil(keep([row(4), pinned]))
    XCTAssertNil(keep([row(3)]))
    XCTAssertTrue(probes.isEmpty)
    XCTAssertNil(keep([pinned, sibling], readable: false))
    XCTAssertEqual(keep([row(1), row(2, frame: CGRect(x: 0, y: 0, width: 66, height: 20)), pinned]), pinned)
    XCTAssertEqual(probes, [pinned.windowID, pinned.windowID])
  }

  func testChoosesTheFrontMostAllowedWindow() {
    XCTAssertEqual(choose([row(10), row(11)], [10: "com.apple.calculator", 11: "com.apple.notes"])?.pid, 10)
  }

  func testSkipsTheDriversOwnSurfacesAndNonNormalWindows() {
    let rows = [row(1), row(2), row(3, layer: 25), row(4, alpha: 0), row(5, frame: .zero), row(6)]
    let bundles: [Int32: String] = [1: "dev.apexdeck.unified-computer-use", 2: "dev.apexdeck.driver", 3: "com.apple.notes",
      4: "com.apple.notes", 5: "com.apple.notes", 6: "com.apple.calculator"]
    XCTAssertEqual(choose(rows, bundles)?.pid, 6)
  }

  func testRefusesSecuritySurfacesAndUnknownOwnersInsteadOfLookingBehindThem() {
    let behind = row(20)
    for bundle in ["com.apple.SecurityAgent", "com.apple.loginwindow",
      "com.apple.keychainaccess", "com.apple.Passwords", "com.apple.UserNotificationCenter"] {
      XCTAssertNil(choose([row(10), behind], [10: bundle, 20: "com.apple.calculator"]), bundle)
    }
    XCTAssertNil(choose([row(10), behind], [20: "com.apple.calculator"]))            // no bundle ID
    XCTAssertNil(choose([row(10), behind], [10: "not a bundle", 20: "com.apple.calculator"]))
    XCTAssertNil(choose([], [:]))
  }

  /// 2026-12-18: "how is it that apexdriver cannot use the mouse and keyboard for apex deck by my voice
  /// command?" Deck was refused (`target_refused`). It is an app like any other now; the Driver's own
  /// windows (Island, consent, Autopilot) and the UCU helper are still never targets.
  func testApexDeckIsATargetButTheDriversOwnSurfacesAreNot() {
    XCTAssertTrue(LiveTargetChoice.allowed("dev.apexdeck.app"))
    XCTAssertEqual(choose([row(10), row(20)], [10: "dev.apexdeck.app", 20: "com.apple.calculator"])?.pid, 10)
    XCTAssertEqual(try hinted([row(10)], LiveTargetHint(pid: 10, bundle: "dev.apexdeck.app", windowID: nil),
      [10: "dev.apexdeck.app"]).get().pid, 10)
    XCTAssertEqual(choose([row(2), row(3), row(10)], [2: "dev.apexdeck.driver", 3: "dev.apexdeck.unified-computer-use",
      10: "dev.apexdeck.app"])?.pid, 10)
    func code(_ r: Result<LiveTargetChoice.Row, Refusal>) -> String? { if case .failure(let e) = r { return e.code }; return nil }
    // A hint at the Driver itself is skipped by bindTarget before this; if one ever got here it stays refused.
    XCTAssertFalse(LiveTargetChoice.allowed("com.apple.SecurityAgent"))
    XCTAssertEqual(code(hinted([row(12)], LiveTargetHint(pid: 12, bundle: "com.apple.loginwindow", windowID: nil),
      [12: "com.apple.loginwindow"])), "target_refused")
  }

  /// The real layout on 2026-12-18 18:00 (front to back): full-screen Brave's two 40 px strips with no
  /// accessibility children, its 109 px toolbar window with no accessibility window at all, then the
  /// full-screen page, Deck, and Brave's normal YouTube window. The Driver bound the first strip and saw
  /// 0 elements on every YouTube step.
  private var fullScreenBrave: (rows: [LiveTargetChoice.Row], usable: Set<UInt32>) {
    let brave: Int32 = 44, deck: Int32 = 88
    let rows = [
      LiveTargetChoice.Row(pid: brave, windowID: 19184, layer: 0, alpha: 1, frame: CGRect(x: 0, y: -1120, width: 1920, height: 40)),
      LiveTargetChoice.Row(pid: brave, windowID: 19183, layer: 0, alpha: 1, frame: CGRect(x: 0, y: -1121, width: 1920, height: 41)),
      LiveTargetChoice.Row(pid: brave, windowID: 19479, layer: 0, alpha: 1, frame: CGRect(x: 0, y: -1080, width: 1920, height: 109)),
      LiveTargetChoice.Row(pid: brave, windowID: 19182, layer: 0, alpha: 1, frame: CGRect(x: 0, y: -1080, width: 1920, height: 1080)),
      LiveTargetChoice.Row(pid: deck, windowID: 19577, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 29, width: 1352, height: 761)),
      LiveTargetChoice.Row(pid: brave, windowID: 10433, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 29, width: 1352, height: 761)),
    ]
    // Only real windows have an accessibility window with something in it (the strips have none inside).
    return (rows, [19182, 19577, 10433])
  }

  func testFullScreenBrowserStripsAreNeverTheTarget() throws {
    let (rows, usable) = fullScreenBrave
    let bundles: [Int32: String] = [44: "com.brave.Browser", 88: "dev.apexdeck.app"]
    let pick = LiveTargetChoice.choose(rows: rows, ownPID: 1, bundle: { bundles[$0] }, usable: { usable.contains($0.windowID) })
    XCTAssertEqual(pick?.windowID, 19182, "the full-screen page, not a strip")
    let hint = LiveTargetHint(pid: 44, bundle: "com.brave.Browser", windowID: nil)
    XCTAssertEqual(try LiveTargetChoice.chooseHinted(rows: rows, hint: hint, bundle: { bundles[$0] },
      usable: { usable.contains($0.windowID) }).get().windowID, 19182)
    // A remembered strip is not a window either: the app's front-most real window wins.
    let rememberedStrip = LiveTargetHint(pid: 44, bundle: "com.brave.Browser", windowID: 19184)
    XCTAssertEqual(try LiveTargetChoice.chooseHinted(rows: rows, hint: rememberedStrip, bundle: { bundles[$0] },
      usable: { usable.contains($0.windowID) }).get().windowID, 19182)
    // A remembered real window still wins over the front one.
    let remembered = LiveTargetHint(pid: 44, bundle: "com.brave.Browser", windowID: 10433)
    XCTAssertEqual(try LiveTargetChoice.chooseHinted(rows: rows, hint: remembered, bundle: { bundles[$0] },
      usable: { usable.contains($0.windowID) }).get().windowID, 10433)
    // Size alone rules the strips out even when accessibility can't be asked.
    XCTAssertEqual(LiveTargetChoice.choose(rows: Array(rows.prefix(2)) + [rows[3]], ownPID: 1, bundle: { bundles[$0] })?.windowID, 19182)
  }

  func testAnAppWithOnlyStripsHasNoTarget() {
    let strip = LiveTargetChoice.Row(pid: 10, windowID: 1, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 0, width: 900, height: 32))
    func code(_ r: Result<LiveTargetChoice.Row, Refusal>) -> String? { if case .failure(let e) = r { return e.code }; return nil }
    XCTAssertEqual(code(LiveTargetChoice.chooseHinted(rows: [strip], hint: LiveTargetHint(pid: 10, bundle: "com.example.term", windowID: nil),
      bundle: { _ in "com.example.term" })), "target_gone")
    // A strip of another app in front does not decide the app: the person's window behind it does.
    let otherStrip = LiveTargetChoice.Row(pid: 10, windowID: 1, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 0, width: 900, height: 32))
    XCTAssertEqual(LiveTargetChoice.choose(rows: [otherStrip, row(20)], ownPID: 1,
      bundle: { [10: "com.example.term", 20: "com.apple.notes"][$0] })?.pid, 20)
    // A full-size window the Mac can't read is still the app in front: no other app's window is bound instead.
    XCTAssertNil(LiveTargetChoice.choose(rows: [row(10), row(20)], ownPID: 1, bundle: { [10: "com.example.term", 20: "com.apple.notes"][$0] },
      usable: { $0.pid != 10 }))
  }

  /// Review of d135ef84 (2026-12-18): when Brave's accessibility read failed, `choose` passed over every
  /// Brave window and bound the next app behind it (Deck here, TextEdit in the review). The app in front
  /// decides; only its own windows can be bound.
  func testAnUnreadableFrontAppNeverHandsTheTargetToTheAppBehindIt() {
    let (rows, _) = fullScreenBrave
    let textEdit = LiveTargetChoice.Row(pid: 55, windowID: 700, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 29, width: 900, height: 700))
    let bundles: [Int32: String] = [44: "com.brave.Browser", 88: "dev.apexdeck.app", 55: "com.apple.TextEdit"]
    XCTAssertNil(LiveTargetChoice.choose(rows: rows + [textEdit], ownPID: 1, bundle: { bundles[$0] }, usable: { $0.pid != 44 }))
    // Brave's other real window (behind Deck) is still Brave, so it may be bound when the full-screen one can't be read.
    XCTAssertEqual(LiveTargetChoice.choose(rows: rows + [textEdit], ownPID: 1, bundle: { bundles[$0] },
      usable: { $0.windowID == 10433 || $0.pid != 44 })?.windowID, 10433)
  }

  /// Review of d135ef84: every window got its own one-second probe. The remembered window is probed first
  /// (one probe in the usual case), strips are ruled out by size without a probe, and probing stops at the
  /// first window that works.
  func testProbesTheRememberedWindowFirstAndStopsAtTheFirstWorkableOne() throws {
    let (rows, usable) = fullScreenBrave
    let bundles: [Int32: String] = [44: "com.brave.Browser", 88: "dev.apexdeck.app"]
    var probed = [UInt32]()
    let probe: (LiveTargetChoice.Row) -> Bool = { probed.append($0.windowID); return usable.contains($0.windowID) }
    let remembered = LiveTargetHint(pid: 44, bundle: "com.brave.Browser", windowID: 10433)
    XCTAssertEqual(try LiveTargetChoice.chooseHinted(rows: rows, hint: remembered, bundle: { bundles[$0] }, usable: probe).get().windowID, 10433)
    XCTAssertEqual(probed, [10433])
    probed = []
    let noWindow = LiveTargetHint(pid: 44, bundle: "com.brave.Browser", windowID: nil)
    XCTAssertEqual(try LiveTargetChoice.chooseHinted(rows: rows, hint: noWindow, bundle: { bundles[$0] }, usable: probe).get().windowID, 19182)
    XCTAssertEqual(probed, [19479, 19182], "strips are never probed; nothing after the page is")
    probed = []
    XCTAssertEqual(LiveTargetChoice.choose(rows: rows, ownPID: 1, bundle: { bundles[$0] }, usable: probe)?.windowID, 19182)
    XCTAssertEqual(probed, [19479, 19182])
    // A remembered window that stopped working is probed once, then the others front to back.
    probed = []
    let stale = LiveTargetHint(pid: 44, bundle: "com.brave.Browser", windowID: 19479)
    XCTAssertEqual(try LiveTargetChoice.chooseHinted(rows: rows, hint: stale, bundle: { bundles[$0] }, usable: probe).get().windowID, 19182)
    XCTAssertEqual(probed, [19479, 19182])
  }

  /// All the probes of one bind share one budget, so a hung app costs at most that budget, not a second per window.
  func testAllProbesOfOneBindShareOneDeadline() {
    var clock = 10.0
    var given = [Double]()
    let probe = LiveTargetChoice.budgeted(1.0, now: { clock }) { _, left in given.append(left); clock += 0.6; return false }
    let window = row(10)
    XCTAssertFalse(probe(window)); XCTAssertFalse(probe(window)); XCTAssertFalse(probe(window))
    XCTAssertEqual(given.count, 2, "the third probe would start after the budget is spent")
    XCTAssertEqual(given[0], 1.0, accuracy: 1e-9)
    XCTAssertEqual(given[1], 0.4, accuracy: 1e-9)
  }

  /// Review of d135ef84: the dev build of the Driver (dev.apexdeck.driver.dev) passed `allowed`,
  /// so a request could open or click that build's own Stop and Autopilot switches.
  func testEveryBuildOfTheDriverAndTheHelperIsItsOwnSurface() {
    for bundle in ["dev.apexdeck.driver", "dev.apexdeck.driver.dev", "DEV.APEXDECK.DRIVER.DEV", "dev.apexdeck.driver.nightly",
      "dev.apexdeck.unified-computer-use", "dev.apexdeck.unified-computer-use.nightly", "dev.apexdeck.unified-computer-use.dev"] {
      XCTAssertFalse(LiveTargetChoice.allowed(bundle), bundle)
      XCTAssertTrue(LiveTargetChoice.isOwnSurface(bundle, pid: 9, ownPID: 1), bundle)
      XCTAssertNil(BrowserNavigation(launch: bundle), bundle)
    }
    XCTAssertEqual(choose([row(2), row(3)], [2: "dev.apexdeck.driver.dev", 3: "com.apple.notes"])?.pid, 3)
    XCTAssertTrue(LiveTargetChoice.allowed("dev.apexdeck.app"))
    XCTAssertTrue(LiveTargetChoice.allowed("dev.apexdeck.app.nightly"))
  }

  func testARefusedAppInFrontStillFailsClosedWhateverItsShape() {
    let securityStrip = LiveTargetChoice.Row(pid: 10, windowID: 1, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 0, width: 400, height: 30))
    XCTAssertNil(LiveTargetChoice.choose(rows: [securityStrip, row(20)], ownPID: 1,
      bundle: { [10: "com.apple.SecurityAgent", 20: "com.apple.notes"][$0] }))
  }

  func testSystemSettingsIsAllowedButTheDriverAndLoginWindowStayRefused() {
    XCTAssertEqual(choose([row(10)], [10: "com.apple.systempreferences"])?.pid, 10)
    XCTAssertEqual(choose([row(10)], [10: "com.apple.Safari"])?.pid, 10)
    XCTAssertEqual(choose([row(10)], [10: "com.apple.finder"])?.pid, 10)
    XCTAssertTrue(LiveTargetChoice.allowed("com.apple.systempreferences"))
    XCTAssertFalse(LiveTargetChoice.allowed("dev.apexdeck.driver"))
    XCTAssertFalse(LiveTargetChoice.allowed("com.apple.loginwindow"))
    // The Driver's own surface is skipped (the app behind it decides), never a target.
    XCTAssertEqual(choose([row(2), row(3)], [2: "dev.apexdeck.driver", 3: "com.apple.systempreferences"])?.pid, 3)
  }

  private func hinted(_ rows: [LiveTargetChoice.Row], _ hint: LiveTargetHint, _ bundles: [Int32: String]) -> Result<LiveTargetChoice.Row, Refusal> {
    LiveTargetChoice.chooseHinted(rows: rows, hint: hint, bundle: { bundles[$0] })
  }

  func testHintPicksTheAppThePersonWasInNotTheFrontMostWindow() throws {
    let rows = [row(10), row(11)]
    let bundles: [Int32: String] = [10: "com.apple.safari", 11: "com.apple.systempreferences"]
    XCTAssertEqual(try hinted(rows, LiveTargetHint(pid: 11, bundle: "com.apple.systempreferences", windowID: nil), bundles).get().pid, 11)
    // A remembered window id wins over the app's front window.
    let second = LiveTargetChoice.Row(pid: 11, windowID: 999, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 0, width: 300, height: 300))
    XCTAssertEqual(try hinted([row(11), second], LiveTargetHint(pid: 11, bundle: "com.apple.systempreferences", windowID: 999), bundles).get().windowID, 999)
    // Each goal re-picks: a different hint gives a different app from the same window list.
    XCTAssertEqual(try hinted(rows, LiveTargetHint(pid: 10, bundle: "com.apple.Safari", windowID: nil), bundles).get().pid, 10)
  }

  func testHintFailsClosed() {
    let bundles: [Int32: String] = [10: "com.apple.safari", 11: "dev.apexdeck.driver", 12: "com.apple.loginwindow", 13: "com.apple.finder"]
    func code(_ r: Result<LiveTargetChoice.Row, Refusal>) -> String? { if case .failure(let e) = r { return e.code }; return nil }
    // pid reused by another app since the press
    XCTAssertEqual(code(hinted([row(10)], LiveTargetHint(pid: 10, bundle: "com.apple.notes", windowID: nil), bundles)), "target_gone")
    // no usable window
    XCTAssertEqual(code(hinted([row(10, alpha: 0), row(10, layer: 25)], LiveTargetHint(pid: 10, bundle: "com.apple.Safari", windowID: nil), bundles)), "target_gone")
    XCTAssertEqual(code(hinted([row(12)], LiveTargetHint(pid: 12, bundle: "com.apple.loginwindow", windowID: nil), bundles)), "target_refused")
    XCTAssertEqual(code(hinted([row(11)], LiveTargetHint(pid: 11, bundle: "dev.apexdeck.driver", windowID: nil), bundles)), "target_refused")
    // Finder is an app like any other
    XCTAssertNil(code(hinted([row(13)], LiveTargetHint(pid: 13, bundle: "com.apple.finder", windowID: nil), bundles)))
  }

  /// Live on 2026-12-21: an address bar was refused as "stale" on every try, because only boxes in a page counted.
  func testASidebarIsTheListBeforeTheFirstDividerAtTheLeftEdge() {
    let window = CGRect(x: 100, y: 50, width: 1000, height: 700)
    func side(_ role: String, _ from: LiveProjector.Side, _ frame: CGRect = .zero, _ dividers: [CGFloat] = []) -> LiveProjector.Side {
      LiveProjector.side(role: role, inherited: from, window: window, frame: { frame }, dividers: { dividers })
    }
    XCTAssertEqual(side("AXSplitGroup", .none, .zero, [350, 900]), .pane(350))
    for none in [[], [900], [110]] as [[CGFloat]] { XCTAssertEqual(side("AXSplitGroup", .none, .zero, none), .none, "\(none)") }
    let list = CGRect(x: 100, y: 90, width: 240, height: 600)
    XCTAssertEqual(side("AXOutline", .pane(350), list), .list)
    XCTAssertEqual(side("AXScrollArea", .pane(350), list), .pane(350))
    let row = CGRect(x: 100, y: 120, width: 240, height: 32)
    XCTAssertEqual(side("AXRow", .list, row), .row(row))
    XCTAssertEqual(side("AXCell", .row(row), list), .row(row))
    func picks(_ role: String, _ x: CGFloat, _ from: LiveProjector.Side) -> Bool {
      LiveProjector.picksPage(role: role, frame: CGRect(x: x, y: 124, width: 60, height: 24), side: from)
    }
    XCTAssertTrue(picks("AXRow", 100, .list)); XCTAssertTrue(picks("AXButton", 117, .row(row))); XCTAssertTrue(picks("AXStaticText", 140, .row(row)))
    XCTAssertFalse(picks("AXButton", 270, .row(row)), "an eject button in the row"); XCTAssertFalse(picks("AXButton", 117, .pane(350)))
    // A file list, a list in the middle, one wider than its pane, a table of messages, and anything in a page.
    XCTAssertEqual(side("AXOutline", .none, list), .none)
    XCTAssertEqual(side("AXOutline", .pane(350), list.offsetBy(dx: 60, dy: 0)), .pane(350))
    XCTAssertEqual(side("AXOutline", .pane(350), CGRect(x: 100, y: 90, width: 700, height: 600)), .pane(350))
    XCTAssertEqual(side("AXTable", .pane(350), list), .pane(350))
    XCTAssertEqual(side("AXWebArea", .list), .none); XCTAssertEqual(side("AXWebArea", .row(row)), .none)
    XCTAssertEqual(side("AXSplitGroup", .pane(350)), .none)
  }

  func testAMissingSubroleOnlyPassesOnAControlThatHoldsNoText() {
    for role in ["AXGroup", "AXToolbar", "AXButton", "AXRow", "AXStaticText"] { XCTAssertTrue(LiveProjector.holdsNoText(role), role) }
    for role in ["", "AXUnknown", "AXTextField", "AXTextArea", "AXSearchField", "AXComboBox", "AXSecureTextField", "AXWebArea", "AXDateField"] {
      XCTAssertFalse(LiveProjector.holdsNoText(role), role)
    }
  }

  func testMissingNativeButtonSubroleAgreesAcrossProjectionRevalidationAndClickProof() throws {
    var failure = AXError.failure
    let (status, value) = LiveProjector.NodeRead.decode(try XCTUnwrap(AXValueCreate(.axError, &failure)))
    let observed = try XCTUnwrap(LiveProjector.decodeSubrole(status: status, value: value, role: "AXButton") { true })
    XCTAssertEqual(observed, "")
    let frame = CGRect(x: 0, y: 0, width: 100, height: 50)
    let geometry = try LiveGeometry(windowFrame: frame, scale: 1, imageSize: IntSize(100, 50), generation: 1)
    var button = LiveNode(role: "AXButton", subrole: observed, label: "Open", frame: frame, handle: 1)
    button.titleRead = "Open"
    let (look, table) = LiveObservationBuilder.build(view: 1, scene: 1, app: "Finder", windowTitle: "",
      geometry: geometry, nodes: [button], image: nil)
    XCTAssertEqual(look.elements.first?.label, "Open")

    let current = LiveProjector.decodeSubrole(status: .failure, value: nil, role: "AXButton") {
      LiveHelperBackend.nativeAncestors(1, window: 0, role: { _ in "AXToolbar" }, parent: { [1: 2, 2: 0][$0] }, same: ==)
    }
    let live = LiveHelperBackend.buildLiveRead(readRole: "AXButton", subrole: current, enabledRead: true,
      readTitle: { "Open" }, readDescription: { nil }, readPlaceholder: { nil }, readValue: { nil })
    XCTAssertFalse(live.secure)
    XCTAssertTrue(LiveHelperBackend.exactHolds(table["e1"]?.exact, live.exact))
    XCTAssertEqual(LiveHelperBackend.buildLiveState(readRole: "AXButton", subrole: current,
      readTitle: { "Open" }, readDescription: { nil }, readValue: { nil }, readEnabled: { true }),
      ["AXButton", nil, "Open", nil, nil, "1"])
  }

  func testGenericSubroleFailureStaysProtectedOutsideKnownNativeControls() {
    for role in ["", "AXUnknown", "AXWebArea", "AXSecureTextField", "AXTextField", "AXTextArea",
      "AXSearchField", "AXComboBox", "AXDateField", "AXTimeField"] {
      XCTAssertNil(LiveProjector.decodeSubrole(status: .failure, value: nil, role: role) { true }, role)
    }
    for ancestor in ["AXWebArea", "AXUnknown", "", nil] {
      XCTAssertNil(LiveProjector.decodeSubrole(status: .failure, value: nil, role: "AXButton") {
        LiveHelperBackend.nativeAncestors(1, window: 0, role: { _ in ancestor }, parent: { [1: 2, 2: 0][$0] }, same: ==)
      })
    }
    XCTAssertNil(LiveProjector.decodeSubrole(status: .failure, value: nil, role: "AXButton"))
    for error in [AXError.cannotComplete, .invalidUIElement, .notImplemented, .illegalArgument] {
      XCTAssertNil(LiveProjector.decodeSubrole(status: error, value: nil, role: "AXButton") {
        XCTFail("Only a generic failure needs a native check"); return true
      })
    }
    XCTAssertNil(LiveProjector.decodeSubrole(status: .success, value: NSNumber(value: 1), role: "AXButton") { true })
    let secure = LiveProjector.decodeSubrole(status: .success, value: "AXSecureTextField" as CFString, role: "AXButton") { true }
    XCTAssertNil(LiveProjector.displayValue(role: "AXButton", subrole: secure) { XCTFail("protected"); return nil })
  }

  func testALongScrollTakesFewBigTurnsOfTheWheel() throws {
    for steps in 1...100 {
      let wheel = LiveHelperBackend.wheel(steps: steps), asked = steps * 3
      XCTAssertNoThrow(try InputRequest.scroll(direction: "down", amount: wheel.turns))
      XCTAssertTrue((asked..<asked + 15).contains(wheel.turns * Int(wheel.lines)), "\(steps)")
    }
    XCTAssertEqual(LiveHelperBackend.wheel(steps: 5).lines, 3, "a small scroll is as it was")
  }

  /// Opt-in: reads two real apps already open, and clicks nothing. Prints no names.
  func testRealSidebarsAreRecognized() throws {
    guard ProcessInfo.processInfo.environment["APEX_DRIVER_TEST_SIDEBARS"] == "1" else { throw XCTSkip("opt-in") }
    func nodes(_ bundle: String) throws -> [LiveNode<AXUIElement>] {
      let app = try XCTUnwrap(NSRunningApplication.runningApplications(withBundleIdentifier: bundle).first, bundle)
      let windows = attr(AXUIElementCreateApplication(app.processIdentifier), kAXWindowsAttribute) as? [AXUIElement] ?? []
      let window = try XCTUnwrap(windows.first { string($0, kAXSubroleAttribute) == kAXStandardWindowSubrole as String }, bundle)
      return LiveProjector().read(window: window, windowID: 0, frame: try XCTUnwrap(rect(window))).nodes
    }
    let settings = try nodes("com.apple.systempreferences")
    for page in ["General", "Displays", "Desktop & Dock"] {
      XCTAssertTrue(settings.contains { $0.role == "AXButton" && $0.label == page && $0.sidebar }, page)
    }
    XCTAssertTrue(settings.contains { !$0.sidebar && $0.role != "AXScrollArea" }, "the page itself is not a sidebar")
    let finder = try nodes("com.apple.finder")
    XCTAssertTrue(finder.contains { $0.role == "AXRow" && $0.sidebar })
    let files = finder.filter { ($0.value ?? "").hasSuffix(".pdf") || $0.label.hasSuffix(".pdf") }
    XCTAssertFalse(files.isEmpty); XCTAssertFalse(files.contains { $0.sidebar })
    // The picture is sent only once the whole window was read in time and nothing secret is in it.
    let app = try XCTUnwrap(NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.finder").first)
    let window = try XCTUnwrap((attr(AXUIElementCreateApplication(app.processIdentifier), kAXWindowsAttribute) as? [AXUIElement])?
      .first { string($0, kAXSubroleAttribute) == kAXStandardWindowSubrole as String })
    for _ in 0..<5 {
      let from = ProcessInfo.processInfo.systemUptime
      let read = LiveProjector().read(window: window, windowID: 0, frame: try XCTUnwrap(rect(window)), checkImage: true)
      let seconds = ProcessInfo.processInfo.systemUptime - from
      XCTAssertTrue(read.imageSafe || seconds >= 1.5, "refused after \(seconds) s, before its time ran out")
      print("SIDEBARS finder image_safe=\(read.imageSafe) ms=\(Int((ProcessInfo.processInfo.systemUptime - from) * 1000)) nodes=\(read.nodes.count)")
    }
  }

  /// One message for all of a control's attributes must answer exactly as one message each does, errors included: the
  /// picture is withheld on the kind of error. Opt-in like the check above, on the same two real windows.
  func testReadingAControlAtOnceAnswersAsReadingItPieceByPiece() throws {
    guard ProcessInfo.processInfo.environment["APEX_DRIVER_TEST_SIDEBARS"] == "1" else { throw XCTSkip("opt-in") }
    func kind(_ e: AXError) -> String {
      switch e { case .success: return "answer"; case .attributeUnsupported, .noValue: return "none"; default: return "failed \(e.rawValue)" }
    }
    for bundle in ["com.apple.systempreferences", "com.apple.finder"] {
      let app = try XCTUnwrap(NSRunningApplication.runningApplications(withBundleIdentifier: bundle).first, bundle)
      let windows = attr(AXUIElementCreateApplication(app.processIdentifier), kAXWindowsAttribute) as? [AXUIElement] ?? []
      var queue = Array(windows.prefix(1)), seen = 0, differ = [String](), once = 0.0, apart = 0.0
      while let e = queue.popLast(), seen < 400 {
        seen += 1
        let t0 = ProcessInfo.processInfo.systemUptime
        let all = LiveProjector.NodeRead(e)
        let t1 = ProcessInfo.processInfo.systemUptime
        for key in LiveProjector.NodeRead.keys {
          func difference(_ all: LiveProjector.NodeRead) -> String? {
            var alone: CFTypeRef?
            let error = AXUIElementCopyAttributeValue(e, key as CFString, &alone)
            let (batched, value) = all.copy(key)
            if kind(batched) != kind(error) { return "\(key): \(kind(batched)) / \(kind(error))" }
            if error == .success, let value, let alone, !CFEqual(value, alone) { return "\(key): other value" }
            return nil
          }
          // A control that moved between the two reads is read again.
          if difference(all) != nil, difference(.init(e)) != nil, let why = difference(.init(e)) { differ.append(why) }
        }
        once += t1 - t0; apart += ProcessInfo.processInfo.systemUptime - t1
        queue += all.attr(kAXChildrenAttribute) as? [AXUIElement] ?? []
      }
      XCTAssertGreaterThan(seen, 50, bundle)
      XCTAssertEqual(differ, [], bundle)
      print("ATONCE \(bundle) controls=\(seen) once_ms=\(Int(once * 1000)) apart_ms=\(Int(apart * 1000))")
    }
  }

  /// Part of a made-up window that this test process answers for itself: no app, no window and no input.
  private final class Part: NSAccessibilityElement {
    override func accessibilityActionNames() -> [NSAccessibility.Action] { [] }
  }
  private func part(_ role: NSAccessibility.Role, _ label: String = "", _ kids: [NSAccessibilityElement] = []) -> NSAccessibilityElement {
    let e = Part()
    e.setAccessibilityRole(role); e.setAccessibilityLabel(label); e.setAccessibilityChildren(kids)
    e.setAccessibilityFrame(NSRect(x: 0, y: 0, width: 10, height: 10))
    return e
  }
  /// Until this has run, a process answers no accessibility question, not even its own.
  private static let app: NSApplication = { NSApplication.shared.finishLaunching(); return .shared }()
  /// `drawn`: which of a list's children, by place, is drawn at each point down from its top.
  private func look(at kids: [NSAccessibilityElement], picture: Bool, edit: Bool = false, drawn: [Int]? = nil,
    includeMetadata: Bool = true, budget: Double = 1.5) -> LiveProjector.Read {
    Self.app.setAccessibilityChildren(kids)
    defer { Self.app.setAccessibilityChildren(nil) }
    let projector = LiveProjector()
    var asked = 0
    if let drawn {
      projector.drawn = { list, _ in
        defer { asked += 1 }
        guard let kids = attr(list, kAXChildrenAttribute) as? [AXUIElement], let at = drawn.dropFirst(asked).first ?? drawn.last
        else { return nil }
        return at < kids.count ? kids[at] : nil
      }
    }
    return projector.read(window: AXUIElementCreateApplication(getpid()), windowID: 0,
      frame: CGRect(x: -1e5, y: -1e5, width: 2e5, height: 2e5), budget: budget, checkImage: picture, forEdit: edit,
      includeMetadata: includeMetadata)
  }

  // Exercise an actual AX tree past the former 8,000-node cutoff. The cap on the
  // text projection must not limit either safety scan.
  func testImageScanReadsPastEightThousandNodesAndStillFindsAProtectedField() {
    let groups = (0..<81).map { _ in part(.group, "", (0..<100).map { _ in part(.group) }) }
    let ordinary = part(.textField, "Search")
    let first = look(at: groups + [ordinary], picture: true, budget: 12)
    XCTAssertTrue(first.imageSafe, String(describing: first.imageSkipReason))
    XCTAssertTrue(first.nodes.contains { $0.label == "Search" })
    let protected = part(.textField, "Protected")
    protected.setAccessibilitySubrole(.secureTextField)
    let check = look(at: groups + [protected], picture: true, includeMetadata: false, budget: 12)
    XCTAssertFalse(check.imageSafe)
    XCTAssertEqual(check.imageSkipReason, .protectedRole)
  }

  func testCoherenceKeepsIdentityAndScansBeyondTheProjectionWithoutReadingDisplayMetadata() {
    let field = part(.textField, "Search")
    field.setAccessibilityValue("query")
    let normal = look(at: [field], picture: true)
    let check = look(at: [field], picture: true, includeMetadata: false)
    XCTAssertEqual(normal.nodes.first?.value, "query")
    XCTAssertEqual(check.nodes.first?.label, "")
    XCTAssertNil(check.nodes.first?.value)
    XCTAssertEqual(normal.ax.elements.map { $0.role }, check.ax.elements.map { $0.role })
    XCTAssertTrue(check.imageSafe)
    let hidden = part(.textField, "Protected")
    hidden.setAccessibilitySubrole(.secureTextField)
    let controls = (0..<LiveObservationBuilder.maxElements).map { part(.button, "Action \($0)") }
    let blocked = look(at: controls + [hidden], picture: true, includeMetadata: false)
    XCTAssertEqual(blocked.nodes.count, LiveObservationBuilder.maxElements)
    XCTAssertEqual(blocked.imageSkipReason, .protectedRole)
    XCTAssertFalse(blocked.imageSafe)
    let expired = look(at: [field], picture: true, includeMetadata: false, budget: 0)
    XCTAssertTrue(expired.timedOut)
    XCTAssertEqual(expired.imageSkipReason, .timeout)
    XCTAssertFalse(expired.imageSafe)
  }

  /// The model picks from a look with a picture, and the step is checked on one without: a control that only the first
  /// lists could never be pressed.
  func testALookWithoutAPictureReadsAsDeepAsOneWithIt() {
    for groups in [10, 40, Policy.maxAncestry - 1, Policy.maxAncestry] {
      var page = part(.button, "Deep")
      for _ in 0..<groups { page = part(.group, "", [page]) }
      for picture in [true, false] {
        XCTAssertEqual(look(at: [page], picture: picture).nodes.map(\.label), groups < Policy.maxAncestry ? ["Deep"] : [],
          "\(groups) groups, picture \(picture)")
      }
    }
  }

  private func list(_ role: NSAccessibility.Role, _ rows: [NSAccessibilityElement], shows: ArraySlice<NSAccessibilityElement>)
    -> NSAccessibilityElement {
    let list = part(role, "Files", rows + [part(.button, "Name")])
    list.setAccessibilityFrame(NSRect(x: 0, y: 0, width: 10, height: 40))
    list.setAccessibilityRows(rows); list.setAccessibilityVisibleRows(Array(shows))
    return list
  }

  func testALongListIsReadAsFarAsItShowsAndSoIsWhatComesAfterIt() {
    let rows = (0..<1_000).map { row in part(.row, "Row \(row)", (0..<9).map { part(.cell, "\(row).\($0)") }) }
    for role in [NSAccessibility.Role.table, .outline] {
      for picture in [true, false] {
        let read = look(at: [list(role, rows, shows: rows[600...601]), part(.button, "After")], picture: picture, drawn: [600])
        XCTAssertEqual(read.nodes.map(\.label),
          ["Files", "Row 600"] + (0..<9).map { "600.\($0)" } + ["Row 601"] + (0..<9).map { "601.\($0)" } + ["Name", "After"],
          "\(role.rawValue), picture \(picture)")
        XCTAssertEqual(read.imageSafe, picture)
      }
    }
  }

  /// Rows are 1 to 6, 8 a column and 9 the heading, in the order AppKit lists them.
  func testOnlyRowsAListPlainlySaysAreOffScreenAreLeftOut() {
    let children = [1, 2, 3, 4, 5, 6, 8, 9], rows = [1, 2, 3, 4, 5, 6]
    XCTAssertEqual(LiveProjector.onScreen(children, rows: rows, visible: [3, 4]), [3, 4, 8, 9])
    XCTAssertEqual(LiveProjector.onScreen(children, rows: rows, visible: rows), children)
    XCTAssertEqual(LiveProjector.onScreen([9, 1, 2, 7, 3], rows: [1, 2, 3], visible: [2, 3]), [9, 2, 7, 3], "one it doesn't call a row")
    for (rows, visible, why) in [(nil, [3, 4], "no rows"), (rows, nil, "no answer"), (rows, [], "none on screen"),
      (rows, [3, 5], "a gap"), (rows, [4, 3], "another order"), (rows, [6, 7], "a row it doesn't have"),
      (rows, [3, 3], "one twice")] as [([Int]?, [Int]?, String)] {
      XCTAssertEqual(LiveProjector.onScreen(children, rows: rows, visible: visible), children, why)
    }
    // 11 and 12 are inside row 1, which has scrolled off itself while they haven't.
    XCTAssertEqual(LiveProjector.onScreen([1, 2, 9], rows: [1, 11, 12, 2], visible: [11, 12]), [1, 2, 9])
    XCTAssertEqual(LiveProjector.onScreen([1, 2, 9], rows: [1, 11, 12, 2], visible: [12, 2]), [1, 2, 9])
    XCTAssertEqual(LiveProjector.onScreen([Int](), rows: [], visible: []), [])
  }

  /// Every row is read for one, except those the list plainly says are off screen.
  func testAPasswordBoxInAListStopsThePictureUnlessItsRowIsOffScreen() {
    let secret = part(.textField, "Password")
    secret.setAccessibilitySubrole(.secureTextField)
    let rows = (0..<6).map { row in part(.row, "Row \(row)", [row == 3 ? secret : part(.cell, "Cell \(row)")]) }
    for role in [NSAccessibility.Role.table, .outline] {
      XCTAssertTrue(look(at: [list(role, rows, shows: rows[0...2])], picture: true).imageSafe)
      XCTAssertFalse(look(at: [list(role, rows, shows: rows[2...3])], picture: true).imageSafe)
      XCTAssertFalse(look(at: [list(role, rows, shows: [])], picture: true).imageSafe, "it doesn't say what it shows")
      XCTAssertFalse(look(at: [part(role, "Files", rows)], picture: true).imageSafe, "nor here")
      // Scrolled past it, so the picture is safe only if it isn't pinned over the top.
      let past = [list(role, rows, shows: rows[4...5])]
      XCTAssertTrue(look(at: past, picture: true, drawn: [4]).imageSafe)
      XCTAssertFalse(look(at: past, picture: true, drawn: [3, 4]).imageSafe, "still drawn at the top")
      XCTAssertFalse(look(at: past, picture: true, drawn: [99]).imageSafe, "what is drawn there can't be told")
    }
  }

  func testAHeaderPinnedOverAScrolledListIsReadForAPicture() {
    let rows = (0..<6).map { part(.row, "Row \($0)", [part(.cell, "Cell \($0)")]) }
    func labels(_ drawn: [Int]) -> [String] {
      let read = look(at: [list(.outline, rows, shows: rows[4...5])], picture: true, drawn: drawn)
      XCTAssertTrue(read.imageSafe)
      return read.nodes.map(\.label)
    }
    XCTAssertEqual(labels([4]), ["Files", "Row 4", "Cell 4", "Row 5", "Cell 5", "Name"])
    XCTAssertEqual(labels([6, 0, 0, 4]), ["Files", "Row 0", "Cell 0", "Row 4", "Cell 4", "Row 5", "Cell 5", "Name"])
    XCTAssertEqual(labels([0]).count, 14, "the first row never came, so all of it is read")
  }

  func testWhatIsPinnedIsFoundBetweenTheEdgeAndTheFirstRow() {
    func pinned(_ drawn: [Int?], visible: Set<Int> = [5, 6]) -> Set<Int>? {
      var asked = 0
      return LiveProjector.pinned(at: drawn.map { _ in .zero }, visible: visible) { _ in defer { asked += 1 }; return drawn[asked] }
    }
    XCTAssertEqual(pinned([5]), [])
    XCTAssertEqual(pinned([nil, 9, 1, 1, 5, 2]), [9, 1], "column titles, a header, then the first row")
    XCTAssertNil(pinned([1, 1]), "the first row never came")
    XCTAssertNil(pinned([nil, nil]))
    XCTAssertNil(pinned([]))
    // What can't be told is read in full, and a list at its start has nothing above.
    let kids = [1, 2, 3, 4, 9]
    XCTAssertEqual(LiveProjector.onScreen(kids, rows: [1, 2, 3, 4], visible: [3, 4], drawn: { _ in [1] }), [1, 3, 4, 9])
    XCTAssertEqual(LiveProjector.onScreen(kids, rows: [1, 2, 3, 4], visible: [3, 4], drawn: { _ in nil }), kids)
    XCTAssertEqual(LiveProjector.onScreen(kids, rows: [1, 2, 3, 4], visible: [1, 2], drawn: { _ in XCTFail("nothing above"); return nil }), [1, 2, 9])
    let window = CGRect(x: 0, y: 0, width: 400, height: 300), list = CGRect(x: 100, y: -900, width: 200, height: 5_000)
    let points = LiveProjector.topEdge(list, scroll: CGRect(x: 100, y: 50, width: 200, height: 200), window: window)
    XCTAssertEqual(points.first, CGPoint(x: 200, y: 53))
    XCTAssertEqual(points.count, 13)
    XCTAssertEqual(LiveProjector.topEdge(list, scroll: nil, window: window).first, CGPoint(x: 200, y: 3))
    XCTAssertEqual(LiveProjector.topEdge(list, scroll: nil, window: CGRect(x: 0, y: 5_000, width: 9, height: 9)), [])
    XCTAssertEqual(LiveProjector.topEdge(nil, scroll: nil, window: window), [])
  }

  /// An edit is allowed only in a window with exactly the text boxes it knows, and one of them can have scrolled off.
  func testAnEditStillCountsATextBoxInARowOffScreen() throws {
    let rows = (0..<6).map { row in part(.row, "Row \(row)", [part(row == 3 ? .textField : .cell, "\(row)")]) }
    let list = list(.table, rows, shows: rows[0...1])
    let tree = try XCTUnwrap(look(at: [list], picture: true, edit: true).editTree)
    XCTAssertEqual(tree.filter { $0.role == "AXRow" }.count, 6)
    XCTAssertEqual(tree.filter { $0.role == "AXTextField" }.count, 1)
  }

  func testOnlyAFoldedAwayListRowMayRefuseToListItsChildren() {
    let flat = CGRect(x: 183, y: 283, width: 195, height: 0), open = CGRect(x: 183, y: 283, width: 195, height: 28)
    XCTAssertTrue(LiveProjector.foldedAway("AXCell", flat)); XCTAssertTrue(LiveProjector.foldedAway("AXRow", flat))
    XCTAssertFalse(LiveProjector.foldedAway("AXCell", open), "it shows something")
    XCTAssertFalse(LiveProjector.foldedAway("AXCell", nil), "its place can't be read")
    XCTAssertFalse(LiveProjector.foldedAway("AXGroup", flat), "a flat group can still show what overflows it")
  }

  func testABrowsersOwnBoxIsNeverOneInAPage() {
    // 0 window, 1 toolbar, 2 address bar, 3 page, 4 box in the page, 5 unreadable group, 6 box in it, 7 button, 8 loose box
    let roles: [Int: String] = [0: "AXWindow", 1: "AXToolbar", 2: "AXTextField", 3: "AXWebArea", 4: "AXTextField", 6: "AXTextField", 7: "AXButton", 8: "AXTextField"]
    let parents = [1: 0, 2: 1, 3: 0, 4: 3, 5: 0, 6: 5, 7: 1]
    func own(_ box: Int) -> Bool {
      LiveHelperBackend.outsidePage(box, window: 0, role: { roles[$0] }, parent: { parents[$0] }, same: ==)
    }
    XCTAssertTrue(own(2))
    XCTAssertFalse(own(4), "a box in a page")
    XCTAssertFalse(own(6), "a parent that doesn't read")
    XCTAssertFalse(own(7), "not a text box")
    XCTAssertFalse(own(8), "never reaches the window")
    XCTAssertFalse(LiveHelperBackend.outsidePage(9, window: 0, role: { _ in "AXTextField" }, parent: { _ in 9 }, same: ==), "a cycle")
  }

  func testOnlyASelectedRestAfterOurWordsIsACompletion() {
    func shown(_ value: String, _ at: Int, _ length: Int) -> LiveHelperBackend.Filled {
      .read(ApexDriver.State(value: value, selection: NSRange(location: at, length: length)), "you")
    }
    XCTAssertEqual(shown("you", 3, 0), .exact)
    XCTAssertEqual(shown("youtube.com", 3, 8), .completed)
    XCTAssertEqual(shown("youtube.com", 11, 0), .other, "nothing selected: not ours to delete")
    XCTAssertEqual(shown("youtube.com", 0, 11), .other)
    XCTAssertEqual(shown("You", 3, 0), .other)
    XCTAssertEqual(shown("you", 0, 3), .other)
    XCTAssertEqual(shown("", 0, 0), .other)
  }

  func testTargetErrorsAndDialAreRefusedBeforeBinding() {
    let backend = LiveHelperBackend(activity: nil)
    XCTAssertThrowsError(try backend.observe(view: 1, detail: "ax", crop: nil, exempt: []))
    XCTAssertThrowsError(try backend.dial(view: 1, ref: "e1", op: "begin", value: nil))
    XCTAssertThrowsError(try backend.deliver(.click(ref: "e1"), view: 1, id: String(repeating: "1", count: 32), checkDelivery: { _ in }))
    backend.abortDial(); backend.close(); backend.close()
  }

  func testShortCodeKeepsOnlyTheFirstToken() {
    XCTAssertEqual(LiveHelperBackend.shortCode(Refusal("field_changed_before_dispatch; read again")), "field_changed_before_dispatch")
    XCTAssertEqual(LiveHelperBackend.shortCode(NSError(domain: "x", code: 1)), "not_delivered")
  }

  /// Review of d4c0365a: after a click on a word read off the frame, a field that merely kept focus (the address
  /// bar, another box) must not get the text. Only the editable element of the bound window under the click does.
  func testTypingAfterAClickOnAWordNeedsTheFieldUnderTheClick() {
    let click = CGPoint(x: 400, y: 120)
    let searchBox = CGRect(x: 300, y: 100, width: 400, height: 40)
    XCTAssertTrue(LiveHelperBackend.clickedInto(click, focused: searchBox, editable: true, inWindow: true))
    // 2 pt of slack for the field's border.
    XCTAssertTrue(LiveHelperBackend.clickedInto(CGPoint(x: 299, y: 120), focused: searchBox, editable: true, inWindow: true))
    // The address bar kept focus: editable, but nowhere near the click.
    let addressBar = CGRect(x: 120, y: 10, width: 900, height: 30)
    XCTAssertFalse(LiveHelperBackend.clickedInto(click, focused: addressBar, editable: true, inWindow: true))
    // Under the click but not editable, in another window, or with no readable frame.
    XCTAssertFalse(LiveHelperBackend.clickedInto(click, focused: searchBox, editable: false, inWindow: true))
    XCTAssertFalse(LiveHelperBackend.clickedInto(click, focused: searchBox, editable: true, inWindow: false))
    XCTAssertFalse(LiveHelperBackend.clickedInto(click, focused: nil, editable: true, inWindow: true))
  }

  /// Review of a40dba3c: focus can move between the field's check and the keys (the page, a pop-up, another app).
  /// Before every batch of keys, focus must still be where this type_text was fixed to type.
  func testTheEditsReturnNeedsTheSameNativeFieldNotTheSameRef() {
    // Review of 69b7809d: refs are renamed every view, so a fresh e1 with the same label, frame and text may be a
    // different draft. Only the element the edit wrote to, in the same window, may take the Return.
    let edit = LiveHelperBackend.SubmitRecord(field: 11, windowID: 7, text: "hello",
      kind: LiveHelperBackend.FieldKind(role: "AXTextArea", subrole: "", enabled: true, editable: true,
        title: "To Amber"), selection: [5, 0])
    XCTAssertTrue(LiveHelperBackend.sameEdit(edit, field: 11, windowID: 7, same: ==))
    XCTAssertFalse(LiveHelperBackend.sameEdit(edit, field: 99, windowID: 7, same: ==))
    XCTAssertFalse(LiveHelperBackend.sameEdit(edit, field: 11, windowID: 8, same: ==))
  }

  /// Review of e3d9064b: during a 0.5 s focus wait the draft could change and focus come back, and a focused child of
  /// the field could take the Return. Now the edited element itself must hold focus at once, and the text is read
  /// last, after focus, right before the key's own final check.
  func testTheEditsReturnNeedsExactFocusNowAndTheTextReadLast() {
    let edit = LiveHelperBackend.SubmitRecord(field: 11, windowID: 7, text: "hello",
      kind: LiveHelperBackend.FieldKind(role: "AXTextArea", subrole: "", enabled: true, editable: true,
        title: "To Amber"), selection: [5, 0])
    var value: String? = "hello", focused: Int? = 11, front = true, secure = false, stop = false, inWindow = true
    var selection: [Int]? = [5, 0]
    var fieldKind: LiveHelperBackend.FieldKind? = edit.kind
    var order: [String] = [], went = 0
    func attempt() -> String? {
      order = []
      do {
        try LiveHelperBackend.returnMayGo(edit, value: { order.append("value"); return value }, selection: { selection },
          stillOpen: { if stop { throw LiveNotDelivered(code: "stopped") } },
          focused: { order.append("focus"); return focused }, frontmost: { front },
          go: { went += 1 }, same: ==, protected: { _ in secure }, inWindow: { _ in inWindow }, kind: { _ in fieldKind })
        return nil
      } catch let e as LiveNotDelivered { return e.code } catch { return "other" }
    }
    XCTAssertNil(attempt()); XCTAssertEqual(went, 1); XCTAssertEqual(order, ["focus", "focus", "value", "focus", "focus"])
    focused = nil; XCTAssertEqual(attempt(), "field_focus_changed")  // no waiting for it to come back
    focused = 12; XCTAssertEqual(attempt(), "field_focus_changed")   // a child or another control
    focused = 11; value = "other draft"; XCTAssertEqual(attempt(), "field_value_changed")
    value = "hello "; XCTAssertEqual(attempt(), "field_value_changed")
    value = nil; XCTAssertEqual(attempt(), "field_value_changed")
    value = "hello"; secure = true; XCTAssertEqual(attempt(), "field_focus_changed")
    secure = false; front = false; XCTAssertEqual(attempt(), "field_focus_changed")
    front = true; inWindow = false; XCTAssertEqual(attempt(), "field_focus_changed")  // in another window of the app
    inWindow = true; stop = true; XCTAssertEqual(attempt(), "stopped")
    // Primitive review of the 0a262acf candidate: the same element, window and text, but now a button, disabled, or
    // its role unreadable, takes no Return.
    stop = false
    for changed: LiveHelperBackend.FieldKind? in [
      .init(role: "AXButton", subrole: "", enabled: true, editable: false),
      .init(role: "AXTextArea", subrole: "", enabled: false, editable: true),
      .init(role: "AXTextArea", subrole: "", enabled: nil, editable: true),
      .init(role: "AXTextArea", subrole: "", enabled: true, editable: false),
      nil,
    ] {
      fieldKind = changed; XCTAssertEqual(attempt(), "field_changed", "\(String(describing: changed))")
    }
    // Primitive review of the ab9f59fb candidate: a field relabelled after the edit ("To Amber" became "To Blue"), or
    // whose caret moved (a select-all), takes no Return.
    fieldKind = .init(role: "AXTextArea", subrole: "", enabled: true, editable: true, title: "To Blue")
    XCTAssertEqual(attempt(), "field_changed")
    fieldKind = edit.kind
    for moved: [Int]? in [[0, 5], [4, 0], nil] {
      selection = moved; XCTAssertEqual(attempt(), "field_value_changed", "\(String(describing: moved))")
    }
    selection = [5, 0]
    XCTAssertEqual(went, 1)
    fieldKind = edit.kind; XCTAssertNil(attempt()); XCTAssertEqual(went, 2)
    // A record of something that never took text arms nothing.
    let button = LiveHelperBackend.SubmitRecord(field: 11, windowID: 7, text: "hello",
      kind: LiveHelperBackend.FieldKind(role: "AXButton", subrole: "", enabled: true, editable: false), selection: [5, 0])
    XCTAssertThrowsError(try LiveHelperBackend.returnMayGo(button, value: { "hello" }, selection: { [5, 0] }, stillOpen: {},
      focused: { 11 },
      frontmost: { true }, go: { went += 1 }, same: ==, protected: { _ in false }, inWindow: { _ in true },
      kind: { _ in button.kind }))
    XCTAssertEqual(went, 2)
    // Exact UTF-16: a precomposed é is not the same text as e + combining accent.
    XCTAssertFalse(LiveHelperBackend.stillTyped("caf\u{E9}", "cafe\u{301}"))
    XCTAssertTrue(LiveHelperBackend.stillTyped("caf\u{E9}", "caf\u{E9}"))
  }

  /// Primitive review of 9c8bb0f3: the field read "To Amber" before the act and "To Blue" after it (on the last text
  /// event, the key or the click). The record taken afterwards held "To Blue", so the Return went to the relabelled
  /// field. Only the kind from before the act is a baseline, and only while the field still reads exactly that.
  func testOnlyTheFieldAsItWasBeforeTheActIsAReturnsBaseline() {
    let amber = LiveHelperBackend.FieldKind(role: "AXTextArea", subrole: "", enabled: true, editable: true, title: "To Amber")
    XCTAssertEqual(LiveHelperBackend.keptKind(amber, now: amber), amber)
    for now: LiveHelperBackend.FieldKind? in [
      .init(role: "AXTextArea", subrole: "", enabled: true, editable: true, title: "To Blue"),
      .init(role: "AXTextArea", subrole: "", enabled: true, editable: true, title: "To Amber", description: "Blue"),
      .init(role: "AXTextArea", subrole: "", enabled: true, editable: true),
      .init(role: "AXTextField", subrole: "", enabled: true, editable: true, title: "To Amber"),
      .init(role: "AXTextArea", subrole: "AXSearchField", enabled: true, editable: true, title: "To Amber"),
      .init(role: "AXTextArea", subrole: "", enabled: nil, editable: true, title: "To Amber"),
      .init(role: "AXTextArea", subrole: "", enabled: true, editable: false, title: "To Amber"),
      nil,
    ] {
      XCTAssertNil(LiveHelperBackend.keptKind(amber, now: now), "\(String(describing: now))")
    }
    // A field that took no Return before the act never becomes one by changing during it.
    let disabled = LiveHelperBackend.FieldKind(role: "AXTextArea", subrole: "", enabled: false, editable: true, title: "To Amber")
    XCTAssertNil(LiveHelperBackend.keptKind(disabled, now: disabled))
    XCTAssertNil(LiveHelperBackend.keptKind(disabled, now: amber))
  }

  /// Primitive review of the 011479e5 candidate: the field was titled "Message" and described "To Amber" when the screen
  /// was observed; only the description changed to "To Blue" before the act, and the kind read then became the
  /// baseline. A baseline must read as the approved field did, title and description each whole.
  func testAReturnsBaselineReadsAsTheApprovedField() {
    func x(title: String?, description: String?, enabled: Bool? = true, role: String = "AXTextArea") -> LiveExact {
      LiveExact(role: role, subrole: "", label: title ?? description ?? "", value: "", enabled: enabled, title: title,
        description: description)
    }
    func k(title: String?, description: String?) -> LiveHelperBackend.FieldKind {
      .init(role: "AXTextArea", subrole: "", enabled: true, editable: true, title: title, description: description)
    }
    let approved = x(title: "Message", description: "To Amber")
    XCTAssertTrue(k(title: "Message", description: "To Amber").agrees(approved))
    XCTAssertFalse(k(title: "Message", description: "To Blue").agrees(approved))
    XCTAssertFalse(k(title: "Message", description: nil).agrees(approved))
    XCTAssertFalse(k(title: "Message ", description: "To Amber").agrees(approved))
    XCTAssertFalse(k(title: "Message", description: "To Amber").agrees(x(title: "Message", description: "To Amber", enabled: nil)))
    XCTAssertFalse(k(title: "Message", description: "To Amber").agrees(x(title: "Message", description: "To Amber",
      role: "AXTextField")))
    XCTAssertFalse(k(title: "Message", description: "To Amber").agrees(nil), "nothing approved")
  }

  /// Primitive review of the 011479e5 candidate: the bound list was renamed from "Conversation A" to "Conversation B"
  /// when the pointer moved or after the first wheel event, with its handle, role and frame unchanged, and took the
  /// rest. Its whole name must hold before every wheel event; its contents and scroll position may move.
  func testAScrollOwnerKeepsItsWholeNameBetweenWheelEvents() {
    func list(_ title: String?, description: String? = nil, value: String? = nil, enabled: Bool? = true,
      role: String = "AXList") -> LiveExact {
      LiveExact(role: role, subrole: "", label: title ?? description ?? "", value: value, enabled: enabled, title: title,
        description: description)
    }
    let bound = list("Conversation A", value: "0")
    XCTAssertTrue(LiveHelperBackend.ownerHolds(bound, now: list("Conversation A", value: "0")))
    XCTAssertTrue(LiveHelperBackend.ownerHolds(bound, now: list("Conversation A", value: "40")), "its contents move")
    XCTAssertFalse(LiveHelperBackend.ownerHolds(bound, now: list("Conversation B", value: "0")))
    XCTAssertFalse(LiveHelperBackend.ownerHolds(bound, now: list("Conversation A", description: "Archived", value: "0")))
    XCTAssertFalse(LiveHelperBackend.ownerHolds(bound, now: list("Conversation A", enabled: false)))
    XCTAssertFalse(LiveHelperBackend.ownerHolds(bound, now: list("Conversation A", enabled: nil)), "enabled stopped reading")
    XCTAssertFalse(LiveHelperBackend.ownerHolds(bound, now: list("Conversation A", role: "AXScrollArea")))
    XCTAssertFalse(LiveHelperBackend.ownerHolds(bound, now: list("Conversation A", role: "")), "role unreadable")
    XCTAssertFalse(LiveHelperBackend.ownerHolds(nil, now: bound), "nothing bound")
    XCTAssertFalse(LiveHelperBackend.ownerHolds(bound, now: nil))
  }

  /// Primitive review of 94d1cfe1: right after the last wheel event the app switched the bound list from
  /// "Conversation A" to "Conversation B" (or disabled it) and the same bar moved from 0.25 to 0.75. That sample
  /// verified the scroll. A bar sample counts only while the owner holds both before and after the read.
  func testAScrollBarSampleCountsOnlyWhileItsOwnerHolds() {
    func list(_ title: String, enabled: Bool? = true) -> LiveExact {
      LiveExact(role: "AXList", subrole: "", label: title, value: nil, enabled: enabled, title: title, description: nil)
    }
    let bound = list("Conversation A")
    func sample(_ owners: [LiveExact?], bar: Double?) -> (Double?, Int, Int) {
      var reads = 0, barReads = 0
      let v = LiveHelperBackend.ownedPosition(holds: {
        defer { reads += 1 }
        return LiveHelperBackend.ownerHolds(bound, now: owners[min(reads, owners.count - 1)])
      }, read: { barReads += 1; return bar })
      return (v, reads, barReads)
    }
    XCTAssertEqual(sample([bound, bound], bar: 0.75).0, 0.75, "the same list, moved")
    XCTAssertNil(sample([list("Conversation B")], bar: 0.75).0, "renamed before the read")
    XCTAssertEqual(sample([list("Conversation B")], bar: 0.75).2, 0, "the bar isn't read for another list")
    XCTAssertNil(sample([bound, list("Conversation B")], bar: 0.75).0, "renamed during the read")
    XCTAssertNil(sample([bound, list("Conversation A", enabled: false)], bar: 0.75).0, "disabled during the read")
    XCTAssertNil(sample([bound, nil], bar: 0.75).0, "stopped reading")
    XCTAssertNil(sample([bound, bound], bar: nil).0, "no bar reading")
    XCTAssertEqual(sample([bound, bound], bar: 0.75).1, 2, "the owner is read on both sides of the bar")
    // A renamed owner's sample is nil, and a nil sample on either side is never a scroll.
    var before = ActionView(); before.targetScroll = 0.25
    var after = ActionView(); after.targetScroll = sample([bound, list("Conversation B")], bar: 0.75).0
    XCTAssertFalse(ActionCheck.scrolled(before, after))
    after.targetScroll = sample([bound, bound], bar: 0.75).0
    XCTAssertTrue(ActionCheck.scrolled(before, after))
  }

  /// Review of ca416569: the value read can take 100 ms, and focus can move inside the app meanwhile (to another
  /// field or a password field) while the edited element still answers "hello". Focus is read again after the value
  /// and after the role check; any move, a protected element or no answer sends nothing.
  func testFocusMovingDuringTheFinalValueReadSendsNoReturn() {
    let edit = LiveHelperBackend.SubmitRecord(field: 11, windowID: 7, text: "hello",
      kind: LiveHelperBackend.FieldKind(role: "AXTextArea", subrole: "", enabled: true, editable: true,
        title: "To Amber"), selection: [5, 0])
    var reads = 0, went = 0
    func attempt(value: @escaping () -> String?, focused: @escaping (Int) -> Int?) -> String? {
      reads = 0
      do {
        try LiveHelperBackend.returnMayGo(edit, value: value, selection: { [5, 0] }, stillOpen: {},
          focused: { reads += 1; return focused(reads) }, frontmost: { true },
          go: { went += 1 }, same: ==, protected: { $0 == 13 }, inWindow: { _ in true }, kind: { _ in edit.kind })
        return nil
      } catch let e as LiveNotDelivered { return e.code } catch { return "other" }
    }
    var current: Int? = 11
    // Moved to field 12, or protected field 13, during the value read.
    for moved in [12, 13] {
      current = 11
      XCTAssertEqual(attempt(value: { current = moved; return "hello" }, focused: { _ in current }), "field_focus_changed")
    }
    // Moved to 13 after the value read, or during the role check before the last read.
    XCTAssertEqual(attempt(value: { "hello" }, focused: { $0 >= 3 ? 13 : 11 }), "field_focus_changed")
    XCTAssertEqual(attempt(value: { "hello" }, focused: { $0 >= 4 ? 13 : 11 }), "field_focus_changed")
    // Focus can't be read after the value.
    XCTAssertEqual(attempt(value: { "hello" }, focused: { $0 >= 2 ? nil : 11 }), "field_focus_changed")
    XCTAssertEqual(went, 0)
    // Unchanged: exactly one key.
    XCTAssertNil(attempt(value: { "hello" }, focused: { _ in 11 }))
    XCTAssertEqual(went, 1)
  }

  /// Primitive review of the 0a262acf candidate: the first batch's drift check reads the selection slowly, and focus
  /// moved to a password field during it. Focus is pinned again after the drift: the same element, taking text.
  func testFocusIsPinnedAgainAfterTheDriftCheck() {
    var i = 0
    func pinned(_ reads: [Int?], refuses: Set<Int> = [6], keyboard: () -> Bool = { true }) -> String? {
      i = 0
      do {
        try LiveHelperBackend.pinnedAfter(2, hasKeyboard: keyboard,
          focused: { defer { i += 1 }; return i < reads.count ? reads[i] : reads.last! },
          same: ==, refuses: { refuses.contains($0) })
        return nil
      } catch let e as LiveNotDelivered { return e.code } catch { return "other" }
    }
    XCTAssertNil(pinned([2, 2]))
    // Another app's panel has the keyboard. The field keeps its focus inside the bound app, but the keys wouldn't reach it.
    XCTAssertEqual(pinned([2, 2], keyboard: { false }), "field_focus_changed")
    // That question can be slow, so it comes before the focus reads.
    XCTAssertNil(pinned([2, 2], keyboard: { XCTAssertEqual(i, 0); return true }))
    XCTAssertEqual(i, 2)
    XCTAssertEqual(pinned([6, 6]), "field_focus_changed")  // the secure field took focus during the drift read
    XCTAssertEqual(pinned([2, 6]), "field_focus_changed")  // during the role read after it
    XCTAssertEqual(pinned([nil]), "field_focus_changed")
    XCTAssertEqual(pinned([2, 2], refuses: [2]), "field_focus_changed")  // the field stopped taking text
  }

  /// Typed text and plain keys are posted to the whole system. A panel of another app can take the keyboard while the
  /// bound app stays in front and keeps its own focus.
  func testKeysGoOutOnlyWhileTheBoundAppHasTheKeyboard() {
    typealias Route = Input.KeyRoute
    let app: pid_t = 7, page: pid_t = 8, panel: pid_t = 9
    func route(_ owner: pid_t?, focused: pid_t?) -> Route? {
      LiveHelperBackend.keyRoute(app, owner: owner, focused: { focused })
    }
    XCTAssertEqual(route(app, focused: app), Route.system)
    XCTAssertNil(route(panel, focused: app))
    XCTAssertNil(route(panel, focused: nil))
    // A web page, or a system panel in the app's own window, answers with its own process. The app names the same one.
    XCTAssertEqual(route(page, focused: page), Route.system)
    XCTAssertNil(route(panel, focused: page))
    // macOS names nobody, so the key goes to the app itself, never to whatever is listening.
    XCTAssertEqual(route(nil, focused: nil), Route.app)
    XCTAssertEqual(route(0, focused: page), Route.app)
    // The usual answer costs no second question.
    XCTAssertEqual(LiveHelperBackend.keyRoute(app, owner: app, focused: { XCTFail("not needed"); return nil }), Route.system)
  }

  /// Typing replaces what is selected, so a box says so, and one that can't be read says nothing.
  func testABoxSaysWhereItsCursorIsAndWhetherItTakesALineAsText() {
    func caret(_ role: String = "AXTextArea", _ value: String? = "Agenda", _ selection: [Int]? = [6, 0], editable: Bool = true,
      enabled: Bool? = nil, places: Int? = nil, insertable: Bool = true) -> String? {
      LiveHelperBackend.caret(role: role, state: .init(exact: LiveExact(role: role, subrole: "", label: "", value: value, enabled: enabled,
        title: nil, description: nil), selection: selection, editable: editable), places: places, insertable: { insertable })
        .map { $0.at.rawValue + ($0.lines ? " lines" : "") }
    }
    XCTAssertEqual([caret(), caret("AXTextArea", "Agenda", [0, 0]), caret("AXTextArea", "Agenda", [3, 0]), caret("AXTextArea", "", [0, 0])],
      ["end lines", "start lines", "middle lines", "end lines"])
    XCTAssertEqual([caret("AXTextArea", "Agenda", [0, 6]), caret("AXTextArea", "Agenda", [0, 3]), caret(places: 1), caret(places: 2)],
      ["all", "selection", "end lines", "selection"], "typing goes into each of several cursors")
    XCTAssertEqual(caret(insertable: false), "end", "a web page's box takes no line as text")
    XCTAssertEqual(caret("AXTextField"), "end")
    for unknown in [caret("AXTextArea", nil), caret("AXTextArea", "Agenda", nil), caret(editable: false), caret(enabled: false),
      caret("AXTextArea", "ab", [2, 5]), caret("AXTextArea", "ab", [3, 0]), caret("AXTextArea", "ab", [-1, 0]),
      caret("AXTextArea", "ab", [0, Int.max])] { XCTAssertNil(unknown) }
  }

  /// Primitive review of the 0a262acf candidate: the drift check compared the signature, whose value is cleaned and
  /// cut at 120 characters, so a draft whose end changed or whose line break moved still matched, and a value that
  /// couldn't be read counted as empty. The whole value is compared, UTF-16 unit by unit.
  func testTheDriftCheckComparesTheWholeDraft() {
    func state(_ value: String?, editable: Bool = true, selection: [Int]? = [123, 0], label: String = "Note",
      enabled: Bool? = true, description: String? = nil) -> LiveHelperBackend.FocusState {
      .init(exact: LiveExact(role: "AXTextArea", subrole: "", label: label, value: value, enabled: enabled, title: label,
        description: description), selection: selection, editable: editable)
    }
    let long = String(repeating: "a", count: 120)
    XCTAssertTrue(LiveHelperBackend.focusSame(state(long + "one"), state(long + "one")))
    XCTAssertFalse(LiveHelperBackend.focusSame(state(long + "one"), state(long + "two")))
    XCTAssertFalse(LiveHelperBackend.focusSame(state("ab\ncd"), state("abc\nd")))
    XCTAssertFalse(LiveHelperBackend.focusSame(state("caf\u{E9}"), state("cafe\u{301}")))
    XCTAssertFalse(LiveHelperBackend.focusSame(state(nil), state(nil)), "an editor whose draft can't be read")
    XCTAssertTrue(LiveHelperBackend.focusSame(state(nil, editable: false), state(nil, editable: false)))
    XCTAssertFalse(LiveHelperBackend.focusSame(state("x"), state("x", selection: [0, 0])))
    XCTAssertFalse(LiveHelperBackend.focusSame(state(""), state(nil)))
    // Primitive review of the ab9f59fb candidate: the label whole, and the enabled state as read.
    XCTAssertFalse(LiveHelperBackend.focusSame(state("x", label: long + "one"), state("x", label: long + "two")))
    XCTAssertFalse(LiveHelperBackend.focusSame(state("x", label: "a\nbc"), state("x", label: "ab\nc")))
    XCTAssertFalse(LiveHelperBackend.focusSame(state("x"), state("x", enabled: nil)), "enabled stopped reading")
    XCTAssertFalse(LiveHelperBackend.focusSame(state("x", enabled: false), state("x", enabled: false)))
    XCTAssertTrue(LiveHelperBackend.focusSame(state("x", enabled: nil), state("x", enabled: nil)))
    // Primitive review of the 011479e5 candidate: titled "Message", only the description changed.
    XCTAssertFalse(LiveHelperBackend.focusSame(state("x", label: "Message", description: "To Amber"),
      state("x", label: "Message", description: "To Blue")))
    XCTAssertFalse(LiveHelperBackend.focusSame(state("x", description: "To Amber"), state("x", description: nil)))
  }

  /// Primitive review of the ab9f59fb candidate: after the first batch of a long text, a different draft, a selection
  /// the app made, a disabled or relabelled field, or a value that stopped reading all took the rest. Before every later
  /// batch the field must hold what the batches so far left there, with the caret right after them.
  func testEveryLaterBatchNeedsWhatTheEarlierOnesLeft() {
    typealias S = LiveHelperBackend.BatchState
    func s(_ value: String?, _ selection: [Int]?, label: String = "Note", enabled: Bool? = true, role: String = "AXTextArea") -> S {
      S(exact: LiveExact(role: role, subrole: "", label: label, value: value, enabled: enabled, title: label, description: nil),
        selection: selection)
    }
    let sent = Array("12345678901234567890".utf16)
    let base = s("", [0, 0])
    XCTAssertTrue(LiveHelperBackend.batchHolds(base, s("12345678901234567890", [20, 0]), sent: sent))
    XCTAssertTrue(LiveHelperBackend.batchHolds(base, s("12345678901234567890.com", [20, 4]), sent: sent), "inline completion")
    XCTAssertFalse(LiveHelperBackend.batchHolds(base, s("another draft", [13, 0]), sent: sent))
    XCTAssertFalse(LiveHelperBackend.batchHolds(base, s("12345678901234567890", [0, 20]), sent: sent), "the app selected it all")
    XCTAssertFalse(LiveHelperBackend.batchHolds(base, s("12345678901234567890", [4, 0]), sent: sent), "caret moved")
    XCTAssertFalse(LiveHelperBackend.batchHolds(base, s("12345678901234567890", nil), sent: sent), "caret stopped reading")
    XCTAssertFalse(LiveHelperBackend.batchHolds(base, s(nil, [20, 0]), sent: sent), "value stopped reading")
    XCTAssertFalse(LiveHelperBackend.batchHolds(base, s("12345678901234567890", [20, 0], enabled: false), sent: sent))
    XCTAssertFalse(LiveHelperBackend.batchHolds(base, s("12345678901234567890", [20, 0], enabled: nil), sent: sent))
    XCTAssertFalse(LiveHelperBackend.batchHolds(base, s("12345678901234567890", [20, 0], label: "To Blue"), sent: sent))
    XCTAssertFalse(LiveHelperBackend.batchHolds(base, s("12345678901234567890", [20, 0], role: "AXButton"), sent: sent))
    XCTAssertFalse(LiveHelperBackend.batchHolds(base, s("12345678901234567890", [20, 0], role: ""), sent: sent))
    // Typed into the middle, over a selection: the text before and after it is kept exactly.
    let middle = s("Dear Sam, bye", [5, 3])
    XCTAssertTrue(LiveHelperBackend.batchHolds(middle, s("Dear Alex, bye", [9, 0]), sent: Array("Alex".utf16)))
    XCTAssertFalse(LiveHelperBackend.batchHolds(middle, s("Dear Alex, hi", [9, 0]), sent: Array("Alex".utf16)))
    // No caret known: only the same text with the batches added at the end.
    let blind = s("Hi ", nil)
    XCTAssertTrue(LiveHelperBackend.batchHolds(blind, s("Hi there", nil), sent: Array("there".utf16)))
    XCTAssertFalse(LiveHelperBackend.batchHolds(blind, s("thereHi ", nil), sent: Array("there".utf16)))
    XCTAssertFalse(LiveHelperBackend.batchHolds(blind, s("Hi there", [0, 8]), sent: Array("there".utf16)))
    // Never readable: only the field's kind is checked.
    XCTAssertTrue(LiveHelperBackend.batchHolds(s(nil, nil), s(nil, nil), sent: sent))
    XCTAssertFalse(LiveHelperBackend.batchHolds(s(nil, nil), s(nil, nil, enabled: false), sent: sent))
  }

  func testKeysGoOnlyWhereTheFieldWasFixed() {
    typealias Target = LiveHelperBackend.KeyTarget<Int>
    // 10 is the named search box and 11 the text field inside it; 20 is the address bar; 30 is a password field.
    func go(_ target: Target, _ focused: Int?, front: Bool = true) -> Target? {
      LiveHelperBackend.keysMayGo(to: target, focused: focused, frontmost: front, same: { $0 == $1 },
        within: { $0 == $1 || ($0 == 11 && $1 == 10) }, protected: { $0 == 30 })
    }
    // The named box, or the field inside it, took focus: the first keys pin exactly that element.
    XCTAssertEqual(go(.named(10), 11)?.element, 11)
    XCTAssertEqual(go(.named(10), 10)?.element, 10)
    XCTAssertNil(go(.named(10), nil)?.element, "focus not seen yet")
    XCTAssertEqual(go(.field(11), 11)?.element, 11)
    // Focus went to the address bar, a password field or nowhere, or the app went behind: nothing more is typed.
    XCTAssertNil(go(.named(10), 20))
    XCTAssertNil(go(.field(11), 20))
    XCTAssertNil(go(.field(11), 10), "exactly the element pinned, not the box around it")
    XCTAssertNil(go(.field(11), nil))
    XCTAssertNil(go(.field(11), 11, front: false))
    XCTAssertNil(go(.field(30), 30), "never a password field")
    // Typing at the cursor is `.field` of the element focused when the screen was observed (primitive review of the
    // 9b2760b5 candidate): focus elsewhere, or focus the app doesn't report, takes no keys.
    XCTAssertEqual(go(.field(20), 20)?.element, 20)
    XCTAssertNil(go(.field(20), 8))
    XCTAssertNil(go(.field(20), nil))
  }

  /// Primitive review of the 9b2760b5 candidate: focus moved to a password field while a batch's role check ran,
  /// and the batch went there. Focus is read again after the checks; a move, or focus the app doesn't report, sends
  /// nothing.
  func testFocusMovingDuringTheRoleCheckSendsNoBatch() {
    var focus: Int? = 11, sent = 0, clock = 0.0
    func run(protected: @escaping (Int) -> Bool) -> String? {
      clock = 0
      do {
        _ = try LiveHelperBackend.awaitKeys(LiveHelperBackend.KeyTarget<Int>.field(11), wait: 0.2, stillOpen: {},
          focused: { focus }, frontmost: { true }, go: { _ in sent += 1 }, same: ==, within: ==, protected: protected,
          now: { clock }, sleep: { clock += $0 })
        return nil
      } catch let e as LiveNotDelivered { return e.code } catch { return "other" }
    }
    XCTAssertEqual(run(protected: { _ in focus = 6; return false }), "field_focus_changed")
    focus = nil
    XCTAssertEqual(run(protected: { _ in false }), "field_focus_changed")
    XCTAssertEqual(sent, 0)
    focus = 11
    XCTAssertNil(run(protected: { _ in false }))
    XCTAssertEqual(sent, 1)
  }

  /// Review of 5a770b59: reading focus and the front app can each take a busy app's whole AX timeout. Stop, a
  /// takeover or another app coming forward in that time must still stop the key: what the reads approved goes out
  /// only if the last check, right before the key, still passes.
  func testNoKeyGoesOutAfterStopOrAnAppSwitchDuringTheFieldCheck() {
    typealias Target = LiveHelperBackend.KeyTarget<Int>
    var stopped = false, front = true, sent = 0, clock = 0.0, naps = 0
    func reset() { stopped = false; front = true; sent = 0; clock = 0; naps = 0 }
    func open() throws { if stopped { throw LiveNotDelivered(code: "fence_closed") } }
    func run(_ target: Target, focused: () -> Int?, frontmost: (() -> Bool)? = nil) throws -> Target {
      try LiveHelperBackend.awaitKeys(target, wait: 0.5, stillOpen: open, focused: focused,
        frontmost: { frontmost?() ?? front },
        go: { _ in try LiveHelperBackend.lastCheck(.foreground, stillOpen: open, targetInFront: { front }); sent += 1 },
        same: { $0 == $1 }, within: { $0 == $1 }, protected: { _ in false },
        now: { clock }, sleep: { clock += $0; naps += 1 })
    }
    func code(_ error: Error) -> String? { (error as? LiveNotDelivered)?.code }

    // Nothing stops: the key may go, and the last check ran once.
    reset()
    XCTAssertEqual(try run(.named(10), focused: { 10 }).element, 10)
    XCTAssertEqual(sent, 1)
    // Stop lands while focus is read.
    reset()
    XCTAssertThrowsError(try run(.field(11), focused: { stopped = true; return 11 })) { XCTAssertEqual(code($0), "fence_closed") }
    XCTAssertEqual(sent, 0)
    // Another app comes forward while focus is read: the front app is read after focus.
    reset()
    XCTAssertThrowsError(try run(.field(11), focused: { front = false; return 11 })) {
      XCTAssertEqual(code($0), "field_focus_changed")
    }
    XCTAssertEqual(sent, 0)
    // Another app comes forward between the front-app read and the key.
    reset()
    XCTAssertThrowsError(try run(.field(11), focused: { 11 }, frontmost: { defer { front = false }; return front })) {
      XCTAssertEqual(code($0), "target_changed")
    }
    XCTAssertEqual(sent, 0)
    // Stop while waiting for focus to land ends the wait on the next pass, not at the deadline.
    reset()
    var reads = 0
    XCTAssertThrowsError(try run(.named(10), focused: {
      reads += 1
      if reads == 1 { stopped = true }
      return reads >= 3 ? 10 : 20
    })) { XCTAssertEqual(code($0), "fence_closed") }
    XCTAssertEqual(naps, 1)
    XCTAssertEqual(sent, 0)
  }

  /// Review of 5a770b59: Stop between two batches of keys came back as "nothing sent". Once a key, click or text write
  /// may have gone out, whatever is thrown is uncertain; before that it is a clean refusal.
  func testStopAfterABatchWentOutIsUncertainNeverNothingSent() {
    var stopped = false, sent = false, typed = [String]()
    func open() throws { if stopped { throw LiveNotDelivered(code: "fence_closed") } }
    do {
      // As `typeText` does right before each batch `Input.type` posts.
      for batch in ["the quick brown ", "fox jumps over"] {
        _ = try LiveHelperBackend.awaitKeys(LiveHelperBackend.KeyTarget<Int>.field(11), wait: 0.2, stillOpen: open,
          focused: { 11 }, frontmost: { true }, go: { _ in try open(); sent = true },
          same: { $0 == $1 }, within: { $0 == $1 }, protected: { _ in false }, now: { 0 }, sleep: { _ in })
        typed.append(batch)
        stopped = true  // Stop, right after the first batch went out
      }
      XCTFail("Stop must end the typing")
    } catch {
      XCTAssertEqual(typed, ["the quick brown "])
      let settled = LiveHelperBackend.settled(error, sent: sent, acting: true)
      XCTAssertFalse(settled is LiveNotDelivered, "a batch went out")
      XCTAssertEqual((settled as? Refusal)?.code, "fence_closed; delivery_uncertain")
    }
    // The same Stop before anything went out is a clean refusal.
    XCTAssertEqual((LiveHelperBackend.settled(LiveNotDelivered(code: "fence_closed"), sent: false, acting: true)
      as? LiveNotDelivered)?.code, "fence_closed")
    // Before the act phase with nothing sent, any refusal is clean; a focusing click that went out makes it uncertain.
    XCTAssertEqual((LiveHelperBackend.settled(Refusal("moved"), sent: false, acting: false) as? LiveNotDelivered)?.code, "moved")
    XCTAssertTrue(LiveHelperBackend.settled(Refusal("not_a_text_field"), sent: true, acting: false) is Refusal)
    // In the act phase, only the codes proven to come before posting are clean (the caller turns those into
    // LiveNotDelivered); anything else stays uncertain.
    XCTAssertTrue(LiveHelperBackend.settled(Refusal("cancelled_or_stopped"), sent: false, acting: true) is Refusal)
  }

  func testScrollOwnerIsTheNearestContainerNotJustAnyAncestor() throws {
    // A wheel over a text row belongs to the list containing it. A nested
    // list or an interactive child could consume the wheel itself.
    for role in ["AXScrollArea", "AXList", "AXTable", "AXOutline"] {
      var roles = [0: "AXStaticText", 1: "AXRow", 2: role, 3: role]
      func check(_ hit: Int?) throws {
        try LiveHelperBackend.checkScrollOwner(2, expectedRole: role, hit: hit,
          role: { roles[$0] }, parent: { $0 + 1 }, same: ==, checkOpen: {})
      }
      try check(2)
      try check(0)
      XCTAssertThrowsError(try check(nil))
      XCTAssertThrowsError(try check(3))
      for blocker in ["AXScrollArea", "AXList", "AXTable", "AXOutline", "AXScrollBar", "AXTextArea",
                      "AXButton", "AXSlider", "AXSecureTextField", "AXWebArea", "AXWindow", ""] {
        roles[1] = blocker
        // The text directly inside a scroll area is its document: the area scrolls it.
        if blocker == "AXTextArea", role == "AXScrollArea" { XCTAssertNoThrow(try check(0)); XCTAssertNoThrow(try check(1)) }
        else { XCTAssertThrowsError(try check(0), blocker) }
      }
      roles[1] = nil
      XCTAssertThrowsError(try check(0))
      roles[2] = "AXGroup"
      XCTAssertThrowsError(try check(2))
    }
  }

  /// Live on 2026-12-22: TextEdit's text sits directly inside its scroll area, and the note never scrolled.
  func testADocumentScrollsWithItsOwnScrollAreaAndAnEditorInsideAPageDoesNot() {
    func holds(_ roles: [String], container: Bool = true) -> Bool {   // from the element under the pointer up to the owner
      LiveHelperBackend.wheelOwnerHolds(owner: roles.count - 1, ownerRole: roles.last!, container: container, hit: 0,
        role: { roles[$0] }, parent: { $0 + 1 < roles.count ? $0 + 1 : nil }, same: ==)
    }
    XCTAssertTrue(holds(["AXTextArea", "AXScrollArea"]))
    XCTAssertTrue(holds(["AXStaticText", "AXTextArea", "AXScrollArea"]))
    for nested in [["AXTextArea", "AXGroup", "AXScrollArea"], ["AXTextArea", "AXWebArea", "AXScrollArea"],
      ["AXTextArea", "AXScrollArea", "AXScrollArea"], ["AXTextArea", "AXList"], ["AXTextArea", "AXTextArea", "AXScrollArea"],
      ["AXSecureTextField", "AXScrollArea"], ["AXList", "AXScrollArea"]] {
      XCTAssertFalse(holds(nested), "\(nested)")
    }
    XCTAssertFalse(holds(["AXTextArea", "AXScrollArea"], container: false), "not on the path that was approved")
  }

  func testScrollStopsOnChangedOwnerOrTakeoverBetweenWheelEvents() throws {
    var owner = 1, stopped = false, wheels = 0
    func open() throws { if stopped { throw LiveNotDelivered(code: "fence_closed") } }
    func wheel(stopDuringRead: Bool = false) throws {
      try LiveHelperBackend.checkScrollOwner(1, expectedRole: "AXList", hit: 0,
        role: { node in
          if node == 0 { return "AXCell" }
          if stopDuringRead { stopped = true }
          return "AXList"
        }, parent: { _ in owner }, same: ==, checkOpen: open)
      wheels += 1
    }
    owner = 2
    XCTAssertThrowsError(try wheel())
    XCTAssertEqual(wheels, 0)
    owner = 1
    try wheel()
    owner = 2
    XCTAssertThrowsError(try wheel())
    owner = 1
    XCTAssertThrowsError(try wheel(stopDuringRead: true)) { XCTAssertEqual(($0 as? LiveNotDelivered)?.code, "fence_closed") }
    XCTAssertEqual(wheels, 1)
  }

  func testBrokenScrollParentChainIsBounded() {
    var reads = 0
    XCTAssertThrowsError(try LiveHelperBackend.checkScrollOwner(1, expectedRole: "AXList", hit: 0,
      role: { _ in reads += 1; return "AXGroup" }, parent: { $0 }, same: ==, checkOpen: {}))
    XCTAssertEqual(reads, 8)
  }

  /// Review of 86083a27: `goingOut` read the front app after its last Stop check, so a Stop landing during that read
  /// let the input through. Nothing goes out unless Stop is checked again after the front read.
  func testAStopDuringTheFrontAppReadStillStopsTheInput() {
    var stopped = false, opens = 0, frontReads = 0
    func reset() { stopped = false; opens = 0; frontReads = 0 }
    func open() throws { opens += 1; if stopped { throw LiveNotDelivered(code: "fence_closed") } }
    func code(_ error: Error) -> String? { (error as? LiveNotDelivered)?.code }

    // Stop lands while the front app is read.
    reset()
    XCTAssertThrowsError(try LiveHelperBackend.lastCheck(.foreground, stillOpen: open,
      targetInFront: { frontReads += 1; stopped = true; return true })) { XCTAssertEqual(code($0), "fence_closed") }
    XCTAssertEqual(frontReads, 1)
    // Another app in front.
    reset()
    XCTAssertThrowsError(try LiveHelperBackend.lastCheck(.foreground, stillOpen: open,
      targetInFront: { frontReads += 1; return false })) { XCTAssertEqual(code($0), "target_changed") }
    // Nothing stops: Stop is checked on both sides of the one front read.
    reset()
    XCTAssertNoThrow(try LiveHelperBackend.lastCheck(.foreground, stillOpen: open, targetInFront: { frontReads += 1; return true }))
    XCTAssertEqual(opens, 2)
    XCTAssertEqual(frontReads, 1)
    // Background input goes to the process, not to the front app: the front app isn't read, Stop still is, twice.
    reset()
    XCTAssertNoThrow(try LiveHelperBackend.lastCheck(.background, stillOpen: open, targetInFront: { frontReads += 1; return false }))
    XCTAssertEqual(frontReads, 0)
    XCTAssertEqual(opens, 2)
    stopped = true
    XCTAssertThrowsError(try LiveHelperBackend.lastCheck(.background, stillOpen: open, targetInFront: { true })) {
      XCTAssertEqual(code($0), "fence_closed")
    }
  }

  func testPassivePreparationOnlyChargesAnAttemptedDispatch() {
    for cause in ["foreground_keyboard_busy","background_keyboard_auth_unavailable","field_focus_changed","fence_closed"] {
      XCTAssertTrue(LiveHelperBackend.settled(Refusal(cause),sent:false,acting:true,passive:true) is LiveNotDelivered)
      XCTAssertTrue(LiveHelperBackend.settled(Refusal(cause),sent:true,acting:true,passive:true) is Refusal)
      XCTAssertTrue(LiveHelperBackend.settled(Refusal(cause),sent:false,acting:true) is Refusal)
    }
  }

  func testExposedPlayerNeverRestoresFocusOrChargesAnInterruptedPointerEvent() throws {
    var focusWrites = 0, reads = 0, sent = 0, stopped = false
    func focus(_ exposed: Bool, _ holds: Bool) throws {
      try LiveHelperBackend.focusForAction(passive:exposed,
        holds:{ reads += 1; return holds },focus:{ focusWrites += 1 })
    }
    XCTAssertThrowsError(try focus(true,false))
    try focus(true,true)
    XCTAssertEqual(focusWrites,0)
    XCTAssertEqual(reads,2)
    try focus(false,false)
    XCTAssertEqual(focusWrites,1)
    XCTAssertEqual(reads,2)
    func pointer(_ idle: Bool, stopDuringSample: Bool) throws {
      try Input.commitPointer(idle:{ stopped = stopDuringSample; return idle },
        finalCheck:{ if stopped { throw LiveNotDelivered(code:"fence_closed") } },
        willSend:{ sent += 1 })
    }
    XCTAssertThrowsError(try pointer(false,stopDuringSample:false))
    XCTAssertThrowsError(try pointer(true,stopDuringSample:true))
    XCTAssertEqual(sent,0)
    try pointer(true,stopDuringSample:false)
    XCTAssertEqual(sent,1)
    // The reveal was delivered but neither a clean refusal on the first check
    // nor a Stop during the final read can spend the second effect.
    XCTAssertThrowsError(try pointer(false,stopDuringSample:false))
    XCTAssertThrowsError(try pointer(true,stopDuringSample:true))
    XCTAssertEqual(sent,1)
    try pointer(true,stopDuringSample:false)
    XCTAssertEqual(sent,2)
  }

  func testStationaryPlayerPressNeedsTheExposedPointAndBothInputLayersIdle() {
    let point = CGPoint(x:45.5,y:50)
    func ready(_ sample:CGPoint?, flags: (CGEventSourceStateID) -> CGEventFlags = { _ in [] },
      down:(CGEventSourceStateID,CGMouseButton)->Bool = { _,_ in false }) -> Bool {
      Input.idlePointer(point,location:{ sample },flags:flags,down:down)
    }
    XCTAssertTrue(ready(point))
    XCTAssertTrue(ready(CGPoint(x:46,y:50)))
    XCTAssertFalse(ready(CGPoint(x:46.1,y:50)))
    XCTAssertFalse(ready(nil))
    for source in [CGEventSourceStateID.hidSystemState,.combinedSessionState] {
      for key in [CGEventFlags.maskCommand,.maskControl,.maskShift,.maskAlternate,.maskSecondaryFn] {
        XCTAssertFalse(ready(point,flags:{ $0 == source ? key : [] }))
      }
      for button in [CGMouseButton.left,.right,.center] {
        XCTAssertFalse(ready(point,down:{ $0 == source && $1 == button }))
      }
    }
  }

  /// Review of 86083a27: a click made its last check before moving the pointer, then pressed 20 ms later. A press
  /// with the real pointer goes to whatever is under it, so another app coming forward in between took the click.
  /// The last check now runs right before every press, and nothing runs between a press and its release.
  func testNoClickGoesToAnAppThatCameForwardAfterThePointerMoved() {
    var front = true, stopped = false, events = [String]()
    func reset() { front = true; stopped = false; events = [] }
    func open() throws { if stopped { throw LiveNotDelivered(code: "fence_closed") } }
    func code(_ error: Error) -> String? { (error as? LiveNotDelivered)?.code }
    // `beforePress` as `deliver` passes it: `goingOut`'s check.
    func click(count: Int = 1, during pause: (Double) -> Void) throws {
      try Input.pointerClick(count: count,
        move: { events.append("move") },
        beforePress: {
          try LiveHelperBackend.lastCheck(.foreground, stillOpen: open, targetInFront: { front })
          events.append("checked")
        },
        press: { events.append("down\($0)") },
        release: { events.append("up\($0)") },
        pause: { events.append("pause"); pause($0) })
    }

    // Nothing changes: the check comes after the pointer settles, right before the press.
    reset()
    XCTAssertNoThrow(try click(during: { _ in }))
    XCTAssertEqual(events, ["move", "pause", "checked", "down1", "pause", "up1"])
    // Another app comes forward while the pointer settles: no press.
    reset()
    XCTAssertThrowsError(try click(during: { if $0 == 0.02 { front = false } })) { XCTAssertEqual(code($0), "target_changed") }
    XCTAssertEqual(events, ["move", "pause"])
    // Stop while the pointer settles: no press.
    reset()
    XCTAssertThrowsError(try click(during: { if $0 == 0.02 { stopped = true } })) { XCTAssertEqual(code($0), "fence_closed") }
    XCTAssertEqual(events, ["move", "pause"])
    // A double click: another app coming forward between the clicks stops the second press; the first was released.
    reset()
    XCTAssertThrowsError(try click(count: 2, during: { if $0 == 0.06 { front = false } })) {
      XCTAssertEqual(code($0), "target_changed")
    }
    XCTAssertEqual(events, ["move", "pause", "checked", "down1", "pause", "up1", "pause"])
    // Stop between a press and its release: the button is still released, never left held down.
    reset()
    XCTAssertNoThrow(try click(during: { if $0 == 0.03 { stopped = true } }))
    XCTAssertEqual(events, ["move", "pause", "checked", "down1", "pause", "up1"])
  }

  /// A toy accessibility tree for the primitive proofs: id -> (role, parent).
  private let tree: [Int: (String, Int?)] = [
    1: ("AXWindow", nil), 2: ("AXScrollArea", 1), 3: ("AXList", 2), 4: ("AXButton", 3), 5: ("AXStaticText", 4),
    6: ("AXButton", 4), 7: ("AXScrollArea", 1), 8: ("AXList", 7), 9: ("AXStaticText", 8), 10: ("AXTextArea", 3),
    11: ("AXStaticText", 3), 12: ("AXList", 3), 13: ("AXStaticText", 12),
  ]
  private func role(_ e: Int) -> String? { tree[e]?.0 }
  private func parent(_ e: Int) -> Int? { tree[e]?.1 }

  /// SwiftUI reports .failure for the absent AXSubrole of the list, its area and its button.
  private func nativeControl(_ id: Int, status: AXError = .failure, writable: Bool = false,
    textStatus: AXError = .success, web: Bool = false) -> LiveExact {
    let kind = role(id) ?? ""
    let subrole = LiveProjector.decodeSubrole(status: status, value: nil, role: kind) {
      LiveHelperBackend.nativeAncestors(id, window: 1, role: { web ? "AXWebArea" : self.role($0) },
        parent: parent, same: ==) && LiveHelperBackend.selectedTextReadOnly(textStatus, writable: writable)
    }
    return LiveHelperBackend.buildLiveRead(readRole: kind, subrole: subrole, enabledRead: true,
      readTitle: { "Items" }, readDescription: { nil }, readPlaceholder: { nil }, readValue: { nil }).exact
  }

  func testStandaloneKeyKeepsFocusOnANativeControlWithNoSubrole() {
    typealias State = LiveHelperBackend.FocusState
    for id in [3, 4] {
      let observed = State(exact: nativeControl(id), selection: nil, editable: false)
      func refusal(_ now: LiveExact, move: Bool = false) -> String? {
        var focus = id
        return LiveHelperBackend.standaloneReturnRefusal(observed: id, focused: { focus }, same: ==,
          protected: { _ in !now.subroleReadable || Policy.protectedRole(now.role, now.subrole) },
          inWindow: { _ in true }, unchanged: { _ in
            if move { focus = 10 }
            return LiveHelperBackend.focusSame(observed, State(exact: now, selection: nil, editable: false))
          })
      }
      XCTAssertNil(refusal(nativeControl(id)))
      XCTAssertEqual(refusal(nativeControl(id), move: true), "field_focus_changed")
      XCTAssertEqual(refusal(nativeControl(id, status: .cannotComplete)), "protected_field")
      XCTAssertEqual(refusal(nativeControl(id, writable: true)), "protected_field")
      XCTAssertEqual(refusal(nativeControl(id, textStatus: .cannotComplete)), "protected_field")
      XCTAssertEqual(refusal(nativeControl(id, web: true)), "protected_field")
      XCTAssertEqual(refusal(nativeControl(10)), "protected_field")
    }
  }

  func testNativeListAndItsAreaKeepTheirIdentityWithoutSubroles() throws {
    let list = nativeControl(3)
    let recorded = LiveArea<Int>.outside.below(role: role(2), handle: 2) { nativeControl(2) }
    let bound = try LiveHelperBackend.bindArea(recorded: recorded, owner: 3, top: 1,
      role: role, parent: parent, read: { self.nativeControl($0) }, same: ==)
    func holds(_ owner: LiveExact, _ area: LiveExact, handle: Int = 2) -> Bool {
      LiveHelperBackend.ownerHolds(list, now: owner) && LiveHelperBackend.areaHolds(bound: bound,
        now: (handle, true), read: { _ in area }, same: ==)
    }
    XCTAssertTrue(holds(nativeControl(3), nativeControl(2, textStatus: .attributeUnsupported)))
    XCTAssertFalse(holds(nativeControl(3, web: true), nativeControl(2)))
    XCTAssertFalse(holds(nativeControl(3, writable: true), nativeControl(2)))
    XCTAssertFalse(holds(nativeControl(3), nativeControl(2, status: .cannotComplete)))
    XCTAssertFalse(holds(nativeControl(3), nativeControl(7), handle: 7))
  }

  /// Primitive review of c83f2a78: at mouse-down the approved control, or a passive part of it, is under the pointer.
  func testPressLandsOnlyOnTheApprovedControlOrItsPassiveParts() {
    let lands = { (target: Int, hit: Int?) in
      LiveHelperBackend.pressLandsOn(target, hit: hit, role: self.role, parent: self.parent, same: ==)
    }
    XCTAssertTrue(lands(4, 4))
    XCTAssertTrue(lands(4, 5))      // its own label
    XCTAssertFalse(lands(4, 6))     // a button nested in it
    XCTAssertFalse(lands(4, 9))     // another list's text, after a swap
    XCTAssertFalse(lands(4, nil))
    // Primitive review of 0a262acf: a part over the button whose role can't be read (99) could be any control.
    let unknown = LiveHelperBackend.pressLandsOn(4, hit: 99, role: { $0 == 99 ? nil : self.role($0) },
      parent: { $0 == 99 ? 4 : self.parent($0) }, same: ==)
    XCTAssertFalse(unknown)
  }

  /// Primitive review of the ab9f59fb candidate: at mouse-down and before any input the target is compared whole with
  /// what was approved, never the signature's cleaned first 120 characters, and an enabled state that stopped reading
  /// is not enabled.
  func testATargetHoldsOnlyIfItReadsExactlyAsApproved() {
    func x(_ label: String, role: String = "AXButton", subrole: String = "", value: String? = nil, enabled: Bool? = true) -> LiveExact {
      LiveExact(role: role, subrole: subrole, label: label, value: value, enabled: enabled, title: label, description: nil)
    }
    let long = String(repeating: "a", count: 120)
    XCTAssertTrue(LiveHelperBackend.exactHolds(x("Send"), x("Send")))
    XCTAssertFalse(LiveHelperBackend.exactHolds(x("Send"), x("Delete")))
    XCTAssertFalse(LiveHelperBackend.exactHolds(x(long + "one"), x(long + "two")), "past the first 120")
    XCTAssertFalse(LiveHelperBackend.exactHolds(x("ab\nc"), x("a\nbc")), "a line break moved")
    XCTAssertFalse(LiveHelperBackend.exactHolds(x("Send"), x("Send", enabled: false)))
    XCTAssertFalse(LiveHelperBackend.exactHolds(x("Send"), x("Send", enabled: nil)), "enabled stopped reading")
    XCTAssertFalse(LiveHelperBackend.exactHolds(x("Send", enabled: false), x("Send", enabled: false)))
    XCTAssertTrue(LiveHelperBackend.exactHolds(x("Send", enabled: nil), x("Send", enabled: nil)), "never read: unsupported")
    XCTAssertFalse(LiveHelperBackend.exactHolds(x("Send"), x("Send", role: "AXTextField")))
    XCTAssertFalse(LiveHelperBackend.exactHolds(x("Send"), x("Send", role: "")))
    XCTAssertFalse(LiveHelperBackend.exactHolds(nil, x("Send")))
    XCTAssertFalse(LiveHelperBackend.exactHolds(x("Note", role: "AXTextArea", value: long + "one"),
      x("Note", role: "AXTextArea", value: long + "two")))
    // A secure field's value is never kept, so it can't be compared or published.
    XCTAssertNil(x("pw", role: "AXSecureTextField", value: "hunter2").value)
    XCTAssertNil(x("pw", role: "AXTextField", subrole: "AXSecureTextField", value: "hunter2").value)
  }

  private func area(_ title: String, enabled: Bool? = true, role: String = "AXScrollArea") -> LiveExact {
    LiveExact(role: role, subrole: "", label: title, value: nil, enabled: enabled, title: title, description: nil)
  }

  /// Primitive review of fdd8a5af: the named list "Messages" (3) sits in scroll area 2, titled "Conversation A", which
  /// takes its wheel events and owns its bar. The list held while the area was renamed, disabled or swapped for area 7,
  /// and the wheel events and the proof carried on. The area is bound with the list and must hold too.
  func testAListsScrollAreaIsBoundWithIt() {
    let boundA = LiveArea<Int>.area(2, area("Conversation A"))
    func holds(_ bound: LiveArea<Int>, now: LiveExact?, parentOf3: Int? = 2, roleOf: [Int: String?] = [:]) -> Bool {
      // 20 is an element between the list and area 2 whose role the tree doesn't give.
      let parentNow = { (e: Int) -> Int? in e == 3 ? parentOf3 : (e == 20 ? 2 : self.parent(e)) }
      let roleNow = { (e: Int) -> String? in roleOf[e] ?? self.role(e) }
      return LiveHelperBackend.areaHolds(bound: bound,
        now: LiveHelperBackend.areaAbove(3, top: 1, role: roleNow, parent: parentNow, same: ==), read: { _ in now }, same: ==)
    }
    XCTAssertTrue(holds(boundA, now: area("Conversation A")))
    XCTAssertFalse(holds(boundA, now: area("Conversation B")), "renamed")
    XCTAssertFalse(holds(boundA, now: area("Conversation A", enabled: false)), "disabled")
    XCTAssertFalse(holds(boundA, now: area("Conversation A", enabled: nil)), "enabled stopped reading")
    XCTAssertFalse(holds(boundA, now: area("Conversation A", role: "")), "role unreadable")
    XCTAssertFalse(holds(boundA, now: nil))
    XCTAssertFalse(holds(boundA, now: area("Conversation A"), parentOf3: 7), "the list moved to another area")
    XCTAssertFalse(holds(boundA, now: area("Conversation A"), parentOf3: 1), "the list left its area")
    XCTAssertFalse(holds(boundA, now: area("Conversation A"), parentOf3: nil), "the list has no parent")
    // A list recorded in no area stays in none; one recorded as unknown never scrolls.
    XCTAssertTrue(holds(.outside, now: nil, parentOf3: 1), "a list in no area stays in none")
    XCTAssertFalse(holds(.outside, now: area("Conversation A")), "a list recorded in no area now sits in one")
    XCTAssertFalse(holds(.unknown, now: area("Conversation A")))
    XCTAssertFalse(holds(.unknown, now: nil, parentOf3: 1))
    // Every role on the way up must read: an element whose role doesn't could be the nearer area.
    XCTAssertFalse(holds(.outside, now: nil, parentOf3: 1, roleOf: [1: ""]), "the window's role didn't read")
    XCTAssertFalse(holds(boundA, now: area("Conversation A"), parentOf3: 20), "an element between the list and its area didn't read")
    XCTAssertTrue(holds(boundA, now: area("Conversation A"), parentOf3: 20, roleOf: [20: "AXGroup"]), "that element reads")
  }

  /// Primitive review of 6359e2bc: the view read the list "Messages" (3) in area 2, "Conversation A". Between the look
  /// and the scroll it moved to area 7 ("Conversation B"), shown before or new, with or without a bar, or out of any
  /// area. Aiming bound the area it found then, so all three wheel events reached B and B's bar verified them. The
  /// binding is the recorded one: every one of these refuses before the pointer moves.
  func testAListsAreaIsTheOneTheViewRecorded() {
    func bind(_ recorded: LiveArea<Int>?, parentOf3: Int? = 2, read: [Int: LiveExact] = [:]) -> String? {
      let reads: [Int: LiveExact] = [2: area("Conversation A"), 7: area("Conversation B")].merging(read) { $1 }
      do {
        _ = try LiveHelperBackend.bindArea(recorded: recorded, owner: 3, top: 1, role: self.role,
          parent: { e in e == 3 ? parentOf3 : self.parent(e) }, read: { reads[$0] }, same: ==)
        return nil
      } catch let e as LiveNotDelivered { return e.code } catch { return "\(error)" }
    }
    let recordedA = LiveArea<Int>.area(2, area("Conversation A"))
    XCTAssertNil(bind(recordedA), "unchanged")
    XCTAssertEqual(bind(recordedA, parentOf3: 7), "target_changed", "moved to B, shown or new, with or without a bar")
    XCTAssertEqual(bind(recordedA, parentOf3: 1), "target_changed", "moved out of any area")
    XCTAssertEqual(bind(recordedA, read: [2: area("Conversation B")]), "target_changed", "A renamed in place")
    XCTAssertEqual(bind(recordedA, read: [2: area("Conversation A", enabled: false)]), "disabled")
    XCTAssertEqual(bind(recordedA, read: [2: area("Conversation A", role: "")]), "scroll_owner_unknown")
    XCTAssertEqual(bind(.unknown), "scroll_owner_unknown", "the view couldn't tell")
    XCTAssertEqual(bind(nil), "scroll_owner_unknown", "nothing recorded (a line of text read off the frame)")
    XCTAssertNil(bind(.outside, parentOf3: 1), "recorded in no area, still in none")
    XCTAssertEqual(bind(.outside), "target_changed", "recorded in no area, now in A")
  }

  /// Primitive review of fdd8a5af, the five cases as wheel events: a three-step scroll of the list "Messages" in area 2
  /// ("Conversation A"). The guard runs before the pointer moves and before every wheel event (`aimWheel`), and the
  /// proof's bar sample is read only while it holds on both sides (`boundPosition`).
  func testAChangedAreaStopsTheWheelAndItsProof() {
    struct World { var title = "Conversation A"; var enabled: Bool? = true; var parentOf3: Int? = 2; var bar = 0.25 }
    let list = LiveExact(role: "AXList", subrole: "", label: "Messages", value: nil, enabled: true, title: "Messages",
      description: nil)
    func run(_ change: (Int, inout World) -> Void) -> (posts: Int, sample: Double?) {
      runFrom(.area(2, area("Conversation A")), World(), change)
    }
    // `posts` counts every wheel event that went out, wherever the list then sat.
    func runFrom(_ boundArea: LiveArea<Int>, _ start: World, _ change: (Int, inout World) -> Void) -> (posts: Int, sample: Double?) {
      var world = start
      let guardHolds = { () -> Bool in
        LiveHelperBackend.ownerHolds(list, now: list) && LiveHelperBackend.areaHolds(bound: boundArea,
          now: LiveHelperBackend.areaAbove(3, top: 1, role: self.role,
            parent: { e in e == 3 ? world.parentOf3 : self.parent(e) }, same: ==),
          read: { e in e == 2 ? self.area(world.title, enabled: world.enabled) : self.area("Other") }, same: ==)
      }
      // Call 0 is before the pointer moves; the change hook runs after each call and after each post.
      var posts = 0
      for call in 0...3 {
        guard guardHolds() else { break }
        change(call * 2, &world)
        if call == 0 { continue }
        guard guardHolds() else { break }
        posts += 1
        change(call * 2 + 1, &world)
      }
      let sample = LiveHelperBackend.ownedPosition(holds: guardHolds, read: { world.bar })
      return (posts, sample)
    }
    // During the pointer's move (after call 0): no wheel event.
    XCTAssertEqual(run { at, w in if at == 0 { w.title = "Conversation B" } }.posts, 0)
    // After the first wheel event: renamed, disabled, or the list moved to area 7. Stop after one.
    XCTAssertEqual(run { at, w in if at == 3 { w.title = "Conversation B" } }.posts, 1)
    XCTAssertEqual(run { at, w in if at == 3 { w.enabled = false } }.posts, 1)
    XCTAssertEqual(run { at, w in if at == 3 { w.parentOf3 = 7 } }.posts, 1)
    // Right after the third: the reused area renamed and its bar moved. No sample, so the scroll is unconfirmed.
    let late = run { at, w in if at == 7 { w.title = "Conversation B"; w.bar = 0.75 } }
    XCTAssertEqual(late.posts, 3)
    XCTAssertNil(late.sample)
    // Unchanged, the bar moved: three wheel events and a sample.
    let moved = run { at, w in if at == 7 { w.bar = 0.75 } }
    XCTAssertEqual(moved.posts, 3)
    XCTAssertEqual(moved.sample, 0.75)

    // Primitive review of c2429927: the list was read directly under the window (1), in no area. A failed or timed-out
    // AXParent read comes back nil, and nil was taken as "still in no area": moved into area 7 with its parent no
    // longer reading, it took all three wheel events. Only reaching the window proves no area.
    var outside = World(); outside.parentOf3 = 1
    XCTAssertEqual(runFrom(.outside, outside) { at, w in if at == 0 { w.parentOf3 = 7 } }.posts, 0, "moved into B, parent reads")
    XCTAssertEqual(runFrom(.outside, outside) { at, w in if at == 0 { w.parentOf3 = nil } }.posts, 0,
      "moved into B, parent unreadable")
    XCTAssertEqual(runFrom(.outside, outside) { at, w in if at == 3 { w.parentOf3 = nil } }.posts, 1,
      "moved and lost its parent after the first wheel event")
    XCTAssertEqual(runFrom(.area(2, area("Conversation A")), World()) { at, w in if at == 0 { w.parentOf3 = nil } }.posts, 0,
      "a known area's list whose parent stopped reading")
    XCTAssertNil(runFrom(.outside, outside) { at, w in if at == 7 { w.parentOf3 = nil } }.sample, "no sample once it stops")
    let still = runFrom(.outside, outside) { at, w in if at == 7 { w.bar = 0.75 } }
    XCTAssertEqual(still.posts, 3, "still directly under the window")
    XCTAssertEqual(still.sample, 0.75)
  }

  /// Primitive review of c2429927: no scroll area is known only once the walk up reaches the window the view was read
  /// from. A parent that doesn't read, a chain that ends anywhere else, or another window never proves it.
  func testNoAreaIsProvenOnlyAtTheObservedWindow() {
    // 30 is a group whose parent doesn't read; 31 is another window, 32 a group in it.
    let extra: [Int: (String, Int?)] = [30: ("AXGroup", nil), 31: ("AXWindow", nil), 32: ("AXGroup", 31)]
    func above(_ parentOf3: Int?, top: Int = 1) -> (handle: Int?, known: Bool) {
      LiveHelperBackend.areaAbove(3, top: top, role: { extra[$0]?.0 ?? self.role($0) },
        parent: { e in e == 3 ? parentOf3 : (extra[e].map { $0.1 } ?? self.parent(e)) }, same: ==)
    }
    XCTAssertTrue(above(1).known && above(1).handle == nil, "directly under the observed window")
    XCTAssertEqual(above(2).handle, 2)
    XCTAssertTrue(above(2).known)
    XCTAssertFalse(above(nil).known, "the list's parent doesn't read")
    XCTAssertFalse(above(30).known, "a parent above it doesn't read")
    XCTAssertFalse(above(32).known, "the chain reaches another window")
    XCTAssertFalse(above(1, top: 31).known, "the observed window was another")
  }

  /// Primitive review of c83f2a78: every wheel event reaches the scroller fixed before the pointer moved.
  func testEveryWheelRouteKeepsItsScroller() {
    // A button or a pixel binds to its nearest scroll area.
    XCTAssertEqual(LiveHelperBackend.scrollOwner(from: 5, roles: LiveHelperBackend.wheelOwnerRoles, role: role, parent: parent), 2)
    XCTAssertNil(LiveHelperBackend.scrollOwner(from: 1, roles: LiveHelperBackend.wheelOwnerRoles, role: role, parent: parent))
    XCTAssertNil(LiveHelperBackend.scrollOwner(from: nil, roles: LiveHelperBackend.wheelOwnerRoles, role: role, parent: parent))
    // The path read before the pointer moved, from the button's label up to its scroll area.
    let chain = LiveHelperBackend.wheelChain(from: 5, to: 2, parent: parent, same: ==)
    XCTAssertEqual(chain, [5, 4, 3, 2])
    XCTAssertEqual(LiveHelperBackend.wheelChain(from: 9, to: 2, parent: parent, same: ==), [])
    let roled = chain.map { ($0, self.role($0) ?? "") }
    let holds = { (owner: Int, container: Bool, hit: Int?) -> Bool in
      LiveHelperBackend.wheelOwnerHolds(owner: owner, ownerRole: self.role(owner) ?? "", container: container,
        chain: container ? [] : roled, hit: hit, role: self.role, parent: self.parent, same: ==)
    }
    XCTAssertTrue(holds(2, false, 5))
    XCTAssertTrue(holds(2, false, 11))   // passive text in the list that was already on the path
    XCTAssertFalse(holds(2, false, 9))   // a different list under the pointer after a wheel
    XCTAssertFalse(holds(2, false, nil))
    // Primitive review of 9b2760b5: an editor or a list that appears under the pointer between wheel events, inside the
    // same scroll area, would take the next ones. Not on the original path: refused.
    XCTAssertFalse(holds(2, false, 10))
    XCTAssertFalse(holds(2, false, 13))
    // With no path read (no chain), any list or editor between refuses.
    XCTAssertFalse(LiveHelperBackend.wheelOwnerHolds(owner: 2, ownerRole: "AXScrollArea", container: false, hit: 5, role: role,
      parent: parent, same: ==))
    // Primitive review of 0a262acf: the owner losing its role or becoming an editor after an event, and a child whose
    // role can't be read under the pointer, each stop the next wheel event.
    for (changed, hit) in [((2, nil as String?), 5), ((2, "AXTextArea"), 5), ((99, nil), 99)] {
      let roleNow = { (e: Int) -> String? in e == changed.0 ? changed.1 : self.role(e) }
      let parentNow = { (e: Int) -> Int? in e == 99 ? 4 : self.parent(e) }
      XCTAssertFalse(LiveHelperBackend.wheelOwnerHolds(owner: 2, ownerRole: "AXScrollArea", container: false,
        chain: roled + (hit == 99 ? [(99, "")] : []), hit: hit, role: roleNow, parent: parentNow, same: ==), "\(changed)")
    }
    // Primitive review of the ab9f59fb candidate: an element already on the path that becomes an editor or a list (the
    // same handle, a new role) takes the wheel first; any role change on the path stops the next wheel event.
    for (node, now) in [(5, "AXTextArea"), (4, "AXList"), (3, "AXGroup"), (5, "AXSecureTextField")] {
      let roleNow = { (e: Int) -> String? in e == node ? now : self.role(e) }
      XCTAssertFalse(LiveHelperBackend.wheelOwnerHolds(owner: 2, ownerRole: "AXScrollArea", container: false,
        chain: roled, hit: 5, role: roleNow, parent: parent, same: ==), "\(node) \(now)")
    }
    // A named list: the first scroller above the hit, never a nested editor or another list.
    XCTAssertTrue(holds(3, true, 5))
    XCTAssertFalse(holds(3, true, 10))
    XCTAssertFalse(holds(3, true, 9))
  }

  /// Primitive review of c83f2a78: a Return that names no field goes only into what held focus at the look.
  func testAStandaloneReturnIsBoundToTheObservedFocus() {
    let refuse = { (observed: Int?, focused: Int?, secure: Set<Int>, window: Set<Int>) in
      LiveHelperBackend.standaloneReturnRefusal(observed: observed, focused: { focused }, same: ==,
        protected: { secure.contains($0) }, inWindow: { window.contains($0) }, unchanged: { _ in true })
    }
    XCTAssertNil(refuse(4, 4, [], [4]))
    XCTAssertEqual(refuse(4, 6, [], [4, 6]), "field_focus_changed")
    XCTAssertEqual(refuse(4, 4, [], []), "field_focus_changed")
    XCTAssertEqual(refuse(4, 4, [4], [4]), "protected_field")
    XCTAssertEqual(refuse(nil, 4, [], [4]), "focus_unknown")
    XCTAssertEqual(refuse(4, nil, [], [4]), "focus_unknown")
    // Primitive review of 0a262acf: the same element now reading differently (a replaced draft, a new label or role).
    XCTAssertEqual(LiveHelperBackend.standaloneReturnRefusal(observed: 4, focused: { 4 }, same: ==, protected: { _ in false },
      inWindow: { _ in true }, unchanged: { _ in false }), "field_value_changed")
    // Primitive review of 9b2760b5: focus moving during the window or protected-field read (to a password field, 6)
    // is seen by the read after them.
    for during in ["window", "protected"] {
      var focus = 4
      let code = LiveHelperBackend.standaloneReturnRefusal(observed: 4, focused: { focus }, same: ==,
        protected: { if during == "protected" { focus = 6 }; return $0 == 6 },
        inWindow: { _ in if during == "window" { focus = 6 }; return true }, unchanged: { _ in true })
      XCTAssertEqual(code, "field_focus_changed", during)
    }
    XCTAssertEqual(LiveHelperBackend.effectKind(.pressKey(keys: "return")), .key)
    XCTAssertEqual(LiveHelperBackend.effectKind(.scrollAt(at: [1, 1], direction: "down", steps: 1)), .scroll)
  }

  /// Primitive review of 0a262acf: typing is aimed only at something that takes text, proven before any focus click.
  func testTypingIsAimedOnlyAtAnEditableDestination() {
    let editable: Set<Int> = [10]
    let spot = { (e: Int, named: Bool) in
      LiveHelperBackend.typingSpot(e, named: named, role: { $0 == 99 ? nil : self.role($0) },
        parent: { $0 == 99 ? 10 : self.parent($0) }, editable: { editable.contains($0) })
    }
    XCTAssertTrue(spot(10, true))     // a named text area
    XCTAssertFalse(spot(4, true))     // a named button
    XCTAssertFalse(spot(5, true))     // a named label
    XCTAssertFalse(spot(5, false))    // a word on a button: the button comes first
    XCTAssertFalse(spot(11, false))   // a word in a list with no field above it
    XCTAssertFalse(spot(99, false))   // a role that can't be read
  }
}
#endif
