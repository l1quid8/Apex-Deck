#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
import SpikeCore
@testable import SpikeApp

final class LiveEditSceneTests: XCTestCase {
  func testWebFocusWaitHonorsTheWriteTimeAndOnlyTheLandingCanMoveTheCaret() throws {
    let text = "a🌻b"
    typealias Sample = LiveFocusTransfer.Sample
    func sample(_ who:LiveFocusTransfer.Responder,_ focused:Bool,_ location:Int) -> Sample {
      Sample(responder:who,focused:focused,state:.init(value:text,selection:.init(location:location,length:0)))
    }
    let pending = sample(.original,false,0), landed = sample(.field,true,4)
    var calls = 0
    func wait(_ stream:[Sample?], start:Double = 0, stop:Int? = nil) throws {
      var now = start
      calls = 0
      try LiveFocusTransfer.wait(value:Array(text.utf16),selection:.init(location:0,length:0),
        until:0.1,allowEndOnLanding:true,read:{
          defer { calls += 1 }
          return stream[min(calls,stream.count-1)]
        },check:{ if stop == calls { throw Refusal("stopped") } },now:{now},pause:{now += 0.006})
    }
    try wait([pending,pending,landed,sample(.other,false,0)])
    XCTAssertEqual(calls,3)
    try wait([sample(.field,true,0)])
    for invalid: Sample? in [nil, sample(.other,false,0),sample(.original,true,0),
      sample(.original,false,4),sample(.field,false,0),sample(.field,true,1)] {
      XCTAssertThrowsError(try wait([pending,invalid,landed]))
      XCTAssertEqual(calls,2)
    }
    XCTAssertThrowsError(try wait([pending,landed],start:0.097))
    XCTAssertThrowsError(try wait([landed],start:0.11))
    XCTAssertEqual(calls,0)
    XCTAssertThrowsError(try wait([pending,landed],stop:2))
  }

  func testOwnedFocusWaitsOnlyForTheKnownResponderToYield() throws {
    typealias Sample = LiveFocusTransfer.Sample
    func sample(_ role: LiveFocusTransfer.Responder, _ focused: Bool?, _ value: String = "é",
      _ caret: Int = 0) -> Sample {
      Sample(responder:role,focused:focused,state:.init(value:value,selection:.init(location:caret,length:0)))
    }
    let prior = sample(.original,false), next = sample(.field,true)
    var calls = 0
    func wait(_ sequence: [Sample?], cancelled: Int = 0, slow: Bool = false) throws {
      calls = 0
      var time = 1.0
      try LiveFocusTransfer.wait(value:Array("é".utf16),selection:.init(location:0,length:0),read:{
        defer { calls += 1 }
        if slow { time += 0.101 }
        return sequence[min(calls,sequence.count-1)]
      },check:{ if cancelled > 0 && calls >= cancelled { throw Refusal("stopped") } },
      now:{ time },pause:{ time += 0.006 })
    }
    try wait([prior,prior,next])
    XCTAssertEqual(calls,3)
    try wait([next,prior])
    XCTAssertEqual(calls,1)
    for wrong: Sample? in [sample(.other,false),sample(.other,true),sample(.original,true),sample(.field,false),
      sample(.original,nil),sample(.field,nil),sample(.original,false,"e\u{301}"),sample(.field,true,"é",1),nil] {
      XCTAssertThrowsError(try wait([prior,wrong,next]))
      XCTAssertEqual(calls,2)
    }
    XCTAssertThrowsError(try wait([prior]))
    XCTAssertLessThanOrEqual(calls,18)
    XCTAssertThrowsError(try wait([prior,next],cancelled:2))
    XCTAssertThrowsError(try wait([next],slow:true))
    calls = 0
    XCTAssertThrowsError(try LiveFocusTransfer.wait(value:Array("é".utf16),selection:next.state.selection,
      read:{ calls += 1; return prior },check:{},now:{ 1 },pause:{}))
    XCTAssertEqual(calls,18)
  }

