#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
import SpikeCore
@testable import SpikeApp

final class AXDialTests: XCTestCase {
  final class Box { var value = 0.5; var writes: [Double] = []; var frame = DialFrame(0, 0, 100, 20); var settable = true
    var lo: Double? = 0; var hi: Double? = 1; var role = "AXSlider"; var loseReadback = false; var ignore = false
    var increment: Double?
    var format: (Double) -> Double = { $0 }
  }
  struct Fake: DialElement {
    let id: Int; let box: Box
    var role: String { box.role }
    var frame: DialFrame? { box.frame }
    func isSame(_ o: DialElement) -> Bool { (o as? Fake)?.id == id }
    func readNumber() -> Double? { box.loseReadback && !box.writes.isEmpty ? nil : box.value }
    func bound(_ k: String) -> Double? {
      if k == kAXValueIncrementAttribute { return box.increment }
      return k == kAXMinValueAttribute ? box.lo : box.hi
    }
    func valueSettable() -> Bool { box.settable }
    func write(_ v: Double) -> Bool { box.writes.append(v); if !box.ignore { box.value = box.format(v) }; return true }
  }
  var t = 0.0
  func begin(_ b: Box) throws -> (AXDial, AXDial.Reading) { try AXDial.begin(Fake(id: 1, box: b), clock: { self.t }) }

  func testBeginSetEndRevert() throws {
    let b = Box(); let (d, r) = try begin(b)
    XCTAssertEqual(r, AXDial.Reading(value: 0.5, min: 0, max: 1))
    XCTAssertEqual(try d.set(2, live: Fake(id: 1, box: b)).value, 1)
    t = 1; XCTAssertEqual(try d.revert(live: Fake(id: 1, box: b)).value, 0.5)
    XCTAssertEqual(b.writes, [1, 0.5]); XCTAssertFalse(d.isOpen)
    XCTAssertThrowsError(try d.set(0.1, live: Fake(id: 1, box: b))) { XCTAssertEqual($0 as? DialRefusal, .notOpen) }
  }
  func testStaleAbortsWithoutWrite() throws {
    let b = Box(); let (d, _) = try begin(b)
    b.frame = DialFrame(5, 0, 100, 20)
    XCTAssertThrowsError(try d.set(0.9, live: Fake(id: 1, box: b))) { XCTAssertEqual($0 as? DialRefusal, .elementStale) }
    XCTAssertThrowsError(try d.end(live: Fake(id: 1, box: b)))
    XCTAssertTrue(b.writes.isEmpty)
  }
  func testDifferentElementIsStale() throws {
    let b = Box(); let (d, _) = try begin(b)
    XCTAssertThrowsError(try d.set(0.9, live: Fake(id: 2, box: b))) { XCTAssertEqual($0 as? DialRefusal, .elementStale) }
  }
  func testAbortNeverWrites() throws {
    let b = Box(); let (d, _) = try begin(b)
    t = 0; _ = try d.set(0.6, live: Fake(id: 1, box: b)); t = 0.01
    _ = try d.set(0.7, live: Fake(id: 1, box: b))   // deferred
    d.abort()
    XCTAssertThrowsError(try d.end(live: Fake(id: 1, box: b)))
    XCTAssertEqual(b.writes, [0.6])
  }
  func testRefusals() {
    let b = Box(); b.settable = false
    XCTAssertThrowsError(try begin(b)) { XCTAssertEqual($0 as? DialRefusal, .notAllowed) }
    let c = Box(); c.role = "AXButton"
    XCTAssertThrowsError(try begin(c)) { XCTAssertEqual($0 as? DialRefusal, .notAllowed) }
    let n = Box(); n.hi = nil
    XCTAssertThrowsError(try begin(n)) { XCTAssertEqual($0 as? DialRefusal, .noBounds) }
  }
  func testTextFieldWritesOnEnd() throws {
    let b = Box(); b.role = "AXTextField"; b.value = 20; b.lo = 8; b.hi = 72
    let (d, _) = try begin(b)
    _ = try d.set(40, live: Fake(id: 1, box: b)); _ = try d.set(50, live: Fake(id: 1, box: b))
    XCTAssertTrue(b.writes.isEmpty)
    XCTAssertEqual(try d.end(live: Fake(id: 1, box: b)).value, 50)
    XCTAssertEqual(b.writes, [50])
  }
  func testFractionalSizeVerifiesTheDecimalActuallyWrittenOnce() throws {
    let b = Box(); b.role = "AXTextField"; b.value = 24; b.lo = 8; b.hi = 72
    b.format = { Double(NSNumber(value: $0).stringValue)! }
    let live = Fake(id: 1, box: b)
    let (dial, _) = try begin(b)
    let target = 43.199999999999996
    _ = try dial.set(target, live: live)
    XCTAssertTrue(b.writes.isEmpty)
    XCTAssertEqual(try dial.end(live: live).value, b.format(target))
    XCTAssertEqual(b.writes, [target])
  }

  func testStepperTracksConfirmedTicksAndRefusesAnExternalEdit() throws {
    let b = Box(); b.role = "AXIncrementor"; b.value = 24; b.hi = 72
    b.increment = 1; b.format = { $0.rounded() }
    let live = Fake(id: 1, box: b)
    let (dial, _) = try begin(b)
    XCTAssertEqual(try dial.set(25.7, live: live).value, 26)
    t = 1
    XCTAssertEqual(try dial.set(28.2, live: live).value, 28)
    b.value = 28.2
    XCTAssertThrowsError(try dial.revert(live: live))
    XCTAssertEqual(b.writes, [25.7, 28.2])
  }

