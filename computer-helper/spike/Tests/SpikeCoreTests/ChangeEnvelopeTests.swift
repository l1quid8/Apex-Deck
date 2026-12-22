import XCTest
@testable import SpikeCore

/// Deterministic (seeded) tests for the per-pixel range over recent stream frames.
final class ChangeEnvelopeTests: XCTestCase {
  typealias Envelope = ChangeEvidence.Envelope
  static let w = 96, h = 64, n = 96 * 64  // 6,144 pixels; 0.3 % is 18.4 of them
  let flat = [UInt8](repeating: 40, count: ChangeEnvelopeTests.n)

  struct SplitMix64 {
    var state: UInt64
    mutating func next() -> UInt64 {
      state &+= 0x9E37_79B9_7F4A_7C15
      var z = state
      z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
      z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
      return z ^ (z >> 31)
    }
    /// Uniform in [low, high).
    mutating func double(_ low: Double, _ high: Double) -> Double {
      low + (high - low) * Double(next() >> 11) / Double(1 << 53)
    }
  }

  /// `flat` with `region` set to `value`.
  func paint(_ region: Range<Int>, _ value: UInt8, over base: [UInt8]? = nil) -> [UInt8] {
    var p = base ?? flat
    for i in region { p[i] = value }
    return p
  }
  /// 3 % of the thumbnail (184 pixels), the b03_blink patch.
  let patch = 1000..<1184
  /// The lit look of the blinking patch, built once (arrays are shared, not copied, when folded).
  lazy var lit: [UInt8] = paint(patch, 200)

  // ---- blinks never read as changes

  /// 100 ms flip: dark for 100 ms, light for 100 ms.
  func flipPixels(_ t: Double, phase: Double) -> [UInt8] {
    Int(((t + phase) / 0.1).rounded(.down)) % 2 == 0 ? lit : flat
  }

  func testHundredMillisecondFlipNeverChanges() {
    var rng = SplitMix64(state: 0xB11C)
    var changed = 0
    for _ in 0..<1000 {
      let phase = rng.double(0, 0.2)
      var env = Envelope()
      // 10 fps with +/-20 ms jitter for the 1.5 s before the action (t = 0).
      for k in 0...15 {
        let t = -1.5 + Double(k) * 0.1 + rng.double(-0.02, 0.02)
        env.add(flipPixels(min(t, 0), phase: phase), at: min(t, 0) + Double(k) * 1e-6)
      }
      let ref = env.reference(now: 0)!
      XCTAssertFalse(ref.tooBusy)
      for _ in 0..<5 {  // after-frames at random phases, no real change
        if ref.differs(flipPixels(rng.double(0.25, 1.0), phase: phase)) { changed += 1 }
      }
    }
    XCTAssertEqual(changed, 0)
  }

  /// A caret that toggles every 530 ms; the stream delivers a frame at each toggle, and the newest
  /// frame stays however old.
  func caretPixels(_ t: Double, phase: Double, region: Range<Int>) -> [UInt8] {
    Int(((t + phase) / 0.53).rounded(.down)) % 2 == 0 ? (region.count == 6 ? caretShort : caretTall) : flat
  }
  lazy var caretShort: [UInt8] = paint(2000..<2006, 220)
  lazy var caretTall: [UInt8] = paint(2000..<2025, 220)
  func caretEnvelope(phase: Double, region: Range<Int>) -> Envelope {
    var env = Envelope()
    let first = Int(((-1.5 + phase) / 0.53).rounded(.down))
    for k in first...Int(((0 + phase) / 0.53).rounded(.down)) {
      let t = Double(k) * 0.53 - phase + 0.001  // just after the toggle
      if t <= 0 { env.add(caretPixels(t, phase: phase, region: region), at: t) }
    }
    return env
  }

  func testCaretNeverChanges() {
    var rng = SplitMix64(state: 0xCA12E7)
    // 1x6 pixels (the real caret) and a taller 1x25 that on its own is above the 0.3 % area limit.
    for region in [2000..<2006, 2000..<2025] {
      var changed = 0
      for _ in 0..<1000 {
        let phase = rng.double(0, 1.06)
        let env = caretEnvelope(phase: phase, region: region)
        XCTAssertGreaterThanOrEqual(env.frameCount, 2)
        if env.differs(caretPixels(rng.double(0.25, 1.0), phase: phase, region: region), now: 0) { changed += 1 }
      }
      XCTAssertEqual(changed, 0, "region \(region)")
    }
  }