  func testTransferRequiresAnExplicitBooleanAndNeverApprovesAnUnfocusedBatch() throws {
    var range = CFRange(location:0,length:0)
    let caret = try XCTUnwrap(AXValueCreate(.cfRange,&range))
    let pending: [AnyObject] = ["é" as NSString,caret,false as NSNumber]
    let observation = try XCTUnwrap(LiveFocusedEdit.decode(pending))
    XCTAssertFalse(observation.focused)
    XCTAssertNil(LiveFocusedEdit.focusedState(pending))
    XCTAssertNil(LiveFocusedEdit.decode(["é" as NSString,caret,1 as NSNumber]))
    XCTAssertNil(LiveFocusedEdit.decode(["é" as NSString,caret]))
    XCTAssertNil(LiveFocusedEdit.decode(["é" as NSString,caret,NSNull()]))
  }

  func testBoundSelectionReadChecksFocusTextAndEveryRangeInOneSnapshot() throws {
    func range(_ start: Int, _ len: Int) throws -> AXValue {
      var r = CFRange(location:start,length:len)
      return try XCTUnwrap(AXValueCreate(.cfRange,&r))
    }
    let correct = try range(2,4), different = try range(0,1)
    let items: [AnyObject] = ["A Café" as NSString,correct,true as NSNumber,"Café" as NSString,[correct] as NSArray]
    let state = try XCTUnwrap(LiveFocusedEdit.boundSelection(items))
    XCTAssertTrue(state.matches("A Café",NSRange(location:2,length:4)))
    for (index,change) in [(0,"A Cake" as AnyObject),(1,different),(2,false as NSNumber),
      (3,"Cafe\u{301}" as NSString),(3,NSNull()),(4,[correct,different] as NSArray),
      (4,[different] as NSArray),(4,[] as NSArray),(4,[NSNull()] as NSArray)] {
      var changed = items
      changed[index] = change
      XCTAssertNil(LiveFocusedEdit.boundSelection(changed))
    }
    XCTAssertNil(LiveFocusedEdit.boundSelection(Array(items.prefix(4))))
    let end = try range(6,0)
    XCTAssertNotNil(LiveFocusedEdit.boundSelection(["A Café" as NSString,end,true as NSNumber,"" as NSString,[end] as NSArray]))
    XCTAssertNil(LiveFocusedEdit.boundSelection(["A Café" as NSString,end,true as NSNumber,"" as NSString,[end,correct] as NSArray]))
    XCTAssertNil(LiveFocusedEdit.boundSelection(["A Café" as NSString,end,true as NSNumber,"é" as NSString,[end] as NSArray]))
  }

  func testLastBatchReadRequiresTheSameFocusedValueAndRangeAfterSlowChecks() throws {
    func read(_ text: String = "mail", _ location: Int = 2, _ focus: Bool = true) -> ApexDriver.State? {
      var range = CFRange(location:location,length:0)
      guard let ax = AXValueCreate(.cfRange,&range) else { return nil }
      return LiveFocusedEdit.focusedState([text as NSString,ax,focus as NSNumber])
    }
    let approved = try XCTUnwrap(read())
    try approved.validateDispatch(XCTUnwrap(read()))
    XCTAssertThrowsError(try approved.validateDispatch(XCTUnwrap(read("mail",1))))
    XCTAssertThrowsError(try approved.validateDispatch(XCTUnwrap(read("main"))))
    XCTAssertNil(read("mail",2,false))
    XCTAssertNil(read("mail",5))
    XCTAssertNil(read("🟠",1))
    XCTAssertNil(LiveFocusedEdit.focusedState([]))
    XCTAssertNil(LiveFocusedEdit.focusedState(["" as NSString,0 as NSNumber,true as NSNumber]))
  }
  private let frame = CGRect(x:10, y:90, width:600, height:430)
  private let box = CGRect(x:30, y:260, width:200, height:90)
  func testOnlyOneCombinedReadMayAuthorizeTheFinalBatch() throws {
    let id = UUID().uuidString.lowercased()
    let binding = try XCTUnwrap(LiveFieldBinding(state:.draft,identifier:id,occurrences:1,trusted:true,origin:URL(string:"app://deck/")))
    var range = CFRange(location:0,length:3)
    let caret = try XCTUnwrap(AXValueCreate(.cfRange,&range))
    let base: [AnyObject] = ["old" as NSString,caret,kCFBooleanTrue,id as NSString,kCFBooleanTrue]
    XCTAssertEqual(LiveFocusedEdit.boundField(base,binding:binding)?.value,"old")
    let selected: [AnyObject] = ["old" as NSString,caret,kCFBooleanTrue,"old" as NSString,
      [caret] as NSArray,id as NSString,kCFBooleanTrue]
    XCTAssertEqual(LiveFocusedEdit.boundField(selected,binding:binding,proveSelection:true)?.value,"old")
    XCTAssertNil(LiveFocusedEdit.boundField(base,binding:binding,proveSelection:true))
    for (key,change) in [(3,"upd" as NSString as AnyObject),(4,[caret,caret] as NSArray),
      (5,UUID().uuidString.lowercased() as NSString),(6,kCFBooleanFalse as AnyObject)] {
      var wrong = selected
      wrong[key] = change
      XCTAssertNil(LiveFocusedEdit.boundField(wrong,binding:binding,proveSelection:true))
    }
    for (index,wrong) in [(2,kCFBooleanFalse as AnyObject),(3,UUID().uuidString as NSString),
      (3,NSNull()),(4,NSNumber(value:1)),(4,kCFBooleanFalse as AnyObject)] {
      var invalid = base
      invalid[index] = wrong
      XCTAssertNil(LiveFocusedEdit.boundField(invalid,binding:binding))
    }
    for change in ["value","selection","id","focus","enabled"] {
      var read = base, posted = 0
      XCTAssertThrowsError(try LiveHelperBackend.replaceBatches("new",original:"old",approved:Array("old".utf16),
        inspect:{
          guard let state = LiveFocusedEdit.boundField(read,binding:binding) else { throw Refusal("field_changed") }
          return state
        },preflight:{
          // A same-ID draft or caret change during slower ancestor checks.
          switch change {
          case "value": read[0] = "new" as NSString
          case "selection":
            var cursor = CFRange(location:3,length:0)
            read[1] = try XCTUnwrap(AXValueCreate(.cfRange,&cursor))
          case "id": read[3] = UUID().uuidString.lowercased() as NSString
          case "focus": read[2] = kCFBooleanFalse
          default: read[4] = kCFBooleanFalse
          }
        },post:{ _ in posted += 1 }))
      XCTAssertEqual(posted,0,change)
    }
  }

