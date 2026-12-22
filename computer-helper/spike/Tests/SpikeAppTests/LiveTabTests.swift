#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
import AppKit
@testable import SpikeApp

final class LiveTabTests: XCTestCase {
  func testRestoredPageFieldIsEvidenceOnlyAfterTheApprovedTabBecomesSelected() {
    let document = CGRect(x:0,y:100,width:800,height:600)
    func allowed(_ role: String = "AXComboBox", _ subrole: String? = "", after: Bool = true,
      selected: Bool = true, enabled: Bool? = true, focused: Bool? = true, inPage: Bool = true,
      rect: CGRect? = CGRect(x:200,y:120,width:350,height:22)) -> Bool {
      LiveTabReadback.restoredField(afterPress:after,selectedTarget:selected,role:role,subrole:subrole,
        enabled:enabled,focused:focused,bounds:rect,document:document,inDocument:{ inPage })
    }
    for role in ["AXComboBox","AXTextField","AXSearchField","AXTextArea"] { XCTAssertTrue(allowed(role)) }
    XCTAssertFalse(allowed(after:false))
    XCTAssertFalse(allowed(selected:false))
    XCTAssertFalse(allowed(enabled:nil))
    XCTAssertFalse(allowed(enabled:false))
    XCTAssertFalse(allowed(focused:nil))
    XCTAssertFalse(allowed(focused:false))
    XCTAssertFalse(allowed(inPage:false))
    XCTAssertFalse(allowed("AXSecureTextField"))
    XCTAssertFalse(allowed("AXTextField","AXSecureTextField"))
    XCTAssertFalse(allowed("AXTextField","AXPassword"))
    XCTAssertFalse(allowed("AXTextField",nil))
    XCTAssertFalse(allowed("AXMenu"))
    XCTAssertFalse(allowed(rect:nil))
    XCTAssertFalse(allowed(rect:.zero))
    XCTAssertFalse(allowed(rect:document.offsetBy(dx:0,dy:-1)))
  }

  func testRestoredLinkCannotAuthorizeInputOrVerifyAnOpenedLink() throws {
    let title = try XCTUnwrap(LiveTabTitle(["title":"Notes"]))
    let open = try XCTUnwrap(LiveTabTitle(["title":"Notes","disposition":"new_active"]))
    let blank = try XCTUnwrap(LiveTabTitle(["source":"blank","browser":"Brave",
      "address":"https://example.org/","phase":"stage"]))
    let page = CGRect(x:0,y:80,width:800,height:600)
    typealias Kind = (String,String)
    func allowed(_ goal: LiveTabTitle? = title, after: Bool = true, selected: Bool = true,
      subrole: String? = "", focused: Bool? = true, enabled: Bool? = true,
      frame: CGRect? = CGRect(x:20,y:80,width:30,height:20), isolated: Bool = true,
      readOnly: Bool = true, middle: Kind? = ("AXGroup","AXLandmarkMain"),
      head: Kind = ("AXHeading",""), up: Int? = 9) -> Bool {
      LiveTabReadback.restoredLink(goal:goal,afterPress:after,selectedTarget:selected,
        subrole:subrole,enabled:enabled,focused:focused,bounds:frame,document:page,
        focus:1,area:9,isolated:{ isolated },readOnly:{ readOnly },parent:{
          if $0 == 1 { return 2 }
          if $0 == 2 { return 3 }
          return up
        },layout:{ $0 == 2 ? head : middle })
    }
    XCTAssertTrue(allowed())
    XCTAssertTrue(allowed(head:("AXGroup","")))
    XCTAssertFalse(allowed(nil))
    XCTAssertFalse(allowed(open))
    XCTAssertFalse(allowed(blank))
    XCTAssertFalse(allowed(after:false))
    XCTAssertFalse(allowed(selected:false))
    XCTAssertFalse(allowed(focused:nil))
    XCTAssertFalse(allowed(focused:false))
    XCTAssertFalse(allowed(enabled:nil))
    XCTAssertFalse(allowed(enabled:false))
    XCTAssertFalse(allowed(subrole:nil))
    XCTAssertFalse(allowed(subrole:"AXSecureTextField"))
    XCTAssertFalse(allowed(frame:nil))
    XCTAssertFalse(allowed(frame:.zero))
    XCTAssertFalse(allowed(frame:page.offsetBy(dx:0,dy:-1)))
    XCTAssertFalse(allowed(isolated:false))
    XCTAssertFalse(allowed(readOnly:false))
    XCTAssertFalse(allowed(middle:nil))
    for role in ["AXWebArea","AXLink","AXSheet","AXDialog","AXMenu","AXHeading","AXWindow","AXTextField"] {
      XCTAssertFalse(allowed(middle:(role,"")),role)
    }
    XCTAssertFalse(allowed(middle:("AXGroup","AXApplicationDialog")))
    XCTAssertFalse(allowed(head:("AXHeading","AXSecureTextField")))
    XCTAssertFalse(allowed(up:1))
    XCTAssertFalse(allowed(up:2))
    XCTAssertFalse(allowed(up:nil))
  }

