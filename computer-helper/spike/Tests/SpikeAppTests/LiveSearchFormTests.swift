#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore
import XCTest
@testable import SpikeApp

final class LiveSearchFormTests: XCTestCase {
  func testSharedNativeSearchOwnerRejectsSiblingFormsAndReparenting() throws {
    typealias Owner = LiveSearchOwner<Int>
    var parents = [1:3,3:4,4:5,2:5,5:6,6:7,7:9]
    var roles = [3:"",4:"",5:"",6:"AXLandmarkSearch",7:"AXLandmarkBanner"]
    var branches = [4,2]
    func read() -> Owner? {
      Owner(field:1,button:2,area:9,parent:{parents[$0]},group:{roles[$0]},
        children:{ $0 == 5 ? branches : nil })
    }
    let original = try XCTUnwrap(read())
    XCTAssertEqual(original,read())
    branches = [4,2,8]
    XCTAssertNil(read())
    branches = [4,2]
    roles[6] = ""
    XCTAssertNil(read())
    roles[6] = "AXLandmarkSearch"
    roles[4] = "AXLandmarkForm"
    XCTAssertNil(read())
    roles[4] = ""
    parents[2] = 8
    parents[8] = 6
    roles[8] = "AXLandmarkSearch"
    XCTAssertNil(read())
    roles[8] = ""
    XCTAssertNil(read())
    parents[2] = 5
    parents[1] = 8
    parents[8] = 4
    XCTAssertNotEqual(original,try XCTUnwrap(read()))
    parents[8] = 1
    XCTAssertNil(read())
    parents[8] = 4
    roles[8] = nil
    XCTAssertNil(read())
    parents[1] = 3
    roles[5] = "AXLandmarkForm"
    XCTAssertNotEqual(original,try XCTUnwrap(read()))
  }

  func testPrivateQueryProjectionRetainsTheRealSelectionTargetAndHidesTheOriginalQuery() throws {
    let bounds = CGRect(x:0,y:0,width:900,height:600)
    let field = LiveNode(role:"AXSearchField",label:"private prior query",value:"private prior query",
      frame:CGRect(x:100,y:100,width:150,height:22),handle:1)
    let button = LiveNode(role:"AXButton",label:"Search",value:"extra",frame:CGRect(x:270,y:100,width:45,height:22),
      actions:["AXPress"],handle:2)
    let form = try XCTUnwrap(LiveSearchForm([field,button],bounds:bounds,owner:{ f,b in
      LiveSearchOwner(field:f,button:b,area:99,parent:{ _ in 10 },
        group:{ _ in "AXLandmarkSearch" },children:{ _ in [f,b] })
    }))
    let geometry = try LiveGeometry.virtual(windowFrame:bounds,generation:1)
    let nodes = [button,field]
    let (obs,entries) = try XCTUnwrap(form.privateProjection(nodes,view:1,scene:4,app:"Browser",geometry:geometry,after:nil))
    let encoded = String(decoding:try JSONEncoder().encode(obs),as:UTF8.self)
    XCTAssertFalse(encoded.contains("private prior query"))
    XCTAssertFalse(encoded.contains("extra"))
    XCTAssertTrue(obs.windowTitle.isEmpty)
    XCTAssertEqual(obs.elements.count,2)
    XCTAssertTrue(obs.elements.allSatisfy{ $0.value == nil && $0.label == "Search" })
    XCTAssertEqual(entries["e1"]?.handle,2)
    XCTAssertEqual(entries["e2"]?.handle,1)
    XCTAssertEqual(entries["e2"]?.exact?.value,Array("private prior query".utf16))
    XCTAssertNil(form.privateProjection([field],view:1,scene:4,app:"Browser",geometry:geometry,after:nil))
    XCTAssertNil(form.privateProjection(nodes+[field],view:1,scene:4,app:"Browser",geometry:geometry,after:nil))
    XCTAssertNil(form.privateProjection(nodes,view:1,scene:4,app:"Browser",geometry:geometry,after:"wrong"))
    let (next,_) = try XCTUnwrap(form.privateProjection(nodes,view:1,scene:4,app:"Browser",
      geometry:geometry,after:"private prior query"))
    XCTAssertEqual(LiveSearchBinding(next)?.field,"e2")
    XCTAssertEqual(LiveSearchBinding(next)?.button,"e1")
    XCTAssertEqual(LiveSearchBinding(next)?.query,"private prior query")
  }

  func testExactOriginalControlsAndFocusedQuerySurviveOnlyTheExpectedFieldResize() throws {
    typealias Node = LiveNode<Int>
    let frame = CGRect(x:0,y:0,width:640,height:480)
    let input = Node(role:"AXComboBox",label:"Search",value:"",frame:CGRect(x:11,y:10,width:130,height:22),
      actions:["AXPress"],handle:1)
    let button = Node(role:"AXButton",label:"Search",frame:CGRect(x:146,y:10,width:51,height:22),
      actions:["AXPress"],handle:2)
    func form(_ nodes:[Node], landmark: Int = 10) -> LiveSearchForm<Int>? {
      .init(nodes,bounds:frame,owner:{ f,b in
        LiveSearchOwner(field:f,button:b,area:99,parent:{ _ in landmark },
          group:{ _ in "AXLandmarkSearch" },children:{ _ in [f,b] })
      })
    }
    let old = try XCTUnwrap(form([input,button]))
    let geometry = try LiveGeometry.virtual(windowFrame:frame,generation:1)
    let pair = [input,button]
    XCTAssertNil(old.privateProjection(pair,view:1,scene:1,app:"Browser",geometry:geometry,after:nil))
    XCTAssertNil(old.privateProjection(pair,view:1,scene:1,app:"Browser",geometry:geometry,after:"",blankHome:true))
    XCTAssertNotNil(old.privateProjection(pair,view:1,scene:1,app:"Browser",geometry:geometry,after:nil,blankHome:true))
    var next = input
    next.value = "caf\u{e9}"
    next.focused = true
    next.frame?.size.width -= 19
    let ready = try XCTUnwrap(form([next,button]))
    XCTAssertNil(ready.privateProjection([next,button],view:1,scene:1,app:"Browser",geometry:geometry,after:nil,blankHome:true))
    XCTAssertTrue(ready.follows(old,query:"caf\u{e9}"))
    XCTAssertNil(LiveSearchForm([next,button],bounds:frame,owner:{ _,_ in nil }))
    XCTAssertFalse(try XCTUnwrap(form([next,button],landmark:11)).follows(old,query:"caf\u{e9}"))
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