  func testConditionOnlyAcceptsTheUnmodifiedRawStateAtACaret() {
    let empty = LiveFieldState.empty, draft = LiveFieldState.draft
    let caret = NSRange(location:0,length:0)
    XCTAssertTrue(empty.permits(value:"",selection:caret))
    XCTAssertFalse(empty.permits(value:"",selection:NSRange(location:1,length:0)))
    for value in [" ","\n","\t","\u{00a0}","\u{200b}","\u{200e}\u{2069}","\u{feff}","\u{0301}","\u{fe0f}"] {
      XCTAssertFalse(empty.permits(value:value,selection:caret))
      XCTAssertFalse(draft.permits(value:value,selection:caret))
    }
    XCTAssertFalse(draft.permits(value:"",selection:caret))
    for value in ["hello","🌻","مرحبا","\nhello","手紙"," 👋🏻 "] {
      XCTAssertFalse(empty.permits(value:value,selection:caret))
      XCTAssertTrue(draft.permits(value:value,selection:caret))
      XCTAssertFalse(draft.permits(value:value,selection:NSRange(location:0,length:value.utf16.count)))
    }
  }

  func testSameAXHandleAndSameTitleCannotRebindToAnotherDraft() throws {
    let id = UUID().uuidString.lowercased()
    let local = URL(string:"app://deck/")
    func bind(_ id: String?, _ state: LiveFieldState = .draft, count: Int = 1, trusted: Bool = true,
      url: URL? = URL(string:"app://deck/")) -> LiveFieldBinding? {
      LiveFieldBinding(state:state,identifier:id,occurrences:count,trusted:trusted,origin:url)
    }
    for raw in [nil,"",id + " ",id.uppercased(),"00000000-0000-0000-0000-000000000000","private title"] {
      XCTAssertNil(bind(raw))
    }
    for url in [nil,URL(string:"https://deck/"),URL(string:"app://deck/?popout=1"),URL(string:"app://elsewhere/"),
      URL(string:"app://deck.example.org/"),URL(string:"app://deck/remote")] { XCTAssertNil(bind(id,url:url)) }
    XCTAssertNil(bind(id,trusted:false,url:local))
    XCTAssertNil(bind(id,count:2))
    XCTAssertNil(bind(id,count:0))
    let first = try XCTUnwrap(bind(id))
    let next = try XCTUnwrap(bind(UUID().uuidString.lowercased()))
    XCTAssertTrue(first.matches(id))
    XCTAssertFalse(first.matches(nil))
    XCTAssertFalse(next.matches(id))
    let before = try XCTUnwrap(scene(binding:first))
    let after = try XCTUnwrap(scene(binding:next))
    let missing = try XCTUnwrap(scene())
    XCTAssertTrue(before.matches(before,same:==))
    XCTAssertFalse(before.matches(after,same:==))
    XCTAssertFalse(before.matches(missing,same:==))
    XCTAssertNil(LiveEditScene<Int>.initial(before,scene:{ $0 },read:{ after },same:==))
    XCTAssertNil(scene(binding:bind(id,.empty)))
    let cursor = ["kind":"insert_after","expected":"a🟠","text":" plus"]
    let scoped = cursor.merging(["scope":"focused_editor"]) { $1 }
    let operation = try XCTUnwrap(LiveDocumentOperation(scoped))
    XCTAssertNil(LiveDocumentOperation(cursor)?.draftPlan(before))
    XCTAssertEqual(operation.draftPlan(before)?.result,"a🟠 plus")
    XCTAssertNil(operation.draftPlan(missing))
    XCTAssertNil(LiveDocumentOperation(scoped.merging(["expected":"a"]) { $1 })?.draftPlan(before))
    XCTAssertFalse(LiveFieldBinding.message("  /open work"))
    XCTAssertFalse(LiveFieldBinding.message("text\n"))
    XCTAssertTrue(LiveFieldBinding.message("ordinary draft"))
    for invalid in ["secure","missing","focus","disabled","writable","selection","hidden","ambiguous","truncated"] {
      XCTAssertNil(scene(invalid,binding:first),invalid)
    }
  }

