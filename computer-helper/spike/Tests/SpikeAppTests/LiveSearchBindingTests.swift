#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
import SpikeCore
@testable import SpikeApp

final class LiveSearchBindingTests: XCTestCase {
  func testASecondNamedFieldDoesNotDisableTheFirstOrConfuseEqualNames() {
    let bounds = CGRect(x:0,y:40,width:500,height:400)
    func field(_ label: String, _ index: Int) -> LiveNode<Int> {
      LiveNode(role:"AXTextField",label:label,value:"",frame:CGRect(x:10,y:50+40*index,width:90,height:20),handle:index)
    }
    let a = field("Subject",1), b = field("Message",2)
    let cases: [([LiveNode<Int>],[Int])] = [
      ([a,b],[1,2]), ([a,b,field("  message ",3)],[1]), ([a,a,b],[2]),
      ([a,field("Else",1),b],[2]), ([a,field("",2)],[1]),
      ([field(String(repeating:"A",count:121),1),field(String(repeating:"A",count:120)+"B",2)],[])
    ]
    for (nodes,expected) in cases {
      XCTAssertEqual(LiveWebField.candidates(nodes,in:bounds).map(\.handle),expected)
    }
  }

  func testOnlyTheExactDocumentPathCanScheduleASecondWebFieldRead() {
    func path(_ parents:[Int:Int], deny:Int = -1) -> [Int]? {
      LiveWebField.path(from:0,to:4,parent:{ parents[$0] },group:{ $0 != deny })
    }
    XCTAssertEqual(path([0:1,1:2,2:4]),[1,2])
    XCTAssertNil(path([0:1,1:2,2:4],deny:2))
    XCTAssertNil(path([0:1,1:2,2:1]))
    XCTAssertNil(path([0:1,1:0]))
    XCTAssertNil(path([0:1,1:2]))
    XCTAssertNil(path([0:3,3:9]))
  }
  func testWebFieldHitRequiresTwoDirectReadsWithoutReplayingAnEffect() {
    typealias Hit = LiveWebField.Hit
    func run(_ series: [Hit], cancel: Bool = false, mismatch: Bool = false) -> (Bool,Int,Int) {
      var hits = series, pauses = 0, checks = 0
      do {
        try LiveWebField.confirm(read:{ hits.isEmpty ? .blocked : hits.removeFirst() }, check:{
          if cancel && pauses > 0 { throw Refusal("stale") }
        }, pause:{ pauses += 1 }, validate:{
          checks += 1
          if mismatch { throw Refusal("changed") }
        })
        return (true,pauses,checks)
      } catch { return (false,pauses,checks) }
    }
    let delayed = run([.ancestor,.field,.field])
    XCTAssertTrue(delayed.0)
    XCTAssertEqual(delayed.1,1)
    XCTAssertEqual(delayed.2,1)
    XCTAssertTrue(run([.field,.field]).0)
    XCTAssertFalse(run([.field,.blocked]).0)
    XCTAssertFalse(run([.field,.ancestor,.field]).0)
    XCTAssertFalse(run([.ancestor,.ancestor,.field]).0)
    XCTAssertFalse(run([.blocked,.field,.field]).0)
    XCTAssertFalse(run([.ancestor,.field,.field],cancel:true).0)
    XCTAssertFalse(run([.ancestor,.field,.field],mismatch:true).0)
  }

  func testPlaceholderOnlyNamesUnnamedUnprotectedTextControls() {
    func read(_ role: String, _ title: String?, _ description: String?, subrole: String = "") -> String {
      LiveProjector.label(role:role,subrole:subrole,title:title,description:description,
        placeholder:{ "search" })
    }
    XCTAssertEqual(read("AXComboBox","",""),"search")
    XCTAssertEqual(read("AXTextField",nil,nil),"search")
    XCTAssertEqual(read("AXComboBox","Site",""),"Site")
    XCTAssertEqual(read("AXComboBox","","Query"),"Query")
    XCTAssertEqual(read("AXButton","",""),"")
    XCTAssertEqual(read("AXTextField","","",subrole:"AXSecureTextField"),"")
    XCTAssertEqual(read("AXSecureTextField","",""),"")
    let old = LiveExact(role:"AXComboBox",subrole:"",label:"search",value:"",enabled:true,title:"",description:"")
    var field = LiveHelperBackend.FieldKind(role:"AXComboBox",subrole:"",enabled:true,editable:true,
      title:"",description:"",fallbackLabel:Array("search".utf16))
    XCTAssertTrue(field.agrees(old))
    field.fallbackLabel = Array("message".utf16)
    XCTAssertFalse(field.agrees(old))
  }
  private func binding(duplicate: Bool = false, enabled: Bool = true, role: String = "AXTextField") throws -> LiveSearchBinding? {
    let field: [String: Any] = ["ref": "e1", "role": role, "label": "Search", "enabled": true,
      "frame": [1, 2, 30, 12], "value": "café", "actions": []]
    let button: [String: Any] = ["ref": "e2", "role": "AXButton", "label": "Search", "enabled": enabled,
      "frame": [35, 2, 12, 12], "actions": ["press"]]
    let json: [String: Any] = ["view": 7, "scene": 1, "app": "App", "window_title": "Window",
      "image_size": [100, 100], "elements": duplicate ? [field, field, button] : [field, button]]
    return LiveSearchBinding(try JSONDecoder().decode(LiveObservation.self, from: JSONSerialization.data(withJSONObject: json)))
  }

  func testSameQueryAndViewRequiredEvenWhenTheButtonDidNotChange() throws {
    let bound = try XCTUnwrap(binding())
    try bound.check(.click(ref: "e2"), view: 7) { ref in XCTAssertEqual(ref, "e1"); return "café" }
    for value: String? in [nil, "", "other", "café suffix", "cafe\u{301}"] {
      XCTAssertThrowsError(try bound.check(.click(ref: "e2"), view: 7) { _ in value })
    }
    XCTAssertThrowsError(try bound.check(.click(ref: "e2"), view: 8) { _ in XCTFail(); return "café" })
    try bound.check(.click(ref: "e9"), view: 7) { _ in XCTFail(); return nil }
    try bound.check(.replace(ref: "e1", text: "other"), view: 7) { _ in XCTFail(); return nil }
  }

  func testChangingQueryDuringHoverPreventsThePress() throws {
    let bound = try XCTUnwrap(binding())
    var query = "café"
    var downs = 0
    func stillOpen() throws { try bound.check(.click(ref: "e2"), view: 7) { _ in query } }
    try stillOpen()
    XCTAssertThrowsError(try Input.pointerClick(count: 1, move: { query = "changed" }, beforePress: {
      try LiveHelperBackend.lastCheck(.foreground, stillOpen: stillOpen, targetInFront: { true })
    }, press: { _ in downs += 1 }, release: { _ in XCTFail() }, pause: { _ in }))
    XCTAssertEqual(downs, 0)
  }

  func testOnlyOneEnabledSearchPairBinds() throws {
    XCTAssertNil(try binding(duplicate: true))
    XCTAssertNil(try binding(enabled: false))
    XCTAssertNil(try binding(role: "AXStaticText"))
    XCTAssertNotNil(try binding(role: "AXSearchField"))
  }
}
#endif
