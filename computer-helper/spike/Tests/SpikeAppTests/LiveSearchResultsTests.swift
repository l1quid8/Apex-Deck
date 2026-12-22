#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
import SpikeCore
@testable import SpikeApp

final class LiveSearchResultsTests: XCTestCase {
  typealias Node = LiveNode<Int>
  typealias Page = LiveWebProof.Page
  typealias Results = LiveSearchResults<Int>
  let viewport = CGRect(x:0,y:50,width:900,height:570)
  let url = "https://example.org/catalog?query=river+caf%C3%A9"
  let query = "river café"

  func fixture(_ change: String = "") -> (Page,[Node],[Int:LiveWebProof]) {
    let pageURL = change == "other" ? "https://example.org/catalog?query=other" :
      (change == "twice" ? url+"&query=other" : url)
    let origin = Page(URL(string:pageURL),revision:change == "revision" ? 8 : 7)!
    var nodes = [
      Node(role:"AXSearchField",label:"Search",value:query,frame:CGRect(x:100,y:70,width:330,height:35),handle:1),
      Node(role:"AXButton",label:"Search",frame:CGRect(x:435,y:70,width:65,height:35),actions:["AXPress"],handle:2),
      Node(role:"AXLink",label:"River Market 12 minutes",frame:CGRect(x:150,y:150,width:295,height:24),actions:["AXPress"],handle:3),
      Node(role:"AXLink",label:"River Walk 9 minutes",frame:CGRect(x:160,y:291,width:280,height:25),actions:["AXPress"],handle:4),
    ]
    switch change {
    case "query": nodes[0].value = "other"
    case "composed": nodes[0].value = "river cafe\u{301}"
    case "blank": nodes[0].value = ""
    case "duplicate": nodes += [nodes[0]]
    case "disabled": nodes[2].enabledRead = false
    case "ambiguous": nodes += [nodes[2]]
    case "missing": nodes.removeLast()
    case "not-media": nodes[2].label = "River Market 12 minutes ago"
    case "zero": nodes[3].label = "River Walk 0 seconds"
    case "partial": nodes[2].label = "River Market 4 minutes read"
    case "mixed": nodes[2].label = "River Market 1 hour, 9 minutes, 41 seconds"
    case "repeat": nodes[2].label = "River Market 1 hour, 3 hours"
    case "suffix": nodes[3].label = "River Walk 3 minutes, 5 seconds"
    case "insert":
      nodes.append(Node(role:"AXLink",label:"Harbor 3 minutes",frame:CGRect(x:155,y:210,width:290,height:26),
        actions:["AXPress"],handle:12))
    case "heading-foreign","heading-sibling","heading-owned":
      nodes[2].label = "River Market"
      nodes.append(Node(role:"AXHeading",label:"River Market",frame:nodes[2].frame,handle:15))
    case "same-row": nodes[3].frame = nodes[2].frame
    case "other-column": nodes[3].frame?.origin.x = 490
    case "clipped": nodes[3].frame?.origin.y = 600
    case "handle": nodes[3].handle = 8
    case "reorder": let first = nodes[2].frame; nodes[2].frame = nodes[3].frame; nodes[3].frame = first
    case "button": nodes[1].handle = 11
    case "modal": nodes[0].subrole = "AXSecureTextField"
    default: break
    }
    var proofs: [Int:LiveWebProof] = [:]
    for row in nodes where row.role == "AXLink" {
      let id = row.handle == 12 ? 6 : (row.handle == 3 || change == "same-link" ? 1 : (change == "href" ? 5 : 2))
      let site = change == "external" ? "other.example.org" : "example.org"
      let heading = row.handle == 12 ? "Harbor" : (row.handle == 3 ? "River Market" : "River Walk")
      proofs[row.handle] = LiveWebProof(origin:origin,link:URL(string:"https://\(site)/title?id=\(id)"),
        title:change == "thumbnail" ? nil : heading)
    }
    return (origin,nodes,proofs)
  }