  func testUnverifiedRoundingAndIgnoredWritesFailClosed() throws {
    for result in [24.0, 23, 25, 27, 26] {
      let b = Box(); b.role = "AXIncrementor"; b.value = 24; b.hi = 72
      b.increment = result == 26 ? nil : 1
      b.format = { _ in result }
      let (dial, _) = try begin(b)
      XCTAssertThrowsError(try dial.set(25.7, live: Fake(id: 1, box: b)))
      XCTAssertFalse(dial.isOpen)
      XCTAssertEqual(b.writes.count, 1)
    }
    let b = Box(); b.ignore = true
    let (dial, _) = try begin(b)
    XCTAssertThrowsError(try dial.set(b.value.nextUp, live: Fake(id: 1, box: b)))
  }

  func testMissingReadbackDoesNotEchoTheRequestedValue() throws {
    let b = Box()
    let (dial, _) = try begin(b)
    b.loseReadback = true
    XCTAssertThrowsError(try dial.set(0.75, live: Fake(id: 1, box: b)))
    XCTAssertFalse(dial.isOpen)
    XCTAssertEqual(b.writes, [0.75])
  }
  func testEditedNumberIsNotOverwrittenOnRelease() throws {
    let b = Box(); b.role = "AXTextField"
    let (dial, _) = try begin(b)
    _ = try dial.set(0.75, live: Fake(id: 1, box: b))
    b.value = 0.25
    XCTAssertThrowsError(try dial.end(live: Fake(id: 1, box: b)))
    XCTAssertTrue(b.writes.isEmpty)
  }
  func testSuccessfulSetterWithNoEffectDoesNotConfirmOrRetry() throws {
    let b = Box(); b.role = "AXTextField"; b.ignore = true
    let (dial, _) = try begin(b)
    _ = try dial.set(0.75, live: Fake(id: 1, box: b))
    XCTAssertThrowsError(try dial.end(live: Fake(id: 1, box: b)))
    XCTAssertEqual(b.writes, [0.75])
    XCTAssertEqual(b.value, 0.5)
  }
  func testChangedSliderBoundsOrDisabledStepperDiscardPendingWrite() throws {
    for role in ["AXSlider", "AXIncrementor"] {
      let b = Box(); b.role = role
      let (dial, _) = try begin(b)
      _ = try dial.set(0.6, live: Fake(id: 1, box: b))
      _ = try dial.set(0.9, live: Fake(id: 1, box: b))
      if role == "AXSlider" { b.hi = 0.75 } else { b.settable = false }
      XCTAssertThrowsError(try dial.end(live: Fake(id: 1, box: b)))
      XCTAssertEqual(b.writes, [0.6])
    }
  }

  // MARK: probe (read-only; By Feel words)
  func testProbeReadsWithoutOpeningADialOrWriting() throws {
    let slot = DialSlot()
    let b = Box(); b.value = 0.3
    let r = try slot.run(view: 1, ref: "e1", op: "probe", value: nil, live: Fake(id: 1, box: b))
    XCTAssertEqual(r, AXDial.Reading(value: 0.3, min: 0, max: 1))
    XCTAssertFalse(slot.hasOpenDial)
    XCTAssertTrue(b.writes.isEmpty, "a probe never writes")
    // Nothing is open: a `set` is not_open, and a `begin` still succeeds.
    for op in ["set", "end", "revert"] {
      XCTAssertThrowsError(try slot.run(view: 1, ref: "e1", op: op, value: 0.9, live: Fake(id: 1, box: b))) {
        XCTAssertEqual(($0 as? Refusal)?.code, "not_open", op)
      }
    }
    XCTAssertTrue(b.writes.isEmpty)
    XCTAssertEqual(try slot.run(view: 1, ref: "e1", op: "begin", value: nil, live: Fake(id: 1, box: b)).value, 0.3)
    XCTAssertTrue(slot.hasOpenDial)
  }

  func testProbeRefusesWhatBeginRefusesWithTheSameCodes() {
    func codes(_ prepare: (Box) -> Void) -> (String?, String?) {
      let b = Box(); prepare(b)
      func code(_ op: String) -> String? {
        do { _ = try DialSlot().run(view: 1, ref: "e1", op: op, value: nil, live: Fake(id: 1, box: b)); return nil }
        catch { return (error as? Refusal)?.code }
      }
      return (code("probe"), code("begin"))
    }
    let button = codes { $0.role = "AXButton" }
    XCTAssertEqual(button.0, "not_allowed"); XCTAssertEqual(button.0, button.1)
    let locked = codes { $0.settable = false }
    XCTAssertEqual(locked.0, "not_allowed"); XCTAssertEqual(locked.0, locked.1)
    let unbounded = codes { $0.hi = nil }
    XCTAssertEqual(unbounded.0, "no_bounds"); XCTAssertEqual(unbounded.0, unbounded.1)
  }

  func testProbeIsRefusedWhileADialIsOpenOrTheSlotIsClosedAndLeavesTheOpenDialAlone() throws {
    let slot = DialSlot(); let b = Box()
    _ = try slot.run(view: 1, ref: "e1", op: "begin", value: nil, live: Fake(id: 1, box: b))
    XCTAssertThrowsError(try slot.run(view: 1, ref: "e1", op: "probe", value: nil, live: Fake(id: 1, box: b))) {
      XCTAssertEqual(($0 as? Refusal)?.code, "not_allowed")
    }
    XCTAssertTrue(slot.hasOpenDial)
    XCTAssertTrue(slot.shutdown())
    XCTAssertThrowsError(try slot.run(view: 1, ref: "e1", op: "probe", value: nil, live: Fake(id: 1, box: b)))
    XCTAssertFalse(slot.shutdown())
  }
}
#endif
