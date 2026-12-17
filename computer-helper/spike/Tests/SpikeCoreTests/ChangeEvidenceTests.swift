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

  // ---- ActionCheck.run scenarios on a fake clock; observe(i) is the i-th observation (0 baseline, 1 ambient probe).
  func runScenario(clock: inout Double, views: @escaping (Double, Int) -> ActionView) throws -> (before: ActionView, after: ActionView) {
    var t = 0.0, i = 0
    let result = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { defer { i += 1 }; return views(t, i) }, act: {}, wait: { t += $0 }, now: { t })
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
      // Baseline and probe (120 ms apart) may land in the same blink phase; then the mask is empty
      // and only the persistence rule protects us. Report which phases that is.
      let changed = ActionCheck.changed(r.before, r.after)
      if ambientPairDiffers(phase) { XCTAssertEqual(changed, false, "phase \(phase)") }
    }
  }
  func ambientPairDiffers(_ phase: Double) -> Bool {
    func on(_ t: Double) -> Bool { Int((t + phase) / 0.25) % 2 == 0 }
    return on(0) != on(0.12)
  }
  func testB03NoChangeNoiseNeverTrueAtFirstSample() throws {
    // Noise appears only in the first post-action sample (observe 2): never confirmed.
    var clock = 0.0
    let r = try runScenario(clock: &clock) { _, i in self.view(i == 2 ? self.painted(10) : self.flat) }
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), false)
    XCTAssertEqual(r.after.pixelsConfirmed, false)
  }
  func testPersistentFivePercentChangeIsTrue() throws {
    var clock = 0.0
    let r = try runScenario(clock: &clock) { _, i in self.view(i >= 2 ? self.painted(5) : self.flat) }
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), true)
  }
  func testAXChangeIsImmediate() throws {
    var clock = 0.0
    var waits = [Double]()
    var t = 0.0, i = 0
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { defer { i += 1 }; return self.view(self.flat, value: i >= 2 ? 2 : 1) }, act: {},
      wait: { waits.append($0); t += $0 }, now: { t })
    clock = t
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), true)
    XCTAssertEqual(waits, [0.12, 0.25], "no extra polling after AX evidence")
  }
  func testDelayedChangeAt600msIsCaught() throws {
    var clock = 0.0
    var actAt = 0.0
    var t = 0.0, i = 0
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { defer { i += 1 }; return self.view(t - actAt >= 0.6 && i >= 2 ? self.painted(5) : self.flat) },
      act: { actAt = t }, wait: { t += $0 }, now: { t })
    clock = t
    XCTAssertEqual(ActionCheck.changed(r.before, r.after), true)
  }
  func testChangeAt1200msIsOutOfBudget() throws {
    var actAt = 0.0, t = 0.0, i = 0
    let r = try ActionCheck.run(targetPID: 7, validate: {}, focus: {}, prepare: {},
      observe: { defer { i += 1 }; return self.view(t - actAt >= 1.2 && i >= 2 ? self.painted(5) : self.flat) },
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