  func read(_ change: String = "") -> Results? {
    let (origin,nodes,proofs) = fixture(change)
    let form = LiveSearchForm(nodes,bounds:viewport,owner:{ field,button in
      guard change != "unowned" else { return nil }
      return LiveSearchOwner(field:field,button:button,area:99,parent:{ _ in 10 },
        group:{ _ in "AXLandmarkSearch" },children:{ _ in [field,button] })
    })
    return Results(area:change == "page" ? 111 : 99,origin:origin,bounds:viewport,
      title:change == "heading" ? "Results" : (change == "substring" ? "river cafés - test" : "river café - test"),
      form:form,nodes:nodes,proof:{proofs[$0]},
      owned:{ h in !(change == "iframe" && h == 3) && !(change == "heading-foreign" && h == 15) },
      headingOf:{ h,l in h == 15 && l == 3 && change != "heading-sibling" },
      inventory:{ rows in
        LiveResultList(rows:rows,area:99,parent:{ $0 == 42 ? 99 : 42 },read:{ _ in rows })
      })
  }

  func testOrdinalNeedsMediaMetadataOnEveryPrecedingRow() throws {
    let results = try XCTUnwrap(read())
    XCTAssertEqual(results.media(at:2)?.control.handle,4)
    XCTAssertEqual(results.media(at:1)?.control.handle,3)
    XCTAssertEqual(results.media(at:2)?.duration,540)
    XCTAssertEqual(read("mixed")?.media(at:1)?.duration,4181)
    XCTAssertNil(results.media(at:0))
    XCTAssertNil(results.media(at:3))
    XCTAssertNil(results.media(at:.max))
    for missing in ["heading-owned","zero","not-media","repeat","partial"] {
      XCTAssertNil(try XCTUnwrap(read(missing)).media(at:2),missing)
    }
    for pass in ["suffix","mixed"] {
      XCTAssertEqual(try XCTUnwrap(read(pass)).media(at:2)?.control.handle,4)
    }
  }

  func testQueryNeedsAgreementAcrossFormDocumentAndOrderedResults() throws {
    let original = try XCTUnwrap(read())
    XCTAssertEqual(original.rows.map(\.control.handle),[3,4])
    for fail in ["other","twice","query","composed","blank","duplicate","disabled","ambiguous","missing",
      "same-row","other-column","clipped","modal","same-link","external","thumbnail","unowned","heading",
      "substring","iframe"] {
      XCTAssertNil(read(fail),fail)
    }
    XCTAssertNotNil(read("heading-owned"))
    XCTAssertNil(read("heading-foreign"))
    XCTAssertNil(read("heading-sibling"))
    XCTAssertEqual(read("insert")?.rows.map(\.control.handle),[3,12,4])
    for drift in ["revision","handle","button","page","reorder","href","insert"] {
      XCTAssertNotEqual(original,try XCTUnwrap(read(drift)),drift)
    }
    XCTAssertEqual(original,read())
  }

  func testLastMembershipReadDetectsInsertsAfterApprovalEvenWithUnchangedRows() throws {
    let parents = [1:11,2:12,11:50,12:50,50:99]
    func pin(_ rows:[Int], _ children:[Int]) -> LiveResultList<Int>? {
      LiveResultList(rows:rows,area:99,parent:{ parents[$0] },read:{ $0 == 50 ? children : nil })
    }
    let before = try XCTUnwrap(pin([1,2],[11,12]))
    XCTAssertTrue(before.holds(read:{ $0 == 50 ? [11,12] : nil }))
    XCTAssertFalse(before.holds(read:{ _ in [11,13,12] }))
    XCTAssertFalse(before.holds(read:{ _ in [12,11] }))
    XCTAssertFalse(before.holds(read:{ _ in nil }))
    XCTAssertNil(pin([1,2],[12,11]))
    XCTAssertNil(pin([1,2],[11,12,12]))
    XCTAssertNil(pin([1,3],[11,12]))
    XCTAssertNil(pin([1,2],Array(1...401)))
    XCTAssertNil(LiveResultList(rows:[1,2],area:99,parent:{_ in 99},read:{_ in [1,2]}))
    XCTAssertNil(LiveResultList(rows:[1,2],area:99,parent:{$0},read:{_ in [1,2]}))
  }