  func testSearchPreconditionPinsOneReadOnlyPeerAndProjectsOnlyTheEmptyDraft() throws {
    let id = "df7e826d-21e8-400a-8fee-cbba8c32239a"
    let binding = try XCTUnwrap(LiveFieldBinding(state:.searchVisible,identifier:id,
      occurrences:1,trusted:true,origin:URL(string:"app://deck/")))
    let queryBox = CGRect(x:22,y:117,width:150,height:32)
    let zero = NSRange(location:0,length:0)
    func build(_ change: String = "", binding: LiveFieldBinding? = binding) -> LiveEditScene<Int>? {
      var draft = LiveNode(role:"AXTextArea",label:"Message the room",value:"",frame:box,handle:2,focused:true)
      var search = LiveNode(role:"AXComboBox",label:"Search",value:"café",frame:queryBox,handle:3)
      var landmark = "AXLandmarkSearch"
      var range = 1
      switch change {
      case "native": search.role = "AXSearchField"; landmark = ""
      case "subrole": search.role = "AXTextField"; search.subrole = "AXSearchField"; landmark = ""
      case "generic": landmark = ""
      case "hidden": search.frame = nil
      case "disabled": search.enabledRead = false
      case "clipped": search.frame = queryBox.offsetBy(dx:-50,dy:0)
      case "overlap": search.frame = box
      case "secure": search.subrole = "AXSecureTextField"
      case "missing": search.value = nil
      case "focus": search.focused = true; draft.focused = false
      case "both": search.focused = true
      case "same": search.handle = draft.handle
      case "draft": draft.value = "old"
      case "swapped": draft.subrole = "AXSearchField"
      case "query": search.value = "cafe\u{301}"
      case "handle": search.handle = 8
      case "caret": range = 0
      default: break
      }
      let meta = LiveEditAttributes(values:[],actions:[])
      let raw = change == "split" ? "other" : (search.value ?? "")
      let peer = LiveEditAttributes(values:[.text([]),.text([]),.text(Array(raw.utf16)),.number("1"),
        .point(queryBox.origin),.size(queryBox.size),.range(range,0),.text([])],actions:[])
      var tree: LiveEditScene<Int>.Tree = [(1,"AXWindow","",0,meta),(4,"AXWebArea","",1,meta),
        (5,"AXGroup",landmark,change == "outside" ? 1 : 2,meta),(search.handle,search.role,search.subrole,3,peer),
        (2,draft.role,draft.subrole,2,LiveEditAttributes(values:[],actions:[],identifier:id))]
      if change == "hiddenExtra" { tree.append((12,"AXTextField","",2,meta)) }
      let nodes = change == "missingPeer" ? [draft] : (change == "extra" ? [search,draft,search] : [search,draft])
      return LiveEditScene(window:1,id:9,frame:frame,title:"Task",epoch:7,tree:tree,nodes:nodes,
        selection:zero,complete:change != "truncated",binding:binding,same:==)
    }

    let original = try XCTUnwrap(build())
    let peer = try XCTUnwrap(original.searchPeer)
    func holds(_ now: LiveEditScene<Int>.Tree?, complete: Bool = true) -> Bool {
      original.holdsSearchInventory(now,complete:complete,same:==)
    }
    XCTAssertTrue(holds(original.tree))
    var typed = original.tree
    typed[4].attributes = LiveEditAttributes(values:[.text(Array("one batch".utf16))],actions:[],identifier:id)
    XCTAssertTrue(holds(typed))
    XCTAssertFalse(holds(typed,complete:false))
    XCTAssertFalse(holds(nil))
    for role in ["AXTextField","AXComboBox","AXSecureTextField","AXSearchField","AXWebArea","AXDialog","AXTextArea"] {
      XCTAssertFalse(holds(typed + [(99,role,"",2,LiveEditAttributes(values:[],actions:[]))]),role)
    }
    XCTAssertFalse(holds(typed + [(99,"AXGroup","",2,typed[4].attributes)]))
    XCTAssertFalse(holds(build("query")?.tree))
    XCTAssertFalse(holds(build("caret")?.tree))
    typed[4].attributes.identifier = nil
    XCTAssertFalse(holds(typed))
    XCTAssertEqual(original.field.handle,2)
    XCTAssertEqual(original.exposedNodes.map(\.handle),[2])
    XCTAssertEqual(original.exposedNodes.first?.value,"")
    XCTAssertNotNil(build("native"))
    XCTAssertNotNil(build("subrole"))
    XCTAssertNil(build(binding:nil))
    XCTAssertNil(build(binding:LiveFieldBinding(state:.empty,identifier:id,occurrences:1,trusted:true,origin:URL(string:"app://deck/"))))
    for invalid in ["generic","hidden","disabled","clipped","overlap","secure","missing","focus","both","same",
      "draft","swapped","missingPeer","hiddenExtra","extra","split","outside","truncated"] {
      XCTAssertNil(build(invalid),invalid)
    }
    for change in ["query","handle","caret"] {
      let next = try XCTUnwrap(build(change))
      XCTAssertFalse(original.matches(next,same:==),change)
      XCTAssertNil(LiveEditScene.initial(original,scene:{$0},read:{next},same:==),change)
    }
    for change in ["ok","focused","unknown","changed","parent","landmark","geometry","role"] {
      let live = change == "changed" ? build("query")?.searchPeer?.attributes : peer.attributes
      XCTAssertEqual(peer.matches(live,focused:change == "unknown" ? nil : change == "focused",
        role:change == "role" ? "AXTextField" : "AXComboBox",subrole:"",
        frame:change == "geometry" ? nil : queryBox,parent:change == "parent" ? 7 : 5,
        landmark:change != "landmark",same:==),change == "ok",change)
    }
  }

