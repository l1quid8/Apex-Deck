#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore
import XCTest
@testable import SpikeApp

final class LiveSearchFormTests: XCTestCase {
  func testExactOriginalControlsAndFocusedQuerySurviveOnlyTheExpectedFieldResize() throws {
    typealias Node = LiveNode<Int>
    let frame = CGRect(x:0,y:0,width:640,height:480)
    let input = Node(role:"AXComboBox",label:"Search",value:"",frame:CGRect(x:11,y:10,width:130,height:22),
      actions:["AXPress"],handle:1)
    let button = Node(role:"AXButton",label:"Search",frame:CGRect(x:146,y:10,width:51,height:22),
      actions:["AXPress"],handle:2)
    func form(_ nodes:[Node]) -> LiveSearchForm<Int>? { .init(nodes,bounds:frame) }
    let old = try XCTUnwrap(form([input,button]))
    var next = input
    next.value = "caf\u{e9}"
    next.focused = true
    next.frame?.size.width -= 19
    let ready = try XCTUnwrap(form([next,button]))
    XCTAssertTrue(ready.follows(old,query:"caf\u{e9}"))
    XCTAssertFalse(ready.follows(old,query:"cafe\u{301}"))
    XCTAssertFalse(ready.follows(old,query:"caf\u{e9} "))
    XCTAssertNil(form([input,next,button]))
    XCTAssertNil(form([next,button,button]))
    let changes: [(inout Node,inout Node) -> Void] = [
      { f,_ in f.handle = 3 },{ _,b in b.handle = 3 },{ f,_ in f.focused = false },
      { f,_ in f.subrole = "AXSecureTextField" },{ f,_ in f.value = "different" },
      { f,_ in f.frame?.origin.y += 1 },{ f,_ in f.frame?.size.width += 20 },
      { _,b in b.titleRead = "other" },{ _,b in b.enabledRead = nil },
      { _,b in b.frame?.origin.x -= 40 },{ _,b in b.actions = [] },{ _,b in b.focused = true }
    ]
    for mutate in changes {
      var field = next, submit = button
      mutate(&field,&submit)
      let altered = form([field,submit])
      XCTAssertNotEqual(ready,altered)
      XCTAssertNotEqual(altered?.follows(old,query:"caf\u{e9}"),true)
    }
  }
}
#endif