  func testRestoredLinkAndItsAncestorsMustBePassive() {
    for flag in ["AXEditable","AXProtected","AXProtectedContent"] {
      func accepts(_ error: AXError, _ value: CFTypeRef? = nil) -> Bool {
        LiveTabReadback.passive { $0 == flag ? (error,value) : (.attributeUnsupported,nil) }
      }
      XCTAssertTrue(accepts(.attributeUnsupported))
      XCTAssertTrue(accepts(.noValue))
      XCTAssertTrue(accepts(.success,kCFBooleanFalse))
      XCTAssertFalse(accepts(.success,kCFBooleanTrue))
      XCTAssertFalse(accepts(.success,NSNumber(value:0)))
      XCTAssertFalse(accepts(.success))
      XCTAssertFalse(accepts(.cannotComplete))
      XCTAssertFalse(accepts(.failure,kCFBooleanFalse))
    }
  }

  func testTabFocusProofCannotOutliveTheAXDeadline() throws {
    var clock = 10.0
    var reads = 0
    func prove(_ budget: Double?) -> Bool {
      LiveTabReadback.bounded(deadline:budget,now:{ clock }) {
        reads += 1
        clock += 0.04
        return true
      }
    }
    XCTAssertFalse(prove(nil))
    XCTAssertFalse(prove(10))
    XCTAssertEqual(reads,0)
    XCTAssertFalse(prove(10.03))
    XCTAssertEqual(reads,1)
    XCTAssertTrue(prove(10.3))
    XCTAssertEqual(reads,2)
  }

  typealias Tabs = LiveTabStrip<Int>
  let suffix = " - Memory usage - 52.3 MB"
  private func strip(_ names: [String], title: String = "Review", selected: [Int] = [0],
    page: String = "Start", ids: [Int] = [1,2,3], metrics: Bool = true) -> Tabs? {
    guard let goal = LiveTabTitle(["title":title]) else { return nil }
    let buttons = names.enumerated().map { index, label in
      Tabs.Button(handle:ids[index],label:label,selected:selected.contains(index),
        frame:CGRect(x:index*120,y:25,width:120,height:36))
    }
    return Tabs(goal:goal,buttons:buttons,pageTitle:page,metrics:metrics)
  }
  func testExactTitlesOnlyWithUniformIndependentDecorationProof() {
    let names = ["Start","Review","Review again"]
    XCTAssertEqual(strip(names)?.target,1)
    XCTAssertNil(strip(names,title:"Rev"))
    XCTAssertNil(strip(names,title:"review"))
    XCTAssertNil(strip(names,title:"Review…"))
    XCTAssertNil(strip(["Start","Résumé"],title:"Re\u{301}sume\u{301}"))
    XCTAssertNil(strip(["Start","Review","Review"]))
    XCTAssertNil(strip(names,ids:[1,1,3]))
    XCTAssertNil(strip(names,page:"Other"))
    XCTAssertNil(strip(names,selected:[]))
    XCTAssertNil(strip(names,selected:[0,2]))
    let decorated = names.map { $0 + suffix }
    XCTAssertEqual(strip(decorated)?.target,1)
    XCTAssertNil(strip(decorated,metrics:false))
    XCTAssertNil(strip(decorated,page:"Start"+suffix))
    XCTAssertNil(strip([decorated[0],"Review",decorated[2]]))
    XCTAssertNil(strip([decorated[0],decorated[1]+suffix]))
    XCTAssertNil(strip([decorated[0],decorated[1],decorated[1]]))
    XCTAssertNil(strip([decorated[0],"Review - Memory usage - 22 MB ad"]))
    XCTAssertNil(strip([decorated[0],"Review - Memory usage - -1 MB"]))
    XCTAssertNil(strip(decorated,title:decorated[1]))
  }
  func testForegroundLinkCannotBeAnExistingTabOrArbitraryAddress() throws {
    let title = "Northern route"
    let link = try XCTUnwrap(LiveTabTitle(["title":title,"disposition":"new_active"]))
    let existing = try XCTUnwrap(LiveTabTitle(["title":title]))
    XCTAssertNotEqual(link,existing)
    XCTAssertTrue(link.opensLink)
    XCTAssertFalse(existing.opensLink)
    XCTAssertEqual(link.units,Array(title.utf16))
    for wrong in ["existing","background","new","NEW_ACTIVE","","new_active "] {
      XCTAssertNil(LiveTabTitle(["title":title,"disposition":wrong]))
    }
    XCTAssertNil(LiveTabTitle(["title":title,"disposition":true]))
    for extra in ["address","url","index","keys","verb","text","ref","target"] {
      XCTAssertNil(LiveTabTitle(["title":title,"disposition":"new_active",extra:"x"]))
    }
    let tabs = try XCTUnwrap(strip(["Start",title],title:title))
    XCTAssertNil(Tabs(goal:link,buttons:tabs.buttons,pageTitle:"Start",metrics:false))
  }