  private func scene(_ change: String = "", binding:LiveFieldBinding? = nil) -> LiveEditScene<Int>? {
    var field = LiveNode(role:"AXTextArea", label:"Draft", value:"a🟠", frame:box, handle:2, focused:true)
    var label = LiveNode(role:"AXHeading", label:"Project", frame:box.offsetBy(dx:0, dy:-90), handle:3)
    var selection = NSRange(location:3, length:0)
    switch change {
    case "identity": field.handle = 4
    case "heading": label.label = "Personal"
    case "title": field.titleRead = "Another room"
    case "secure": field.subrole = "AXSecureTextField"
    case "value": field.value = "a🟡"
    case "missing": field.value = nil
    case "focus": field.focused = false
    case "enabled", "writable": field.enabledRead = nil
    case "disabled": field.enabledRead = false
    case "moved": field.frame = box.offsetBy(dx:1,dy:0)
    case "selection": selection = NSRange(location:1,length:2)
    case "surrogate": selection = NSRange(location:2,length:0)
    case "overflow": selection = NSRange(location:1,length:Int.max)
    default: break
    }
    let meta = LiveEditAttributes(values:[],actions:[])
    let group = LiveEditAttributes(values:[.text(Array((change == "group" ? "B" : "A").utf16))],actions:[])
    let tree: LiveEditScene<Int>.Tree = [(1,"AXWindow","",0,meta),
      (5,change == "hidden" ? "AXTextField" : "AXGroup","",1,group),(field.handle,field.role,field.subrole,2,meta)]
    return LiveEditScene(window:1, id:change == "window" ? 5 : 9, frame:frame, title:"Task",
      epoch:change == "activity" ? 8 : 7, tree:tree,
      nodes:change == "ambiguous" ? [label,field,field] : [label,field], selection:selection,
      complete:change != "truncated", writableWithoutEnabled:change == "writable" || change == "disabled", binding:binding)
  }

