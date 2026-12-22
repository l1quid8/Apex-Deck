#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore
import XCTest
@testable import SpikeApp

final class LiveTabLinkTests: XCTestCase {
  typealias Link = LiveTabLink<Int>
  typealias Node = LiveNode<Int>
  let frame = CGRect(x:0,y:50,width:800,height:550)
  let source = "https://example.org/list?q=book"
  let target = "https://example.org/book?id=2"
  let label = "River Café"

  func testOnlyOneExactVisibleEnabledNativeLinkWithItsOwnAddress() throws {
    let goal = try XCTUnwrap(LiveTabTitle(["title":label,"disposition":"new_active"]))
    let other = try XCTUnwrap(LiveTabTitle(["title":label]))
    let page = try XCTUnwrap(LiveWebProof.Page(URL(string:source),revision:1))
    let node = Node(role:"AXLink",label:label,frame:CGRect(x:17,y:99,width:125,height:23),
      actions:["AXPress"],handle:2)
    func link(_ nodes:[Node], _ href:String? = nil, title:String? = nil, request:LiveTabTitle? = nil,
      blocked:Bool = false) -> Link? {
      Link(request ?? goal,origin:page,bounds:frame,nodes:nodes,
        proof:{ _ in LiveWebProof(origin:page,link:URL(string:href ?? target),title:title) },
        safe:{ _ in !blocked })
    }
    let original = try XCTUnwrap(link([node]))
    XCTAssertEqual(original,link([node]))
    XCTAssertNil(link([node],request:other))
    XCTAssertNil(link([node],blocked:true))
    XCTAssertNil(link([node],source))
    XCTAssertNil(link([node],"https://external.example.org/test"))
    XCTAssertNil(link([node],"file:///test"))
    XCTAssertNil(link([node],"https://example.org/test#part"))
    XCTAssertNotEqual(link([node],target+"0"),original)
    XCTAssertNil(link([node,node]))
    var suffix = node
    suffix.handle = 7
    suffix.label += " 5 minutes"
    XCTAssertNil(link([suffix]))
    XCTAssertNotNil(link([suffix],title:label))
    XCTAssertNil(link([node,suffix],title:label))
    XCTAssertNil(link([suffix],title:"River"))
    let changes:[(inout Node)->Void] = [
      { $0.label = "River Cafe\u{301}" }, { $0.label += "s" }, { $0.subrole = "AXPassword" },
      { $0.role = "AXButton" }, { $0.enabledRead = nil }, { $0.enabled = false },
      { $0.actions = ["AXShowMenu"] }, { $0.frame = .zero }, { $0.frame?.origin.y = 45 }
    ]
    for change in changes {
      var copy = node
      change(&copy)
      XCTAssertNil(link([copy]))
    }
    for change: (inout Node)->Void in [
      { $0.handle = 3 }, { $0.descriptionRead = "other" }, { $0.frame?.origin.y += 1 },
      { $0.value = "changed" }, { $0.actions.append("AXShowMenu") }
    ] {
      var copy = node
      change(&copy)
      XCTAssertNotEqual(original,link([copy]))
    }
  }

  func testSuccessNeedsTwoMatchingNewTabReadsAndStopsOnConflict() throws {
    enum Stop: Error { case stopped }
    for fault in ["none","stop","conflict","lost","replaced","only_one","timeout","stale"] {
      var clock = 0.0, reads = 0
      do {
        let done = try LiveOpenedTab.confirm(check:{
          if fault == "stop" && reads == 2 { throw Stop.stopped }
        }, read:{ () -> LiveOpenedTab.Sample<Int> in
          reads += 1
          if fault == "timeout" { clock=15 }
          if reads == 1 { return .pending }
          if fault == "conflict" || (fault == "stale" && reads == 3) { return .conflict }
          if fault == "only_one" && reads != 2 || fault == "lost" && reads == 3 { return .pending }
          return .loaded(fault == "replaced" && reads == 3 ? 42 : 41)
        },same:{$0==$1},now:{clock},wait:{ clock += 0.12 })
        XCTAssertEqual(done,fault=="none",fault)
      } catch { XCTAssertEqual(fault,"stop") }
      XCTAssertLessThanOrEqual(reads,3)
    }
  }

  func testAnIneligibleLinkWithTheSameChildTitleStillMakesTheNameAmbiguous() throws {
    let goal = try XCTUnwrap(LiveTabTitle(["title":label,"disposition":"new_active"]))
    let page = try XCTUnwrap(LiveWebProof.Page(URL(string:source),revision:1))
    let internalLink = Node(role:"AXLink",label:label+" 3 minutes",frame:CGRect(x:25,y:115,width:300,height:40),
      actions:["AXPress"],handle:1)
    let text = Node(role:"AXStaticText",label:label,frame:CGRect(x:25,y:120,width:200,height:20),handle:2)
    let external = Node(role:"AXLink",label:label+" 4 minutes",enabled:false,
      frame:CGRect(x:25,y:185,width:300,height:40),actions:["AXPress"],handle:3)
    let secondText = Node(role:"AXStaticText",label:"",value:label,frame:CGRect(x:25,y:190,width:200,height:20),handle:4)
    let proof = try XCTUnwrap(LiveWebProof(origin:page,link:URL(string:target),title:label))
    func read(_ nodes:[Node])->Link? {
      Link(goal,origin:page,bounds:frame,nodes:nodes,proof:{ $0==1 ? proof : nil },safe:{ _ in true })
    }
    XCTAssertNotNil(read([internalLink,text]))
    XCTAssertNil(read([internalLink,text,external,secondText]))
    XCTAssertNil(read([external,secondText,internalLink,text]))
  }

  func testSingleMousePairCarriesDispositionWithoutModifierKeysOrGlobalInput() throws {
    let spot = CGPoint(x:40,y:50)
    let pair = try Input.activeTabEvents(at:spot)
    XCTAssertEqual(pair.down.type,.leftMouseDown)
    XCTAssertEqual(pair.up.type,.leftMouseUp)
    for event in [pair.down,pair.up] {
      XCTAssertEqual(event.flags,[.maskCommand,.maskShift])
      XCTAssertEqual(event.location,spot)
    }
    XCTAssertThrowsError(try Input.activeTabEvents(at:CGPoint(x:CGFloat.nan,y:0)))
  }

  func testStripAnimationWaitsReadOnlyWithStopChecksBeforeTheFirstSample() throws {
    enum Stop: Error { case stop }
    for interrupt in [false,true] {
      var clock=0.0, reads=0
      do {
        let ok = try LiveOpenedTab.confirm(check:{
          if interrupt && clock >= 0.09 { throw Stop.stop }
        }, read:{ () -> LiveOpenedTab.Sample<Int> in
          reads += 1
          return .loaded(clock < 0.24 ? 1124 : 1160)
        },same:{ $0 == $1 },now:{ clock },wait:{ clock += 0.09 })
        XCTAssertFalse(interrupt)
        XCTAssertTrue(ok)
        XCTAssertGreaterThanOrEqual(clock,0.33)
      } catch { XCTAssertTrue(interrupt) }
      XCTAssertEqual(reads,interrupt ? 0 : 2)
    }
  }
}
#endif
