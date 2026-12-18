import XCTest
@testable import SpikeCore

final class LiveVerifierTests: XCTestCase {
  let win = CGRect(x: 100, y: 100, width: 400, height: 300)
  func read(id: UInt32 = 7, frame: CGRect? = nil, roles: [(Int, String)] = [(1, "AXButton"), (2, "AXTextField")], kids: Int = 0) -> LiveAXRead<Int> {
    LiveAXRead(windowID: id, frame: frame ?? win, elements: roles.map { (handle: $0.0, role: $0.1) }, childSurfaces: kids)
  }
  let eq: (Int, Int) -> Bool = { $0 == $1 }

  func testCoherentPasses() {
    XCTAssertNil(LiveVerifier.coherence(before: read(), sampleWindowFrame: win.offsetBy(dx: 0.5, dy: -1), after: read(), same: eq))
  }
  func testWindowIdentityChange() {
    XCTAssertEqual(LiveVerifier.coherence(before: read(), sampleWindowFrame: win, after: read(id: 8), same: eq), .incoherent)
  }
  func testFrameMovedBetweenReads() {
    XCTAssertEqual(LiveVerifier.coherence(before: read(), sampleWindowFrame: win, after: read(frame: win.offsetBy(dx: 5, dy: 0)), same: eq), .incoherent)
  }
  func testSampleFrameDisagrees() {
    XCTAssertEqual(LiveVerifier.coherence(before: read(), sampleWindowFrame: win.offsetBy(dx: 0, dy: 3), after: read(), same: eq), .incoherent)
  }
  func testElementOrderOrIdentityChange() {
    XCTAssertEqual(LiveVerifier.coherence(before: read(), sampleWindowFrame: win, after: read(roles: [(2, "AXTextField"), (1, "AXButton")]), same: eq), .incoherent)
    XCTAssertEqual(LiveVerifier.coherence(before: read(), sampleWindowFrame: win, after: read(roles: [(1, "AXButton")]), same: eq), .incoherent)
    XCTAssertEqual(LiveVerifier.coherence(before: read(), sampleWindowFrame: win, after: read(roles: [(1, "AXButton"), (2, "AXCheckBox")]), same: eq), .incoherent)
  }
  func testNewSheetIsModalInsertedEvenIfOtherThingsChanged() {
    XCTAssertEqual(LiveVerifier.coherence(before: read(), sampleWindowFrame: win, after: read(roles: [], kids: 1), same: eq), .modalInserted)
  }
  func testExistingSheetIsNotNew() {
    XCTAssertNil(LiveVerifier.coherence(before: read(kids: 1), sampleWindowFrame: win, after: read(kids: 1), same: eq))
  }

  // MARK: revalidate
  let entry = LiveEntry(handle: 1, role: "AXButton", frame: CGRect(x: 150, y: 150, width: 60, height: 30))
  func live(handle: Int? = 1, role: String = "AXButton", enabled: Bool = true, frame: CGRect? = CGRect(x: 150, y: 150, width: 60, height: 30)) -> LiveElementRead<Int> {
    LiveElementRead(handle: handle, role: role, enabled: enabled, frame: frame, windowFrame: CGRect(x: 100, y: 100, width: 400, height: 300))
  }
  func code(_ r: Result<LiveResolved<Int>, Refusal>) -> String? { if case .failure(let e) = r { return e.code }; return nil }

  func testRevalidateOk() {
    guard case .success(let r) = LiveVerifier.revalidate(entry, live: live(frame: CGRect(x: 150.5, y: 149.5, width: 60, height: 30)), exempt: [], same: eq) else { return XCTFail() }
    XCTAssertEqual(r.point.x, 180.5, accuracy: 0.01)
  }
  func testRevalidateRefusals() {
    XCTAssertEqual(code(LiveVerifier.revalidate(entry, live: nil, exempt: [], same: eq)), "target_gone")
    XCTAssertEqual(code(LiveVerifier.revalidate(entry, live: live(handle: nil), exempt: [], same: eq)), "target_gone")
    XCTAssertEqual(code(LiveVerifier.revalidate(entry, live: live(handle: 2), exempt: [], same: eq)), "element_changed")
    XCTAssertEqual(code(LiveVerifier.revalidate(entry, live: live(role: "AXLink"), exempt: [], same: eq)), "role_changed")
    XCTAssertEqual(code(LiveVerifier.revalidate(entry, live: live(enabled: false), exempt: [], same: eq)), "disabled")
    XCTAssertEqual(code(LiveVerifier.revalidate(entry, live: live(frame: entry.frame.offsetBy(dx: 3, dy: 0)), exempt: [], same: eq)), "moved")
  }
  /// The same node, same place, whose label or value changed while the cue was up is not what was approved.
  func testRevalidateRefusesChangedContent() {
    let shown = LiveEntry(handle: 1, role: "AXButton", frame: CGRect(x: 150, y: 150, width: 60, height: 30),
                          signature: LiveEntry<Int>.signature(label: "Save", value: nil, enabled: true, secure: false))
    func read(_ label: String, value: String? = nil) -> LiveElementRead<Int> {
      LiveElementRead(handle: 1, role: "AXButton", enabled: true, frame: shown.frame,
                      windowFrame: CGRect(x: 100, y: 100, width: 400, height: 300),
                      signature: LiveEntry<Int>.signature(label: label, value: value, enabled: true, secure: false))
    }
    XCTAssertNil(code(LiveVerifier.revalidate(shown, live: read("Save"), exempt: [], same: eq)))
    XCTAssertEqual(code(LiveVerifier.revalidate(shown, live: read("Delete draft"), exempt: [], same: eq)), "content_changed")
    XCTAssertEqual(code(LiveVerifier.revalidate(shown, live: read("Save", value: "1"), exempt: [], same: eq)), "content_changed")
    // A secure field's value never takes part, so it can neither leak nor trip the check.
    XCTAssertEqual(LiveEntry<Int>.signature(label: "Password", value: "hunter2", enabled: true, secure: true),
                   LiveEntry<Int>.signature(label: "Other", value: "x", enabled: true, secure: true))
  }
  func testRevalidateOutsideWindow() {
    let e = LiveEntry(handle: 1, role: "AXButton", frame: CGRect(x: 480, y: 150, width: 60, height: 30))
    XCTAssertEqual(code(LiveVerifier.revalidate(e, live: live(frame: e.frame), exempt: [], same: eq)), "outside_window")
  }
  func testRevalidateUnderIsland() {
    let island = CGRect(x: 160, y: 140, width: 20, height: 20)
    XCTAssertEqual(code(LiveVerifier.revalidate(entry, live: live(), exempt: [island], same: eq)), "island_area")
    let far = CGRect(x: 0, y: 0, width: 20, height: 20)
    XCTAssertNil(code(LiveVerifier.revalidate(entry, live: live(), exempt: [far], same: eq)))
  }
}
