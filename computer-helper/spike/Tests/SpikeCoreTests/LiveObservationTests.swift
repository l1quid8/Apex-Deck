import XCTest
@testable import SpikeCore

final class LiveObservationTests: XCTestCase {
  let frame = CGRect(x: 0, y: 0, width: 200, height: 100)
  func geo() throws -> LiveGeometry { try LiveGeometry(windowFrame: frame, scale: 1, imageSize: IntSize(200, 100), generation: 1) }
  func node(_ role: String, _ label: String, at x: CGFloat = 10, value: String? = nil, subrole: String = "", handle: Int = 0) -> LiveNode<Int> {
    LiveNode(role: role, subrole: subrole, label: label, value: value, frame: CGRect(x: x, y: 10, width: 40, height: 20),
             actions: ["AXPress", "AXWeird"], handle: handle)
  }

  func testEncodesExactKeysWithExplicitNulls() throws {
    let (obs, _) = LiveObservationBuilder.build(view: 21, scene: 4, app: "Calculator", windowTitle: "Calculator",
      geometry: try geo(), nodes: [node("AXButton", "7")], image: nil)
    let enc = JSONEncoder(); enc.outputFormatting = [.sortedKeys]
    let json = String(data: try enc.encode(obs), encoding: .utf8)!
    XCTAssertEqual(json, #"{"app":"Calculator","elements":[{"actions":["press"],"enabled":true,"frame":[10,10,40,20],"label":"7","ref":"e1","role":"AXButton","value":null}],"image":null,"image_size":[200,100],"scene":4,"view":21,"window_title":"Calculator","withheld":null}"#)
  }

  func testAllowListAndRefsAreSequential() throws {
    let nodes = [node("AXGroup", "g"), node("AXButton", "a", handle: 1), node("AXWindow", "w"), node("AXLink", "b", handle: 2)]
    let (obs, table) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(), nodes: nodes, image: nil)
    XCTAssertEqual(obs.elements.map(\.ref), ["e1", "e2"])
    XCTAssertEqual(table["e2"]?.handle, 2)
  }

  func testOffscreenNodesDropped() throws {
    let nodes = [node("AXButton", "in"), node("AXButton", "out", at: 500)]
    let (obs, _) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(), nodes: nodes, image: nil)
    XCTAssertEqual(obs.elements.count, 1)
  }

  func testCapsAt400() throws {
    let nodes = (0..<450).map { node("AXButton", "b\($0)", handle: $0) }
    let (obs, table) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(), nodes: nodes, image: nil)
    XCTAssertEqual(obs.elements.count, 400); XCTAssertEqual(obs.elements.last?.ref, "e400"); XCTAssertEqual(table.count, 400)
  }

  func testSanitizing() {
    XCTAssertEqual(LiveText.clean("a\u{0}b\nc\u{7}d\u{2028}e"), "abcde")
    XCTAssertEqual(LiveText.clean(String(repeating: "x", count: 300)).count, 120)
    XCTAssertEqual(LiveText.clean("  hi  "), "hi")
  }

  func testSecureFieldRedacted() throws {
    let n = node("AXTextField", "Password", value: "hunter2", subrole: "AXSecureTextField")
    let old = node("AXSecureTextField", "Pin", at: 60, value: "1234")
    let (obs, _) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(), nodes: [n, old], image: nil)
    for e in obs.elements { XCTAssertEqual(e.label, "secure field"); XCTAssertNil(e.value); XCTAssertEqual(e.role, "AXTextField") }
    let json = String(data: try JSONEncoder().encode(obs), encoding: .utf8)!
    XCTAssertFalse(json.contains("hunter2")); XCTAssertFalse(json.contains("1234"))
  }

  func testWithheldEmptiesElementsAndImage() throws {
    let (obs, table) = LiveObservationBuilder.build(view: 2, scene: 1, app: "A", windowTitle: "T", geometry: try geo(),
      nodes: [node("AXButton", "x")], image: LiveImage(base64: "AAAA"), withheld: .modalInserted)
    XCTAssertTrue(obs.elements.isEmpty); XCTAssertNil(obs.image); XCTAssertTrue(table.isEmpty)
    XCTAssertEqual(obs.withheld, .modalInserted)
    let json = String(data: try JSONEncoder().encode(obs), encoding: .utf8)!
    XCTAssertTrue(json.contains(#""withheld":"modal_inserted""#))
  }

  func testViewTableLatestOnly() throws {
    var t = ViewTable<Int>()
    let e = LiveEntry(handle: 9, role: "AXButton", frame: frame)
    XCTAssertThrowsError(try t.resolve(ref: "e1", view: 0))
    try t.install(view: 5, geometry: nil, entries: ["e1": e])
    XCTAssertEqual(try t.resolve(ref: "e1", view: 5).handle, 9)
    XCTAssertThrowsError(try t.resolve(ref: "e1", view: 4)) { XCTAssertEqual(($0 as? Refusal)?.code, "stale") }
    XCTAssertThrowsError(try t.resolve(ref: "e2", view: 5)) { XCTAssertEqual(($0 as? Refusal)?.code, "unknown_ref") }
    XCTAssertThrowsError(try t.install(view: 5, geometry: nil, entries: [:]))
    try t.install(view: 6, geometry: nil, entries: [:])
    XCTAssertThrowsError(try t.resolve(ref: "e1", view: 5))
    XCTAssertThrowsError(try t.resolve(ref: "e1", view: 6))
  }

  func testImageEncodedAndNeverNullWhenGiven() throws {
    let (obs, _) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(), nodes: [LiveNode<Int>](), image: LiveImage(base64: "QQ=="))
    let json = String(data: try JSONEncoder().encode(obs), encoding: .utf8)!
    XCTAssertTrue(json.contains(#""image":{"#) && json.contains(#""format":"jpeg""#))
  }
}