  func testEditedResultsRejectReflowOrChangedMembershipWithSameURLAndForm() throws {
    let before = try XCTUnwrap(read())
    let query = "Morning walk"
    let caret = NSRange(location:query.utf16.count,length:0)
    func edited(_ shrink: CGFloat, old: Bool = false) -> LiveSearchForm<Int>? {
      var nodes = fixture().1
      nodes[0].focused = true
      nodes[0].frame?.size.width -= shrink
      if !old { nodes[0].value = query }
      return LiveSearchForm(nodes,bounds:viewport,owner:{ f,b in
        LiveSearchOwner(field:f,button:b,area:99,parent:{ _ in 10 },
          group:{ _ in "AXLandmarkSearch" },children:{ _ in [f,b] })
      })
    }
    let locked = try XCTUnwrap(edited(14))
    let proof = try XCTUnwrap(LiveEditedResults(before:before,form:locked,frame:locked.field.frame,query:query,selection:caret))
    XCTAssertTrue(proof.matches(before,form:locked,query:query,selection:caret))
    for drift in ["insert","href","reorder","handle","page","revision","button","missing"] {
      XCTAssertFalse(proof.matches(read(drift),form:locked,query:query,selection:caret),drift)
    }
    let shifted = try XCTUnwrap(edited(45))
    XCTAssertTrue(shifted.follows(before.form,query:query))
    XCTAssertFalse(proof.matches(before,form:shifted,query:query,selection:caret))
    XCTAssertNil(LiveEditedResults(before:before,form:shifted,frame:locked.field.frame,query:query,selection:caret))
    let changed = NSRange(location:0,length:0)
    XCTAssertFalse(proof.matches(before,form:locked,query:query,selection:changed))
    XCTAssertFalse(proof.matches(before,form:locked,query:"other",selection:caret))
    XCTAssertNil(LiveEditedResults(before:before,form:locked,frame:locked.field.frame,query:query,selection:changed))
    let identical = try XCTUnwrap(edited(14,old:true))
    XCTAssertNil(LiveEditedResults(before:before,form:identical,frame:identical.field.frame,
      query:self.query,selection:NSRange(location:self.query.utf16.count,length:0)))
  }

  func testPeerReadOwnsOneDeadlineAndHonorsAnExpiredCaller() throws {
    typealias Peer = LiveQueryPeer<AXUIElement>
    let scope = Thread.current.threadDictionary
    let prior = scope["axDeadline"] as? Double
    XCTAssertNotNil(Peer.bounded { scope["axDeadline"] as? Double })
    XCTAssertEqual(scope["axDeadline"] as? Double,prior)
    Accessibility().withDeadline(0) {
      let expired = scope["axDeadline"] as? Double
      var ran = false
      XCTAssertNil(Peer.bounded { ran = true; return true })
      XCTAssertFalse(ran)
      XCTAssertEqual(scope["axDeadline"] as? Double,expired)
    }
    XCTAssertEqual(scope["axDeadline"] as? Double,prior)
  }

