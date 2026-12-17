import XCTest
@testable import SpikeCore

final class DialPolicyTests: XCTestCase {
  func slider(_ role: String = "AXSlider", lo: Double? = 0, hi: Double? = 1, orig: Double = 0.5) throws -> DialPolicy {
    try DialPolicy(role: role, frame: DialFrame(0, 0, 100, 20), original: orig, min: lo, max: hi)
  }
  func testAllowList() {
    XCTAssertEqual(DialKind.forRole("AXSlider"), .slider)
    XCTAssertEqual(DialKind.forRole("AXStepper"), .stepper)
    XCTAssertEqual(DialKind.forRole("AXIncrementor"), .stepper)
    XCTAssertEqual(DialKind.forRole("AXTextField"), .numericText)
    XCTAssertNil(DialKind.forRole("AXButton"))
    XCTAssertThrowsError(try slider("AXButton")) { XCTAssertEqual($0 as? DialRefusal, .notAllowed) }
  }
  func testNoBoundsRefused() {
    XCTAssertThrowsError(try slider("AXTextField", lo: nil, hi: 10)) { XCTAssertEqual($0 as? DialRefusal, .noBounds) }
    XCTAssertThrowsError(try slider(lo: 5, hi: 5)) { XCTAssertEqual($0 as? DialRefusal, .noBounds) }
  }
  func testParse() {
    XCTAssertEqual(DialPolicy.parse(" 12.5 "), 12.5)
    XCTAssertNil(DialPolicy.parse("abc")); XCTAssertNil(DialPolicy.parse("nan")); XCTAssertNil(DialPolicy.parse("inf"))
    XCTAssertNil(DialPolicy.parse(""))
  }
  func testClampsAndWrites() throws {
    var d = try slider()
    XCTAssertEqual(try d.set(5, now: 0), .write(1))
    XCTAssertEqual(try d.set(-3, now: 1), .write(0))
    XCTAssertThrowsError(try d.set(.nan, now: 2))
  }
  func testRateLimitCoalescesAndEndFlushes() throws {
    var d = try slider()
    XCTAssertEqual(try d.set(0.6, now: 0), .write(0.6))
    XCTAssertEqual(try d.set(0.7, now: 0.01), .deferred(0.7))
    XCTAssertEqual(try d.set(0.8, now: 0.02), .deferred(0.8))
    XCTAssertEqual(d.end(now: 0.03), 0.8)           // only the latest value lands
    XCTAssertNil(d.end(now: 0.04))
    var e = try slider()
    var writes = 0
    for i in 0..<100 { if case .write = try e.set(Double(i % 2), now: Double(i) * 0.001) { writes += 1 } }
    XCTAssertLessThanOrEqual(writes, 2)             // 100 ms of input: ≤ 15/s
    XCTAssertEqual(try e.set(0.3, now: 0.2), .write(0.3))
  }
  func testTextFieldWritesOnReleaseOnly() throws {
    var d = try slider("AXTextField", lo: 8, hi: 72, orig: 20)
    XCTAssertEqual(try d.set(100, now: 0), .deferred(72))
    XCTAssertEqual(try d.set(30, now: 5), .deferred(30))
    XCTAssertEqual(d.end(now: 6), 30)
    var u = try slider("AXTextField", lo: 8, hi: 72, orig: 20)
    _ = try u.set(20, now: 0)
    XCTAssertNil(u.end(now: 1))                      // unchanged: no write
  }
  func testRevert() throws {
    var d = try slider()
    XCTAssertNil(d.revert())                          // nothing written
    _ = try d.set(0.9, now: 0)
    XCTAssertEqual(d.revert(), 0.5)
    XCTAssertNil(d.end(now: 1))
    var t = try slider("AXTextField", lo: 8, hi: 72, orig: 20)
    _ = try t.set(40, now: 0)
    XCTAssertNil(t.revert())                          // never written, pending dropped
    XCTAssertNil(t.end(now: 1))
  }
  func testStale() throws {
    let d = try slider()
    XCTAssertFalse(d.isStale(role: "AXSlider", frame: DialFrame(0, 0, 100, 20)))
    XCTAssertTrue(d.isStale(role: "AXSlider", frame: DialFrame(1, 0, 100, 20)))
    XCTAssertTrue(d.isStale(role: "AXTextField", frame: DialFrame(0, 0, 100, 20)))
    XCTAssertTrue(d.isStale(role: "AXSlider", frame: nil))
  }
}