  private func namedField(focused: Bool, change: String = "", replacement: Bool = true) -> LiveEditScene<Int>? {
    let button = LiveNode(role:change == "menu" ? "AXMenuItem" : "AXButton",
      label:change == "context" ? "Other" : "Team", frame:box.offsetBy(dx:0,dy:-110),
      handle:change == "responder" ? 9 : 5, focused:!focused)
    var field = LiveNode(role:"AXTextArea", label:change == "unlabelled" ? "" : "Message",
      value:change == "value" ? "new" : "old", frame:box, handle:2, focused:focused)
    if change == "secure" { field.subrole = "AXSecureTextField" }
    let meta = LiveEditAttributes(values:[],actions:[])
    let tree: LiveEditScene<Int>.Tree = [(1,"AXWindow","",0,meta),(button.handle,button.role,"",1,meta),
      (2,"AXTextArea",field.subrole,1,meta),(3,change == "extra" ? "AXTextArea" : "AXGroup","",1,meta)]
    return LiveEditScene(window:1,id:9,frame:frame,title:"Window",epoch:7,tree:tree,
      nodes:[button,field],selection:NSRange(location:change == "caret" ? 0 : 3,length:0),complete:true,
      namedReplacement:replacement)
  }

  func testUnfocusedNamedReplacementMustEstablishTheSameFieldFirst() throws {
    let before = try XCTUnwrap(namedField(focused:false))
    XCTAssertFalse(before.field.focused)
    XCTAssertFalse(before.matches(try XCTUnwrap(namedField(focused:true)),same: ==))
    XCTAssertTrue(before.matches(try XCTUnwrap(namedField(focused:true)),afterFocusing:true,same: ==))
    XCTAssertFalse(before.matches(before,afterFocusing:true,same: ==))
    XCTAssertNil(namedField(focused:false,replacement:false))
    for bad in ["menu","secure","unlabelled","extra"] {
      XCTAssertNil(namedField(focused:false,change:bad),bad)
    }
    for change in ["context","responder","caret","value"] {
      XCTAssertFalse(before.matches(try XCTUnwrap(namedField(focused:true,change:change)),afterFocusing:true,same: ==),change)
    }
  }

  func testFreshEditRequiresExactNativeIdentityAndRawState() throws {
    let source = try XCTUnwrap(scene())
    XCTAssertTrue(source.matches(try XCTUnwrap(scene()), same: ==))
    for fault in ["identity","heading","title","value","moved","selection","window","activity","group"] {
      XCTAssertFalse(source.matches(try XCTUnwrap(scene(fault)), same: ==), fault)
    }
    XCTAssertNotNil(scene("writable"))
    for fault in ["truncated","secure","enabled","disabled","missing","focus","ambiguous","hidden","surrogate","overflow"] {
      XCTAssertNil(scene(fault), fault)
    }
  }

  func testOnlyBeforePlanningCanAContainerSettleAndOnlyWithinThreeReads() throws {
    let first = try XCTUnwrap(scene())
    func initial(_ changes: [String]) -> LiveEditScene<Int>? {
      var it = changes.makeIterator()
      return LiveEditScene.initial(first,scene:{ $0 }, read:{ it.next().flatMap { self.scene($0) } },same: ==)
    }
    XCTAssertNotNil(initial([""]))
    XCTAssertNil(initial(["group"]))
    XCTAssertNotNil(initial(["group","group"]))
    XCTAssertNil(initial(["group","",""]))
    for change in ["identity","heading","title","value","moved","selection","window","activity","truncated"] {
      XCTAssertNil(initial([change,change]),change)
    }
  }