  func testQueryOnlyCanCorroborateOneHeadingWithAClippedSibling() throws {
    let (origin,nodes,proofs) = fixture("missing")
    let form = LiveSearchForm(nodes,bounds:viewport,owner:{ field,button in
      LiveSearchOwner(field:field,button:button,area:99,parent:{ _ in 10 },
        group:{ _ in "AXLandmarkSearch" },children:{ _ in [field,button] })
    })
    typealias Peer = LiveQueryPeer<Int>
    func set(_ fault: String = "") -> [Int:Peer.Part] {
      let on = nodes[2].frame!
      let off = CGRect(x:on.minX,y:viewport.maxY,width:285,height:fault == "partial" ? 2:0)
      let a = "River Market 12 minutes", b = fault == "title" ? a : "River Walk 9 minutes"
      let target = fault == "href" ? "https://example.org/title?id=1" :
        (fault == "foreign" ? "https://external.org/title?id=2" : "https://example.org/title?id=2")
      var tree: [Int:Peer.Part] = [:]
      func add(_ id:Int,_ parent:Int,_ role:String,_ frame:CGRect,_ children:[Int],
        _ label:String = "",_ address:String? = nil) {
        tree[id] = .init(handle:id,parent:parent,role:role,frame:frame,children:children,
          title:Array(label.utf16),address:address)
      }
      add(3,15,"AXLink",on,[],a,"https://example.org/title?id=1")
      add(15,16,"AXHeading",on,[3],a)
      add(16,42,"AXGroup",on,[15])
      add(42,99,"AXList",viewport,fault == "order" ? [26,16] : [16,26])
      add(26,42,"AXGroup",CGRect(x:on.minX,y:viewport.maxY,width:on.width,height:0),fault == "cycle" ? [26] : [25])
      add(25,26,fault == "nonheading" ? "AXGroup" : "AXHeading",off,fault == "two" ? [4,5] : [4],b)
      add(4,fault == "moved" ? 15:25,"AXLink",off,[],b,target)
      if ["group","nested","orphan","duplicate"].contains(fault) {
        add(15,17,"AXHeading",on,[3],a)
        add(17,16,fault == "nested" ? "AXList" : "AXGroup",on,[15])
        add(16,42,"AXGroup",on,[17])
        add(26,42,"AXGroup",CGRect(x:on.minX,y:viewport.maxY,width:on.width,height:0),[27])
        add(27,fault == "orphan" ? 16:26,"AXGroup",off,fault == "duplicate" ? [25,25] : [25])
        add(25,27,"AXHeading",off,[4],b)
      }
      if fault == "lost" { tree[25] = nil }
      return tree
    }
    func readQuery(_ fault:String = "") -> Results? {
      let tree=set(fault)
      return Results(area:99,origin:origin,bounds:viewport,title:"river café - test",form:form,nodes:nodes,
        proof:{proofs[$0]},owned:{_ in true},headingOf:{ _,_ in false },
        inventory:{ rows in LiveResultList(rows:rows,area:99,parent:{tree[$0]?.parent},read:{tree[$0]?.children}) },
        queryPeer:{ Peer(row:$0,area:99,page:origin,bounds:self.viewport,read:{tree[$0]}) })
    }
    XCTAssertNil(read("missing"))
    let page = try XCTUnwrap(readQuery())
    XCTAssertEqual(page.rows.count,1)
    XCTAssertEqual(page.inventory.branches,[16,26])
    XCTAssertNil(page.media(at:1))
    let open = try XCTUnwrap(LiveTabTitle(["title":"River Market","source":"results","disposition":"new_active"]))
    XCTAssertNil(LiveTabLink(open,origin:origin,bounds:viewport,nodes:nodes,results:page,proof:{proofs[$0]},safe:{_ in true}))
    let witness = try XCTUnwrap(page.queryPeer)
    XCTAssertTrue(witness.holds(read:{set()[$0]}))
    let nested = try XCTUnwrap(readQuery("group")?.queryPeer)
    XCTAssertTrue(nested.holds(read:{set("group")[$0]}))
    for fault in ["nested","orphan","duplicate"] {
      XCTAssertNil(readQuery(fault),fault)
      XCTAssertFalse(nested.holds(read:{set(fault)[$0]}),fault)
    }
    for fault in ["order","partial","title","href","foreign","nonheading","two","cycle","moved","lost"] {
      XCTAssertNil(readQuery(fault),fault)
      XCTAssertFalse(witness.holds(read:{set(fault)[$0]}),fault)
    }
  }

  func testNamedTabLinkBelongsToThisResultsSnapshot() throws {
    let scope = try XCTUnwrap(read())
    let goal = try XCTUnwrap(LiveTabTitle(["title":"River Walk","source":"results","disposition":"new_active"]))
    let plain = try XCTUnwrap(LiveTabTitle(["title":"River Walk","disposition":"new_active"]))
    func link(_ goal: LiveTabTitle,_ page: Results?, change:String = "") -> LiveTabLink<Int>? {
      let (origin,nodes,proofs) = fixture(change)
      return LiveTabLink(goal,origin:origin,bounds:viewport,nodes:nodes,results:page,proof:{ proofs[$0] },safe:{_ in true})
    }
    XCTAssertNotNil(link(goal,scope))
    XCTAssertNotNil(link(plain,nil))
    XCTAssertNil(link(goal,nil))
    XCTAssertNil(link(plain,scope))
    for mismatch in ["handle","href","revision","other","reorder"] {
      XCTAssertNil(link(goal,scope,change:mismatch),mismatch)
    }
  }
}
#endif