  func testClockTickNeverChanges() {
    var rng = SplitMix64(state: 0xC10C)
    // A 4x4 digit region (16 pixels, under 0.3 %) that shows a new shade every second.
    let digits = 3000..<3016
    let shades = (0..<8).map { paint(digits, UInt8(60 + 20 * $0)) }
    func clock(_ t: Double) -> [UInt8] { shades[Int(t.rounded(.down)) & 7] }
    var changed = 0
    for _ in 0..<1000 {
      let offset = rng.double(0, 1)
      var env = Envelope()
      for k in 0...15 { let t = -1.5 + Double(k) * 0.1; env.add(clock(t + offset), at: t) }
      if env.reference(now: 0)!.differs(clock(rng.double(0.25, 1.0) + offset)) { changed += 1 }
    }
    XCTAssertEqual(changed, 0)
  }

  // ---- real changes still count

  func envelopeOfFlip(phase: Double = 0.03) -> Envelope {
    var env = Envelope()
    for k in 0...15 { let t = -1.5 + Double(k) * 0.1; env.add(flipPixels(t, phase: phase), at: t) }
    return env
  }

  func testRealOnePercentChangeOutsideTheBlinkIsAChange() {
    let env = envelopeOfFlip()
    let real = paint(4000..<4061, 220, over: flipPixels(0.5, phase: 0.03))  // 61 pixels, 1 %
    XCTAssertTrue(env.differs(real, now: 0))
  }

  func testRealChangeInsideTheBlinkRegionToANewGreyIsAChange() {
    let env = envelopeOfFlip()  // the patch only ever shows 40 or 200
    XCTAssertTrue(env.differs(paint(patch, 255), now: 0), "brighter than both")
    XCTAssertTrue(env.differs(paint(patch, 5), now: 0), "darker than both")
    XCTAssertFalse(env.differs(paint(patch, 200), now: 0), "a value it already had")
  }

  func testChangeBelowTheAreaLimitIsNotAChange() {
    XCTAssertFalse(envelopeOfFlip().differs(paint(4000..<4018, 220, over: flat), now: 0), "18 of 6,144 is exactly 0.3 %")
    XCTAssertTrue(envelopeOfFlip().differs(paint(4000..<4019, 220, over: flat), now: 0))
  }

  func testJitterWithinTheThresholdIsNotAChange() {
    var env = Envelope(); env.add(flat, at: 0)
    XCTAssertFalse(env.differs([UInt8](repeating: 52, count: Self.n)), "12 above is not more than 12")
    XCTAssertTrue(env.differs([UInt8](repeating: 53, count: Self.n)))
  }

  // ---- static windows

  func testStaticWindowWithOneOldFrameIsUsable() {
    var env = Envelope()
    env.add(flat, at: -10)  // SCStream sent nothing since: the window has not repainted
    let ref = env.reference(now: 0)
    XCTAssertNotNil(ref)
    XCTAssertFalse(env.differs(flat, now: 0), "no false change")
    XCTAssertEqual(env.movingShare(now: 0), 0)
    XCTAssertTrue(env.differs(paint(4000..<4100, 220), now: 0), "a real change")
  }

  func testOldFramesLeaveTheRangeButNewestStays() {
    var env = Envelope()
    env.add(paint(patch, 200), at: -9)
    env.add(flat, at: -8)  // newest, 8 s old: the 9 s old light frame is out of the window
    XCTAssertTrue(env.differs(paint(patch, 200), now: 0))
    XCTAssertFalse(env.differs(flat, now: 0))
    XCTAssertEqual(env.reference(now: -8.5)!.movingShare, patch.count > 0 ? Double(patch.count) / Double(Self.n) : 0, accuracy: 1e-9)
  }

  // ---- busy windows