  func testOnlyUnsupportedEnabledWithAllThreeWritablePropertiesCanQualify() {
    for status: AXError in [.success,.cannotComplete,.noValue,.invalidUIElement,.attributeUnsupported] {
      for count in 0...3 {
        let writable = LiveEditScene<Int>.writableWithoutEnabled(status:status, settable:{ index in index < count })
        XCTAssertEqual(writable, status == .attributeUnsupported && count == 3)
      }
    }
  }

  func testEveryNativeBatchStartsFromTheApprovedValueAndSelection() {
    func state(_ text: String, _ selection: [Int]) -> LiveHelperBackend.BatchState {
      .init(exact:LiveExact(role:"AXTextArea", subrole:"", label:"Editor", value:text,
        enabled:true, title:nil, description:nil), selection:selection)
    }
    let base = state("a🟡!",[1,2])
    let prefix = Array("🟣".utf16)
    XCTAssertTrue(LiveHelperBackend.nativeBatchHolds(base, base, sent:[]))
    XCTAssertFalse(LiveHelperBackend.nativeBatchHolds(base, state("a🟡!",[3,0]), sent:[]))
    XCTAssertFalse(LiveHelperBackend.nativeBatchHolds(base, state("a🟢!",[1,2]), sent:[]))
    XCTAssertTrue(LiveHelperBackend.nativeBatchHolds(base, state("a🟣!",[3,0]), sent:prefix))
    XCTAssertFalse(LiveHelperBackend.nativeBatchHolds(base, state("a🟣new!",[3,3]), sent:prefix))
    XCTAssertFalse(LiveHelperBackend.nativeBatchHolds(base, state("a🟣!",[1,0]), sent:prefix))
  }

  func testDocumentSelectionMayChangeOnlyTheFieldRange() throws {
    func scene(_ range: NSRange, change: String = "") throws -> LiveEditScene<Int> {
      let field = LiveNode(role:"AXTextArea", label:"", value:"red blue", frame:box, handle:2, focused:true)
      let empty = LiveEditAttributes.Value.absent(AXError.attributeUnsupported.rawValue)
      let attributes = LiveEditAttributes(values:[empty,.absent(AXError.failure.rawValue),
        .text(Array("red blue".utf16)),empty,empty,empty,
        .range(range.location,change == "range" ? 0 : range.length),empty],actions:[])
      let window = LiveEditAttributes(values:[.number(change == "window" ? "1" : "0")],actions:[])
      let tree: LiveEditScene<Int>.Tree = [(1,"AXWindow","",0,window),(2,"AXTextArea","",1,attributes)]
      return try XCTUnwrap(LiveEditScene(window:1,id:1,frame:CGRect(x:0,y:0,width:520,height:500),
        title:"scratch",epoch:1,tree:tree,nodes:[field],selection:range,complete:true,
        writableWithoutEnabled:true,document:[change == "file" ? 2 : 1]))
    }
    let selected = NSRange(location:4,length:4)
    let initial = try scene(NSRange(location:0,length:0))
    XCTAssertTrue(initial.matches(try scene(selected),afterSelecting:selected,same:==))
    XCTAssertFalse(initial.matches(try scene(selected),same:==))
    let end = NSRange(location:8,length:0), middle = NSRange(location:4,length:0)
    XCTAssertTrue(initial.matches(try scene(end),afterSelecting:end,same:==))
    XCTAssertFalse(initial.matches(try scene(middle),afterSelecting:middle,same:==))
    XCTAssertFalse(initial.matches(try scene(end,change:"file"),afterSelecting:end,same:==))
    XCTAssertFalse(initial.matches(try scene(end,change:"window"),afterSelecting:end,same:==))
    for change in ["window","file","range"] {
      XCTAssertFalse(initial.matches(try scene(selected,change:change),afterSelecting:selected,same:==),change)
    }
  }