  func testForegroundLinkRequiresOneNewSelectedHandleAndEveryOriginalTab() throws {
    func inventory(_ rows:[(Int,String)], _ selected:Int, width:Int=100) throws -> Tabs {
      let buttons = rows.enumerated().map { i,row in
        Tabs.Button(handle:row.0,label:row.1,selected:i==selected,
          frame:CGRect(x:i*width,y:28,width:width,height:26))
      }
      return try XCTUnwrap(Tabs(goal:nil,buttons:buttons,pageTitle:rows[selected].1,metrics:false))
    }
    let left = (1,"Start"), right = (2,"Reference"), added = (3,"New site")
    let before = try inventory([left,right],0)
    let correct = try inventory([left,added,right],1,width:85)
    XCTAssertTrue(before.sameSource(before))
    XCTAssertFalse(before.sameSource(correct))
    XCTAssertFalse(before.sameSource(try inventory([left,right],1)))
    XCTAssertFalse(before.sameSource(try inventory([left,right],0,width:99)))
    XCTAssertFalse(before.sameSource(try inventory([left,(2,"Other")],0)))
    XCTAssertTrue(before.openedOne(correct))
    XCTAssertTrue(try inventory([left],0).openedOne(inventory([added,left],0)))
    for candidate in [before,try inventory([left,added,right],0),try inventory([left,added,right],2),
                      try inventory([left,added,right,(4,"Extra")],1),try inventory([right,added,left],1),
                      try inventory([left,added,(2,"Replaced")],1),try inventory([(5,"Start"),added,right],1),
                      try inventory([left,added],1),try inventory([left,(2,"Renamed")],1)] {
      XCTAssertFalse(before.openedOne(candidate))
    }
    let named = try XCTUnwrap(strip(["Start","Reference"],title:"Reference"))
    XCTAssertFalse(named.sameSource(before))
    XCTAssertFalse(named.openedOne(correct))
    XCTAssertFalse(before.openedOne(named))
  }

  func testAnInventoryCanPinRawMixedTitlesWithoutAuthorizingTitleMatching() throws {
    func inventory(_ labels: [String], _ selected: Int, _ page: String) -> Tabs? {
      let buttons = labels.enumerated().map { i,text in
        Tabs.Button(handle:i+1,label:text,selected:i == selected,frame:CGRect(x:i*120,y:32,width:120,height:30))
      }
      return Tabs(goal:nil,buttons:buttons,pageTitle:page,metrics:true)
    }
    let labels = ["Start"+suffix,"Reference"+suffix,"Harbor"]
    let before = try XCTUnwrap(inventory(labels,2,"Harbor"))
    XCTAssertNil(strip(labels))
    XCTAssertTrue(before.sameSource(try XCTUnwrap(inventory(labels,2,"Harbor"))))
    XCTAssertTrue(before.openedOne(try XCTUnwrap(inventory(labels+["Note"],3,"Note"))))
    let changed = ["Start - Memory usage - 3 MB","Reference"+suffix,"Harbor"]
    XCTAssertFalse(before.sameSource(try XCTUnwrap(inventory(changed,2,"Harbor"))))
    XCTAssertFalse(before.openedOne(try XCTUnwrap(inventory(changed+["Note"],3,"Note"))))
    XCTAssertNil(inventory(labels,2,"Start"))
    XCTAssertNil(inventory(["Start"+suffix,"Start"],1,"Start"))
    XCTAssertNil(inventory(["Start - Memory usage - unknown","Note"],1,"Note"))
    // The formerly selected item acquires its first native measurement
    // when it moves into the background. Other titles stay pinned.
    let moved = ["Start"+suffix,"Reference"+suffix,"Harbor"+suffix,"Note"]
    XCTAssertTrue(before.openedOne(try XCTUnwrap(inventory(moved,3,"Note"))))
    for wrong in ["Else"+suffix,"Harbor extra"+suffix,"harbor"+suffix] {
      var items = moved
      items[2] = wrong
      XCTAssertFalse(before.openedOne(try XCTUnwrap(inventory(items,3,"Note"))))
    }
    let old = CGRect(x:86,y:29,width:986,height:40)
    XCTAssertTrue(LiveTabChrome.grew(old,to:old))
    XCTAssertTrue(LiveTabChrome.grew(old,to:CGRect(x:86,y:29,width:1160,height:40)))
    XCTAssertFalse(LiveTabChrome.grew(old,to:old.offsetBy(dx:3,dy:0)))
    XCTAssertFalse(LiveTabChrome.grew(old,to:old.insetBy(dx:1,dy:0)))
    XCTAssertFalse(LiveTabChrome.grew(old,to:CGRect(x:86,y:29,width:1160,height:44)))
  }