  func testMovingShareAboveTwentyPercentIsTooBusy() {
    var busy = Envelope()
    busy.add(flat, at: -0.2)
    busy.add(paint(0..<Self.n / 4, 220), at: -0.1)  // 25 % swings by itself
    XCTAssertEqual(busy.movingShare(now: 0), 0.25, accuracy: 0.001)
    XCTAssertTrue(busy.reference(now: 0)!.tooBusy)
    var calm = Envelope()
    calm.add(flat, at: -0.2)
    calm.add(paint(0..<Self.n / 10, 220), at: -0.1)  // 10 %
    XCTAssertFalse(calm.reference(now: 0)!.tooBusy)
    XCTAssertEqual(Envelope.maxMovingShare, 0.20)
  }

  // ---- bounds and resets

  func testSizeChangeResets() {
    var env = Envelope()
    env.add(paint(patch, 200), at: 0); env.add(flat, at: 0.1)
    XCTAssertEqual(env.frameCount, 2)
    env.add([UInt8](repeating: 40, count: 96 * 80), at: 0.2)
    XCTAssertEqual(env.frameCount, 1)
    XCTAssertEqual(env.pixelCount, 96 * 80)
    XCTAssertTrue(env.differs(flat, now: 0.2), "a thumbnail of another size is a change")
  }

  func testBoundedAndOrdered() {
    var env = Envelope()
    for k in 0..<500 { env.add(flat, at: Double(k) * 0.01) }  // 5 s at 100 fps
    XCTAssertLessThanOrEqual(env.frameCount, Envelope.maxFrames)
    XCTAssertEqual(env.newestTime ?? 0, 4.99, accuracy: 1e-9)
    env.add(paint(patch, 200), at: 1.0)  // older than the newest: ignored
    XCTAssertEqual(env.newestTime ?? 0, 4.99, accuracy: 1e-9)
    XCTAssertEqual(env.movingShare(), 0)
    env.add([], at: 9)
    XCTAssertEqual(env.newestTime ?? 0, 4.99, accuracy: 1e-9)
    XCTAssertTrue(Envelope().reference() == nil)
    XCTAssertFalse(Envelope().differs(flat))
  }

  func testFramesAfter() {
    var env = Envelope()
    env.add(flat, at: 1); env.add(flat, at: 2)
    XCTAssertEqual(env.frames(after: 1).map(\.time), [2])
    XCTAssertEqual(env.frames(after: 2), [])
  }

  func testThumbnailGridSizing() {
    XCTAssertTrue(ThumbnailGrid.size(windowWidth: 1000, windowHeight: 500) == (96, 48))
    XCTAssertTrue(ThumbnailGrid.size(windowWidth: 1000, windowHeight: 10) == (96, 8))
    XCTAssertTrue(ThumbnailGrid.size(windowWidth: 100, windowHeight: 5000) == (96, 192))
    XCTAssertTrue(ThumbnailGrid.size(windowWidth: 0, windowHeight: 5) == (96, 8))
  }
}

/// `ActionCheck.run` with an injected envelope and stream.
final class ActionCheckEnvelopeTests: XCTestCase {
  typealias Envelope = ChangeEvidence.Envelope
  let n = ChangeEnvelopeTests.n
  let flat = [UInt8](repeating: 40, count: ChangeEnvelopeTests.n)
  let patch = 1000..<1184
  func paint(_ region: Range<Int>, _ value: UInt8, over base: [UInt8]? = nil) -> [UInt8] {
    var p = base ?? flat; for i in region { p[i] = value }; return p
  }
  func view(_ pixels: [UInt8]?, value: Int = 1) -> ActionView {
    ActionView(frontPID: 7, frontName: "App", windowID: 3, windowTitle: "Doc", windowCount: 1, focusedElement: 11,
      focusedRole: "AXTextField", focusedValue: value, pixels: pixels)
  }
  lazy var lit: [UInt8] = paint(patch, 200)
  func flip(_ t: Double, phase: Double) -> [UInt8] {
    Int(((t + phase) / 0.1).rounded(.down)) % 2 == 0 ? lit : flat
  }
  func flipEnvelope(phase: Double) -> Envelope {
    var env = Envelope()
    for k in 0...15 { let t = -1.5 + Double(k) * 0.1; env.add(flip(t, phase: phase), at: t) }
    return env
  }