  func testDocumentEvidenceCannotCoverTimeoutOtherOwnerOrNamedEdits() throws {
    func proof(_ url: String = "file:///tmp/page.txt", operation: String = "insert", role: String = "AXTextArea",
      parent: String = "AXScrollArea", status: AXError = .failure, writable: Bool = true) -> [UInt8]? {
      LiveEditDocument.identity(URL(string:url),operation:operation,role:role,parent:parent,
        description:status,writable:writable)
    }
    XCTAssertNotNil(proof())
    XCTAssertNotNil(proof(operation:"newline"))
    XCTAssertNotNil(proof(operation:"selection"))
    XCTAssertNotNil(proof(operation:"document"))
    XCTAssertNotEqual(proof(),proof("file:///tmp/another.txt"))
    for url in ["https://example.test/page", "file://other.test/tmp/page", "file:///tmp/page?q=1"] {
      XCTAssertNil(proof(url))
    }
    XCTAssertNil(proof(operation:"replace"))
    XCTAssertNil(proof(role:"AXTextField"))
    XCTAssertNil(proof(parent:"AXWebArea"))
    XCTAssertNil(proof(writable:false))
    for status: AXError in [.success,.noValue,.cannotComplete,.invalidUIElement,.attributeUnsupported] {
      XCTAssertNil(proof(status:status))
    }
  }

  func testSelectedDocumentEditCoversExactlyTheOriginalUTF16RangeAndCaret() {
    let text = "a🟠b", range = NSRange(location:1,length:2)
    XCTAssertTrue(LiveEditDocument.selected(text,range:range,read:"🟠"))
    XCTAssertFalse(LiveEditDocument.selected(text,range:range,read:"b"))
    XCTAssertFalse(LiveEditDocument.selected(text,range:NSRange(location:1,length:0),read:""))
    XCTAssertFalse(LiveEditDocument.selected(text,range:NSRange(location:1,length:1),read:"a"))
    func holds(_ next: String, _ location: Int, _ literal: String = "new") -> Bool {
      LiveEditDocument.replaced(text,range:range,with:literal,after:.init(value:next,selection:NSRange(location:location,length:0)))
    }
    XCTAssertTrue(holds("anewb",4))
    XCTAssertFalse(holds("anewb",1))
    XCTAssertFalse(holds("anewc",4))
    XCTAssertFalse(holds(text,3,"🟠"))
    XCTAssertFalse(holds("ab",1,""))
  }

  func testReturnIsOnlyANewlineAtTheUnchangedCollapsedCaret() {
    func holds(_ text: String, _ caret: Int, _ selection: NSRange = NSRange(location:3,length:0)) -> Bool {
      LiveEditDocument.newlineMatches("a🟠b",selection:selection,
        after:.init(value:text,selection:NSRange(location:caret,length:0)))
    }
    XCTAssertTrue(holds("a🟠\nb",4))
    XCTAssertFalse(holds("a🟠\nb",3))
    XCTAssertFalse(holds("a🟠b\n",5))
    XCTAssertFalse(holds("a🟠\n",4,NSRange(location:3,length:1)))
    XCTAssertFalse(holds("a🟠\nb",4,NSRange(location:2,length:0)))
    XCTAssertFalse(holds("",0))
  }

  func testOnlyTheFocusedDocumentDescriptionCanHaveTheExpectedReadError() throws {
    let failure = LiveEditAttributes(values:[.absent(AXError.failure.rawValue)],actions:[])
    let plain = LiveEditAttributes(values:[],actions:[])
    func read(_ change: String = "") -> LiveEditScene<Int>? {
      var field = LiveNode(role:"AXTextArea", label:"", value:"", frame:box, handle:2, focused:true)
      field.enabledRead = nil
      let tree: LiveEditScene<Int>.Tree = [(1, "AXWindow", "", 0, change == "additional" ? failure : plain),
        (4,change == "web" ? "AXWebArea" : "AXScrollArea","",1,plain),
        (2,"AXTextArea","",2,change == "nowReadable" ? plain : failure)]
      return LiveEditScene(window:1, id:9, frame:frame, title:"Task", epoch:1, tree:tree,
        nodes:[field], selection:NSRange(location:0,length:0), complete:true, writableWithoutEnabled:true,
        document: change == "noFile" ? nil : Array((change == "another" ? "file:///b" : "file:///a").utf8))
    }
    let source = try XCTUnwrap(read())
    XCTAssertTrue(source.matches(try XCTUnwrap(read()),same: ==))
    XCTAssertFalse(source.matches(try XCTUnwrap(read("another")),same: ==))
    for fault in ["noFile", "additional", "web", "nowReadable"] { XCTAssertNil(read(fault),fault) }
  }
}
#endif
