import XCTest
@testable import SpikeCore

final class ChangeEvidenceTests: XCTestCase {
  static let w = 100, h = 100, n = 10_000
  let flat = [UInt8](repeating: 40, count: ChangeEvidenceTests.n)
  /// `percent` of the thumbnail painted bright, starting at `from`.
  func painted(_ percent: Double, from: Int = 0, over base: [UInt8]? = nil) -> [UInt8] {
    var p = base ?? flat
    for i in from..<(from + Int(Double(Self.n) * percent / 100)) { p[i] = 220 }
    return p
  }
  func view(_ pixels: [UInt8]?, value: Int = 1) -> ActionView {
    ActionView(frontPID: 7, frontName: "App", windowID: 3, windowTitle: "Doc", windowCount: 1, focusedElement: 11,
      focusedRole: "AXTextField", focusedValue: value, pixels: pixels)
  }

  func testAmbientMaskMarksOnlyDifferingPixels() {
    let mask = ChangeEvidence.ambientMask(flat, painted(1))
    XCTAssertEqual(mask.filter { $0 }.count, 100)
    XCTAssertEqual(ChangeEvidence.ambientMask(flat, [1]), [])
    XCTAssertEqual(ChangeEvidence.ambientMask([], []), [])
  }
  func testMaskedPixelsDoNotCount() {
    let blinking = painted(3)
    let mask = ChangeEvidence.ambientMask(flat, blinking)
    XCTAssertTrue(ChangeEvidence.pixelsDiffer(flat, blinking))
    XCTAssertFalse(ChangeEvidence.pixelsDiffer(flat, blinking, mask: mask))
  }
  func testRealChangeOutsideMaskStillCounts() {
    let mask = ChangeEvidence.ambientMask(flat, painted(3))
    XCTAssertTrue(ChangeEvidence.pixelsDiffer(flat, painted(5, from: 5000), mask: mask))
  }
  func testSmallBlinkRegionNeverCounts() {
    // The caret blinked (0.4 %) in the ambient pair; afterwards 0.4 % moved right next to it,
    // below the 0.5 % region limit, so it is the same blink and not a change.
    let ambient = painted(0.4, from: 1000)
    let mask = ChangeEvidence.ambientMask(flat, ambient)
    // Exceed 0.3 % of unmasked pixels with a cluster that touches the masked stretch.
    var after = flat; for i in 1040..<1080 { after[i] = 220 }
    XCTAssertFalse(ChangeEvidence.pixelsDiffer(flat, after, mask: mask))
  }
  func testSizeMismatchIsAChange() {
    XCTAssertTrue(ChangeEvidence.pixelsDiffer(flat, [UInt8](repeating: 40, count: 10)))
  }
  func testPersistenceNeedsTwoSamplesApart() {
    var p = ChangeEvidence.Persistence()
    p.add(hit: true, at: 0.25); XCTAssertFalse(p.confirmed, "first sample alone")
    p.add(hit: true, at: 0.30); XCTAssertFalse(p.confirmed, "too close together")
    p.add(hit: true, at: 0.45); XCTAssertTrue(p.confirmed)
  }
  func testAMissBreaksPersistence() {
    var p = ChangeEvidence.Persistence()
    p.add(hit: true, at: 0.25); p.add(hit: false, at: 0.45); p.add(hit: true, at: 0.65)
    XCTAssertFalse(p.confirmed)
  }

  // ---- ActionCheck.run scenarios on a fake clock; i counts observations since the action, starting at 1.
  func runScenario(clock: inout Double, views: @escaping (Double, Int) -> ActionView) throws -> (before: ActionView, after: ActionView) {
    var t = 0.0, i = 0, acted = false
    let result = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { if acted { i += 1 }; return views(t, i) }, act: { acted = true }, wait: { t += $0 }, now: { t })
    clock = t
    return (result.before, result.after)
  }
  /// 3 % blinking at 2 Hz (250 ms on, 250 ms off), no real change.
  func testB03BlinkNeverChanges() throws {
    for phase in stride(from: 0.0, to: 0.5, by: 0.05) {
      var clock = 0.0
      // time of observation i is whatever the fake clock says when it is taken.
      let r = try runScenario(clock: &clock) { t, _ in
        let on = Int((t + phase) / 0.25) % 2 == 0
        return self.view(on ? self.painted(3) : self.flat)
      }
      XCTAssertEqual(ActionCheck.changed(r.before, r.after), false, "phase \(phase)")
    }
  }
  func testB03NoChangeNoiseNeverTrueAtFirstSample() throws {
    // Noise appears only in the first post-action sample: never confirmed.
    var clock = 0.0
    let r = try runScenario(clock: &clock) { _, i in self.view(i == 1 ? self.painted(10) : self.flat) }
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), false)
    XCTAssertEqual(r.after.pixelsConfirmed, false)
  }
  func testPersistentFivePercentChangeIsTrue() throws {
    var clock = 0.0
    let r = try runScenario(clock: &clock) { _, i in self.view(i >= 1 ? self.painted(5) : self.flat) }
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), true)
  }
  func testAXChangeIsImmediate() throws {
    var t = 0.0, acted = false, waits = [Double]()
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(self.flat, value: acted ? 2 : 1) }, act: { acted = true },
      wait: { if acted { waits.append($0) }; t += $0 }, now: { t })
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), true)
    XCTAssertEqual(waits, [0.25], "no extra polling after AX evidence")
  }
  func testDelayedChangeAt600msIsCaught() throws {
    var actAt = Double.infinity, t = 0.0
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(t - actAt >= 0.6 ? self.painted(5) : self.flat) },
      act: { actAt = t }, wait: { t += $0 }, now: { t })
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), true)
  }
  func testChangeAt1200msIsOutOfBudget() throws {
    var actAt = Double.infinity, t = 0.0
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { self.view(t - actAt >= 1.2 ? self.painted(5) : self.flat) },
      act: { actAt = t }, wait: { t += $0 }, now: { t })
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), false)
    XCTAssertLessThanOrEqual(t - actAt, 1.4)
  }
  func testNoThumbnailSkipsAmbientProbe() throws {
    var waits = [Double](), t = 0.0
    _ = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {}, observe: { self.view(nil) },
      act: {}, wait: { waits.append($0); t += $0 }, now: { t })
    XCTAssertEqual(waits, [0.25])
  }
}