  struct Outcome { var changed: Bool?; var confirmed: Bool?; var waits: [Double]; var elapsed: Double }
  /// `stream(t)` is the window's look at fake time `t`; nil means no new frame.
  func run(envelope: Envelope?, before: [UInt8]? = nil, stream: ((Double) -> [UInt8]?)?,
    oneShot: @escaping (Double) -> [UInt8]? = { _ in nil }, value: @escaping (Double) -> Int = { _ in 1 }) throws -> Outcome {
    var t = 0.0, waits = [Double]()
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(t == 0 ? (before ?? self.flat) : oneShot(t), value: value(t)) }, act: {},
      wait: { waits.append($0); t += $0 }, now: { t },
      envelope: envelope.map { env in { env } },
      streamAfter: stream.map { s in { after in s(t).map { ChangeEvidence.Frame(time: t, pixels: $0) } } })
    return Outcome(changed: ActionCheck.changed(r.before, r.after), confirmed: r.after.pixelsConfirmed, waits: waits, elapsed: t)
  }

  func testBlinkingStreamNeverChanges() throws {
    var rng = ChangeEnvelopeTests.SplitMix64(state: 0xAC71)
    for _ in 0..<300 {
      let phase = rng.double(0, 0.2)
      let o = try run(envelope: flipEnvelope(phase: phase), stream: { self.flip($0, phase: phase) })
      XCTAssertEqual(o.changed, false)
      XCTAssertEqual(o.confirmed, false)
      XCTAssertEqual(o.waits.first, 0.25, "no quiet samples")
    }
  }

  func testTransientAccessibilityLossCannotShortCircuitBlinkCheck() throws {
    var t = 0.0
    var frames = 0
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { t == 0.25 ? ActionView() : self.view(nil) }, act: {},
      wait: { t += $0 }, now: { t }, envelope: { self.flipEnvelope(phase: 0.03) },
      streamAfter: { _ in
        frames += 1
        return ChangeEvidence.Frame(time: t, pixels: self.flip(t, phase: 0.03))
      })
    XCTAssertGreaterThan(frames, 1)
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), false)
  }

  func testBlinkingOneShotAfterSamplesNeverChange() throws {
    var rng = ChangeEnvelopeTests.SplitMix64(state: 0x0E5)
    for _ in 0..<300 {
      let phase = rng.double(0, 0.2)
      let o = try run(envelope: flipEnvelope(phase: phase), stream: nil, oneShot: { self.flip($0, phase: phase) })
      XCTAssertEqual(o.changed, false)
    }
  }

  func testRealChangeInStreamIsCaught() throws {
    let env = flipEnvelope(phase: 0.03)
    let o = try run(envelope: env, stream: { $0 >= 0.4 ? self.paint(4000..<4100, 220, over: self.flip($0, phase: 0.03)) : self.flip($0, phase: 0.03) })
    XCTAssertEqual(o.changed, true)
    XCTAssertEqual(o.confirmed, true)
  }

  func testNoNewFrameMeansNoVisibleChange() throws {
    let o = try run(envelope: flipEnvelope(phase: 0.03), stream: { _ in nil })
    XCTAssertEqual(o.changed, false)
    XCTAssertLessThanOrEqual(o.elapsed, 1.4)
  }

  func testStaleFrameIsNotAnAfterSample() throws {
    var t = 0.0
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(self.flat) }, act: { t = 0.5 }, wait: { t += $0 }, now: { t },
      envelope: { self.flipEnvelope(phase: 0.03) },
      // Time 0 is the stamp taken just before act: a frame not newer than it is not an after-sample.
      streamAfter: { _ in ChangeEvidence.Frame(time: 0, pixels: self.paint(4000..<4100, 220)) })
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), false, "a frame not newer than the act is ignored even if the source returns it")
  }

  /// Primitive review of 9b2760b5: one cached frame handed back on every poll is one sample, never two.
  func testTheSameFrameTwiceIsOneSample() throws {
    var t = 0.0
    let changed = paint(4000..<4100, 220)
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(self.flat) }, act: {}, wait: { t += $0 }, now: { t },
      envelope: { self.flipEnvelope(phase: 0.03) },
      streamAfter: { _ in ChangeEvidence.Frame(time: 0.3, pixels: changed) })
    XCTAssertEqual(r.after.pixelsConfirmed, false)
    // Two distinct frames 0.2 s apart in capture time do confirm.
    t = 0
    let r2 = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(self.flat) }, act: {}, wait: { t += $0 }, now: { t },
      envelope: { self.flipEnvelope(phase: 0.03) },
      streamAfter: { _ in ChangeEvidence.Frame(time: t, pixels: changed) })
    XCTAssertEqual(r2.after.pixelsConfirmed, true)
  }

  /// Primitive review of the 9b2760b5 candidate: pixels never prove an act. A change held across two distinct frames
  /// (a hover's highlight, a resize repainting the window) leaves a click or scroll unknown, never verified.
  func testAHeldPixelChangeNeverVerifiesAnAct() throws {
    var t = 0.0
    let changed = paint(4000..<4100, 220)
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(self.flat) }, act: {}, wait: { t += $0 }, now: { t },
      envelope: { self.flipEnvelope(phase: 0.03) },
      streamAfter: { _ in ChangeEvidence.Frame(time: t, pixels: changed) })
    XCTAssertEqual(r.after.pixelsConfirmed, true)
    for kind in [ActionCheck.EffectKind.click, .scroll, .text, .key] {
      XCTAssertNil(ActionCheck.confirmed(kind, before: r.before, after: r.after, strayFront: nil), "\(kind)")
    }
    // A resized window: a thumbnail on a new grid is no proof either.
    t = 0
    let resized = [UInt8](repeating: 0, count: flat.count - ThumbnailGrid.width)
    let r2 = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(self.flat) }, act: {}, wait: { t += $0 }, now: { t },
      envelope: { self.flipEnvelope(phase: 0.03) },
      streamAfter: { _ in ChangeEvidence.Frame(time: t, pixels: resized) })
    for kind in [ActionCheck.EffectKind.click, .scroll] {
      XCTAssertNotEqual(ActionCheck.confirmed(kind, before: r2.before, after: r2.after, strayFront: nil), true, "\(kind)")
    }
  }

  /// The reproduced gap: one changed frame polled twice used to satisfy the two-sample rule. The
  /// same frame served twice is one observation, so the check must keep waiting for a second one.
  func testOneCachedFrameCannotConfirmTwice() throws {
    var t = 0.0
    let cached = self.paint(4000..<4100, 220, over: self.flip(0, phase: 0.03))
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(self.flat) }, act: {}, wait: { t += $0 }, now: { t },
      envelope: { self.flipEnvelope(phase: 0.03) },
      // Always the same frame at time 0.4, so its stamp never advances.
      streamAfter: { _ in ChangeEvidence.Frame(time: 0.4, pixels: cached) })
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), false, "one frame is not two samples")
    XCTAssertEqual(r.after.pixelsConfirmed, false)
  }

  /// With a distinct new frame each poll the same scene does confirm: the positive control for the
  /// test above, so the fix is not just a stricter clock.
  func testTwoDistinctFramesStillConfirm() throws {
    var t = 0.0
    var polls = 0
    let lit = self.paint(4000..<4100, 220, over: self.flat)
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(self.flat) }, act: {}, wait: { t += $0 }, now: { t },
      envelope: { self.flipEnvelope(phase: 0.03) },
      streamAfter: { _ in
        polls += 1
        return ChangeEvidence.Frame(time: 0.4 + Double(polls) * 0.2, pixels: lit)
      })
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), true)
    XCTAssertEqual(r.after.pixelsConfirmed, true)
  }

  /// A frame captured before the input went out can never be its effect, even when it is newer
  /// than the last sample: `dispatch` stamps the real send, not the baseline.
  func testFrameCapturedBeforeDispatchIsNotTheEffect() throws {
    var t = 0.0
    let early = self.paint(4000..<4100, 220, over: self.flat)
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(self.flat) }, act: {}, dispatch: { t = 0.5; return t },
      wait: { t += $0 }, now: { t }, envelope: { self.flipEnvelope(phase: 0.03) },
      // A hover repaint at 0.3, before the input at 0.5.
      streamAfter: { _ in ChangeEvidence.Frame(time: 0.3, pixels: early) })
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), false)
  }

  func testMissingOrPrematureDispatchStampNeverFallsBackToBeforeTheHover() throws {
    let changed = paint(4000..<4100, 220)
    for stamp in [nil, 0.05] {
      var t = 0.1, polls = 0
      let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
        observe: { self.view(self.flat) }, act: { t = 0.6 }, dispatched: { stamp },
        wait: { t += $0 }, now: { t }, envelope: { self.flipEnvelope(phase: 0.03) },
        streamAfter: { _ in
          polls += 1
          return ChangeEvidence.Frame(time: polls == 1 ? 0.2 : 0.4, pixels: changed)
        })
      XCTAssertEqual(r.after.pixelsConfirmed, false)
    }
  }

  func testRealDispatchSeparatesHoverFramesFromInputFrames() throws {
    let changed = paint(4000..<4100, 220)
    for (first, second, expected) in [(0.2, 0.4, false), (0.4, 0.7, false), (0.7, 0.9, true)] {
      var t = 0.0, polls = 0
      let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
        observe: { self.view(self.flat) }, act: { t = 1.0 }, dispatched: { 0.5 },
        wait: { t += $0 }, now: { t }, envelope: { self.flipEnvelope(phase: 0.03) },
        streamAfter: { cutoff in
          XCTAssertEqual(cutoff, 0.5)
          polls += 1
          return ChangeEvidence.Frame(time: polls == 1 ? first : second, pixels: changed)
        })
      XCTAssertEqual(r.after.pixelsConfirmed, expected)
    }
  }

  func testAccessibilityChangeStillWinsAndWaitsNoMore() throws {
    let o = try run(envelope: flipEnvelope(phase: 0.03), stream: { self.flip($0, phase: 0.03) }, value: { $0 > 0 ? 2 : 1 })
    XCTAssertEqual(o.changed, true)
    XCTAssertEqual(o.waits, [0.25])
  }

  func testBusyWindowIsNotChecked() throws {
    var busy = Envelope()
    busy.add(flat, at: -0.2); busy.add(paint(0..<n / 4, 220), at: -0.1)
    let stream: (Double) -> [UInt8]? = { _ in self.paint(4000..<4400, 220) }  // would be "changed" if judged
    var o = try run(envelope: busy, stream: stream)
    XCTAssertNil(o.changed, "couldn't check, never changed or unchanged")
    XCTAssertEqual(o.waits, [0.25], "no polling for a verdict that cannot come")
    o = try run(envelope: busy, stream: stream, value: { $0 > 0 ? 2 : 1 })
    XCTAssertEqual(o.changed, true, "accessibility evidence is still believed")
    // The same window through the not-checked wording.
    var bare = view(nil), after = view(nil)
    bare.pixels = nil; after.pixels = nil
    XCTAssertTrue(ActionCheck.note(action: "click", target: "App", targetPID: 7, before: bare, after: after).contains("change_not_checked"))
  }

  func testNilEnvelopeUsesOnlyOneShotSamples() throws {
    let o = try run(envelope: nil, stream: nil, oneShot: { _ in self.flat })
    XCTAssertEqual(o.waits.prefix(3).reduce(0, +), 0.25, accuracy: 0.001)
    XCTAssertEqual(o.changed, false)
    // An empty stream must not replace the one-shot samples after the input.
    var t = 0.0, acted = false
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(acted ? self.lit : self.flat) }, act: { acted = true },
      wait: { t += $0 }, now: { t }, envelope: { nil },
      streamAfter: { _ in XCTFail("no usable stream reference"); return nil })
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), true)
  }

  func testEnvelopeOfAnotherSizeFallsBack() throws {
    var other = Envelope(); other.add([UInt8](repeating: 40, count: 96 * 80), at: -0.1)
    let o = try run(envelope: other, stream: { _ in XCTFail("mismatched stream"); return nil },
      oneShot: { self.flip($0, phase: 0.09) })
    XCTAssertEqual(o.waits.prefix(3).reduce(0, +), 0.25, accuracy: 0.001)
    XCTAssertEqual(o.changed, false)
  }
}
