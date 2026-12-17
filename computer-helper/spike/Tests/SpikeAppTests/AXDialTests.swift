#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
import SpikeCore
@testable import SpikeApp

final class AXDialTests: XCTestCase {
  final class Box { var value = 0.5; var writes: [Double] = []; var frame = DialFrame(0, 0, 100, 20); var settable = true
    var lo: Double? = 0; var hi: Double? = 1; var role = "AXSlider" }
  struct Fake: DialElement {
    let id: Int; let box: Box
    var role: String { box.role }
    var frame: DialFrame? { box.frame }
    func isSame(_ o: DialElement) -> Bool { (o as? Fake)?.id == id }
    func readNumber() -> Double? { box.value }
    func bound(_ k: String) -> Double? { k == kAXMinValueAttribute ? box.lo : box.hi }
    func valueSettable() -> Bool { box.settable }
    func write(_ v: Double) -> Bool { box.writes.append(v); box.value = v; return true }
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
}
#endif