  func testTabOperationHasNoDestinationAddressKeysOrFallback() {
    for bad in ["","   "," title","title ","title\n","title\u{2028}x","Review…","Review...","a\u{202e}b",String(repeating:"x",count:101)] {
      XCTAssertNil(LiveTabTitle(["title":bad]),bad)
    }
    for extra in ["url","ref","index","keys","verb","text"] {
      XCTAssertNil(LiveTabTitle(["title":"Review",extra:"extra"]))
    }
  }
  func testOccludedOrInvalidButtonGeometryIsRefused() throws {
    let goal = try XCTUnwrap(LiveTabTitle(["title":"Review"]))
    let first = Tabs.Button(handle:1,label:"Start",selected:true,frame:CGRect(x:0,y:0,width:120,height:34))
    for box in [CGRect.zero,.null,.infinite,CGRect(x:1,y:1,width:120,height:34)] {
      let second = Tabs.Button(handle:2,label:"Review",selected:false,frame:box)
      XCTAssertNil(Tabs(goal:goal,buttons:[first,second],pageTitle:"Start",metrics:true))
    }
  }
  func testSameOrderedHandlesWithOneProvenActivationAndNoNewTab() throws {
    let before = try XCTUnwrap(strip(["Start","Review"]))
    XCTAssertTrue(before.matches(before,afterPress:false))
    XCTAssertFalse(before.matches(before,afterPress:true))
    let changed = try XCTUnwrap(strip(["Start","Review"],selected:[1],page:"Review"))
    XCTAssertTrue(before.matches(changed,afterPress:true))
    XCTAssertFalse(before.matches(changed,afterPress:false))
    for next in [strip(["Start","Review","Other"]),strip(["Start","Review"],ids:[3,2,1]),
      strip(["Start","Review"],ids:[1,3,2]),strip(["Start"+suffix,"Review"+suffix])] {
      XCTAssertFalse(before.matches(try XCTUnwrap(next),afterPress:false))
    }
    let updated = try XCTUnwrap(strip(["Start","Review"],selected:[1],page:"Review",ids:[1,3,2]))
    XCTAssertFalse(before.matches(updated,afterPress:true))
    let dynamic = try XCTUnwrap(strip(["Start"+suffix,"Review"+suffix]))
    let fresh = try XCTUnwrap(strip(["Start"+suffix,"Review - Memory usage - 634 MB"]))
    XCTAssertTrue(dynamic.matches(fresh,afterPress:false))
  }

  func testSlowSwitchAllowsOnlyUnchangedPendingObservationsAndHonorsStop() {
    enum Stop: Error { case now }
    for outcome in ["slow","timeout","late","third","stop"] {
      var clock: TimeInterval = 0, samples = 0
      do {
        let ok = try LiveTabReadback.verify(check:{
          if outcome == "stop" && samples == 2 { throw Stop.now }
        },read:{
          samples += 1
          if outcome == "third" && samples == 1 { return .conflict }
          if outcome == "late" { clock = 2; return .selected }
          return outcome == "timeout" || samples < 2 ? .pending : .selected
        },now:{ clock },wait:{ clock += 0.2 })
        XCTAssertNotEqual(outcome,"stop")
        XCTAssertEqual(ok,outcome == "slow")
        if outcome == "third" { XCTAssertEqual(samples,1) }
      } catch { XCTAssertEqual(outcome,"stop") }
    }
  }
}
#endif
