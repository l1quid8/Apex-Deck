#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
import AppKit
import SpikeCore
@testable import SpikeApp

final class InventoryCountTests: XCTestCase {
  func testLateWindowCheckDoesNotOutliveTheEditorOrDeliveryGate() {
    enum Interrupted: Error { case stop }
    let caret = NSRange(location:4,length:0)
    for mode in ["stable","moved","changed","blurred","membership","stop","takeover"] {
      var state: ApexDriver.State? = .init(value:"Plan",selection:caret)
      var open = true, reads = 0
      let action = LiveDocumentAttempt()
      func gate() throws { if !open { throw Interrupted.stop } }
      do {
        try LiveDocumentWindow.confirmEditor(value:"Plan",range:caret,gate:gate,members:{
          if mode == "moved" { state = .init(value:"Plan",selection:NSRange(location:0,length:0)) }
          if mode == "changed" { state = .init(value:"Done",selection:caret) }
          if mode == "blurred" { state = nil }
          if mode == "stop" { open = false }
          return mode != "membership"
        },focused:{
          reads += 1
          if mode == "takeover" { open = false }
          return state
        })
        try action.set(gate:gate) { .success }
      } catch { XCTAssertNotEqual(mode,"stable") }
      XCTAssertEqual(action.sent,mode=="stable",mode)
      XCTAssertEqual(reads,["membership","stop"].contains(mode) ? 0:1,mode)
    }
  }

  func testFinalMembershipReadCannotUseTheEarlierCountOrAReplacedPeer() {
    func valid(_ after: [Int]?, _ total: Int? = 3, ordered: Bool = true, elapsed: Double = 0.02) -> Bool {
      LiveInventoryCount.matches(3,original:[1,2,3],ordered:ordered,deadline:10,now:{ 9.9 + elapsed },
        total:{ total },members:{ after })
    }
    XCTAssertTrue(valid([1,2,3]))
    XCTAssertTrue(valid([2,1,3],ordered:false))
    XCTAssertFalse(valid([2,1,3]))
    XCTAssertFalse(valid([1,2,4],ordered:false))
    XCTAssertFalse(valid([1,1,3],ordered:false))
    XCTAssertFalse(LiveInventoryCount.matches(3,original:[1,1,2],ordered:false,deadline:1,
      now:{ 0 },total:{ 3 },members:{ [1,2,3] }))
    XCTAssertFalse(valid([1,2,3],4))
    XCTAssertFalse(valid([1,2,3],nil))
    XCTAssertFalse(valid([1,2]))
    XCTAssertFalse(valid(nil))
    XCTAssertFalse(valid([1,2,3],elapsed:0.11))
    var clock = 1.0
    XCTAssertFalse(LiveInventoryCount.matches(3,original:[1,2,3],ordered:true,deadline:2,
      now:{ clock },total:{ 3 },members:{ clock = 2.01; return [1,2,3] }))
  }

  func testWindowCountRestrictsOnlyNamedFocusAndAppend() throws {
    let focus: [String:Any] = ["kind":"focus","name":"Plan.txt","window_count":2]
    let add: [String:Any] = ["kind":"append","name":"Plan.txt","text":"more","window_count":2]
    let named = try XCTUnwrap(LiveDocumentOperation(focus)?.name)
    XCTAssertEqual(named,LiveDocumentOperation(add)?.name)
    XCTAssertNotEqual(named,LiveDocumentName("Plan.txt"))
    XCTAssertEqual(LiveDocumentOperation(add)?.requiresSingleRange,true)
    var different = add
    different["window_count"] = 3
    XCTAssertNotEqual(named,LiveDocumentOperation(different)?.name)
    let file = URL(fileURLWithPath:"/tmp/Plan.txt"), other = URL(fileURLWithPath:"/tmp/Other.txt")
    XCTAssertEqual(LiveDocumentWindow.unique(named,files:[file,other],count:2),0)
    XCTAssertNil(LiveDocumentWindow.unique(named,files:[file],count:1))
    XCTAssertNil(LiveDocumentWindow.unique(named,files:[file,nil],count:2))
    XCTAssertNil(LiveDocumentWindow.unique(named,files:[file,other],count:3))
    XCTAssertNil(LiveDocumentWindow.unique(named,files:[file,other,URL(fileURLWithPath:"/tmp/More.txt")],count:3))
  }

  func testCountIsAnExactClosedIntegerField() {
    let invalid: [Any] = [false,true,NSNull(),0,1,-2,65,2.0,2.5,"2",[],["count":2]]
    for n in invalid {
      XCTAssertNil(LiveTabTitle(["title":"City","tab_count":n]))
      XCTAssertNil(LiveDocumentOperation(["kind":"focus","name":"File.txt","window_count":n]))
    }
    XCTAssertNil(LiveDocumentOperation(["kind":"focus","name":"Plan.txt","window_count":13]))
    XCTAssertNotNil(LiveDocumentOperation(["kind":"focus","name":"Plan.txt","window_count":12]))
    XCTAssertNotNil(LiveTabTitle(["title":"City","tab_count":64]))
    XCTAssertNil(LiveDocumentOperation(["kind":"save","window_count":2]))
    XCTAssertNil(LiveDocumentOperation(["kind":"append","name":"Notes.txt","text":"a","tab_count":2]))
    XCTAssertNil(LiveDocumentOperation(["kind":"focus","name":"File.txt","window_count":2,"x":1]))
    XCTAssertNil(LiveTabTitle(["title":"City","tab_count":2,"disposition":"new_active"]))
    XCTAssertNil(LiveTabTitle(["title":"City","window_count":2]))
  }

  func testTabCountAndSameSizedReplacement() throws {
    typealias Strip = LiveTabStrip<Int>
    let goal = try XCTUnwrap(LiveTabTitle(["title":"City","tab_count":3]))
    XCTAssertNotEqual(goal,LiveTabTitle(["title":"City"]))
    func strip(_ ids:[Int],_ selected:Int = 0) -> Strip? {
      let titles = ["Start","City","A","B"]
      let buttons = ids.enumerated().map { i,element in
        Strip.Button(handle:element,label:titles[i],selected:selected==i,
          frame:CGRect(x:i*120,y:25,width:120,height:36))
      }
      return Strip(goal:goal,buttons:buttons,pageTitle:titles[selected],metrics:false)
    }
    let proof = try XCTUnwrap(strip([1,2,3]))
    XCTAssertNil(strip([1,2]))
    XCTAssertNil(strip([1,2,3,4]))
    XCTAssertFalse(proof.matches(try XCTUnwrap(strip([9,2,3])),afterPress:false))
    XCTAssertFalse(proof.matches(try XCTUnwrap(strip([1,2,4],1)),afterPress:true))
    XCTAssertTrue(proof.matches(try XCTUnwrap(strip([1,2,3],1)),afterPress:true))
  }
}
#endif
