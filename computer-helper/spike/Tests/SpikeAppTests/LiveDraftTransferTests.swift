#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
@testable import SpikeApp
import SpikeCore

final class LiveDraftTransferTests: XCTestCase {
  private let id = UUID().uuidString.lowercased()
  private func bound(_ state: LiveFieldState, _ token: String? = nil) -> LiveFieldBinding {
    LiveFieldBinding(state:state,identifier:token ?? id,occurrences:1,trusted:true,origin:URL(string:"app://deck/"))!
  }

  private func scene(_ state: LiveFieldState, text: String, focused: Bool = false,
    kind: String? = nil, change: String = "") -> LiveEditScene<Int>? {
    let box = CGRect(x:120,y:170,width:200,height:68)
    let focus = LiveNode(role:change == "menu" ? "AXMenuItem" : "AXButton",label:"Controls",
      frame:box.offsetBy(dx:0,dy:-100),handle:change == "other" ? 77 : 3,focused:!focused)
    var field = LiveNode(role:"AXTextArea",label:"Message",value:text,frame:box,handle:4,focused:focused)
    if change == "protected" { field.subrole = "AXSecureTextField" }
    let empty = LiveEditAttributes(values:[],actions:[])
    let identity = change == "rotated" ? UUID().uuidString.lowercased() : id
    let attributes = LiveEditAttributes(values:[],actions:[],identifier:identity)
    var tree: LiveEditScene<Int>.Tree = [(1,"AXWindow","",0,empty),(2,"AXWebArea","",1,empty),
      (focus.handle,focus.role,"",2,empty),(4,field.role,field.subrole,2,attributes)]
    if change == "extra" { tree.append((7,"AXTextField","",2,empty)) }
    if change == "popup" { tree.append((8,"AXPopover","",2,empty)) }
    if change == "duplicate" { tree.append((8,"AXGroup","",2,attributes)) }
    return LiveEditScene(window:1,id:91,frame:CGRect(x:0,y:0,width:570,height:380),title:"Chat",epoch:4,
      tree:tree,nodes:[focus,field],selection:NSRange(location:change == "caret" ? 1 : 0,length:0),
      complete:change != "lost",binding:bound(state,identity),focusFromButtonFor:kind ?? state.rawValue,same:==)
  }

  func testNamedDraftHandoffKeepsOneAudienceUntilLanding() throws {
    for (state,text) in [(LiveFieldState.empty,""),(.draft,"old")] {
      let before = try XCTUnwrap(scene(state,text:text))
      let focused = try XCTUnwrap(scene(state,text:text,focused:true))
      XCTAssertTrue(before.awaitsDraftFocus)
      XCTAssertFalse(focused.awaitsDraftFocus)
      XCTAssertFalse(before.matches(focused,same:==))
      XCTAssertTrue(before.matches(focused,afterFocusing:true,same:==))
      XCTAssertFalse(before.matches(try XCTUnwrap(scene(state,text:text,focused:true,change:"rotated")),
        afterFocusing:true,same:==))
      XCTAssertFalse(before.matches(try XCTUnwrap(scene(state,text:text,focused:true,change:"other")),
        afterFocusing:true,same:==))
      for change in ["extra","menu","popup","duplicate","lost","protected"] {
        XCTAssertNil(scene(state,text:text,change:change),change)
      }
      for other in ["replace","draft_cursor","replace_with_search","insert","focused_cursor"] {
        XCTAssertNil(scene(state,text:text,kind:other),other)
      }
    }
    XCTAssertNil(scene(.empty,text:"old"))
    XCTAssertNil(scene(.draft,text:""))
    XCTAssertNil(scene(.draft,text:"old",kind:"replace_empty"))
    XCTAssertNil(scene(.searchVisible,text:""))
    let first = try XCTUnwrap(scene(.draft,text:"old"))
    XCTAssertFalse(first.matches(try XCTUnwrap(scene(.draft,text:"old",focused:true,change:"caret")),
      afterFocusing:true,same:==))
    XCTAssertFalse(first.matches(try XCTUnwrap(scene(.draft,text:"new",focused:true)),
      afterFocusing:true,same:==))
  }

  func testUnfocusedProofIsNeverAnInputSnapshot() throws {
    var cursor = CFRange(location:0,length:0)
    let caret = try XCTUnwrap(AXValueCreate(.cfRange,&cursor))
    var raw: [AnyObject] = ["old" as NSString,caret,kCFBooleanFalse,id as NSString,kCFBooleanTrue]
    let draft = bound(.draft)
    XCTAssertNil(LiveFocusedEdit.boundField(raw,binding:draft))
    XCTAssertEqual(LiveFocusedEdit.transferState(raw,binding:draft)?.focused,false)
    XCTAssertNil(LiveFocusedEdit.transferState(raw,binding:bound(.empty)))
    XCTAssertNil(LiveFocusedEdit.transferState(raw,binding:bound(.searchVisible)))
    XCTAssertNil(LiveFocusedEdit.transferState(raw,binding:bound(.draft,UUID().uuidString.lowercased())))
    raw[4] = kCFBooleanFalse
    XCTAssertNil(LiveFocusedEdit.transferState(raw,binding:draft))
    raw[4] = kCFBooleanTrue
    raw[2] = kCFBooleanTrue
    XCTAssertEqual(LiveFocusedEdit.transferState(raw,binding:draft)?.focused,true)
    XCTAssertEqual(LiveFocusedEdit.boundField(raw,binding:draft)?.value,"old")
  }

  func testChangedResponderDuringRouteReadStopsBeforeFocus() throws {
    for change in ["none","focus","window","late","stop","token"] {
      var now = 1.0, open = true, same = true, window = true
      var called = 0, effects = 0
      func attempt() throws {
        try LiveFocusTransfer.authorizeDraft(check:{
          if !open { throw Refusal("stopped") }
        },route:{
          called += 1
          if change == "late" { now += 0.101 }
          if change == "focus" { same = false }
          if change == "window" { window = false }
          if change == "stop" { open = false }
          return change != "token"
        },original:{ same && window },now:{ now })
        effects += 1
      }
      if change == "none" { try attempt() } else { XCTAssertThrowsError(try attempt(),change) }
      XCTAssertEqual(called,1)
      XCTAssertEqual(effects,change == "none" ? 1 : 0)
    }
  }
}
#endif
