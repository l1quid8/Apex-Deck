#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
import SpikeCore
@testable import SpikeApp

final class LiveBlankAddressTests: XCTestCase {
  private let start = ["phase":"stage","browser":"Brave","address":"https://example.org/","source":"blank"]
  private func with(_ key: String, _ value: String) -> [String:String] { start.merging([key:value]) { _,v in v } }

  func testAddressIsSeparateFromATitleAndNeverNormalizesCredentialsOrInput() throws {
    let draft = try XCTUnwrap(LiveTabTitle(start))
    let submit = try XCTUnwrap(LiveTabTitle(with("phase","load")))
    XCTAssertFalse(draft.opensLink)
    XCTAssertTrue(draft.units.isEmpty)
    XCTAssertEqual(draft.source,.blank)
    XCTAssertNotEqual(draft,submit)
    let action = try XCTUnwrap(submit.address)
    let stage = try XCTUnwrap(draft.address)
    XCTAssertTrue(action.follows(stage))
    XCTAssertFalse(stage.follows(action))
    XCTAssertFalse(action.follows(action))
    XCTAssertFalse(action.follows(try XCTUnwrap(LiveBlankAddress(with("browser","Chrome")))))
    XCTAssertFalse(action.follows(try XCTUnwrap(LiveBlankAddress(with("address","https://www.example.org/")))))
    for key in start.keys { XCTAssertNil(LiveTabTitle(start.filter { $0.key != key })) }
    for extra in ["title","action","disposition","tab_count","keys","url"] {
      XCTAssertNil(LiveTabTitle(with(extra,"unexpected")))
    }
    for address in ["http://example.org/","https://example.org","https://EXAMPLE.org/","https://example.org/.",
                    "https://example.org/?","https://example.org/#","https://example.org:443/","https://example.org//",
                    "https://例.org/","https://@example.org/","https://user@example.org/","https://example.org/../",
                    "https://exam%70le.org/","https://example.org/%0a","https://example.org/\n","file:///example.org/",
                    "https://127.0.0.1/","https://example.org/ path","https://example.org\\@other.org/"] {
      XCTAssertNil(LiveTabTitle(with("address",address)),address)
    }
    XCTAssertNil(LiveTabTitle(with("phase","return")))
    XCTAssertNil(LiveTabTitle(with("source","results")))
    XCTAssertNil(LiveTabTitle(with("browser","Preview")))
    XCTAssertNil(LiveTabTitle(["title":"Paris","disposition":"new_active","source":"blank"]))
  }

  func testBlankEvidenceRequiresBrowserOwnedDocumentAndAnEmptyAddressBar() throws {
    let stage = try XCTUnwrap(LiveBlankAddress(start))
    let load = try XCTUnwrap(LiveBlankAddress(with("phase","load")))
    XCTAssertFalse(stage.acceptsPage("about:blank"))
    XCTAssertTrue(stage.acceptsPage("brave://newtab/"))
    for url in ["about:srcdoc","about:blank#fragment","about:blank?","https://newtab/",
                "chrome-extension://newtab/","brave://newtab/settings","edge://newtab/"] {
      XCTAssertFalse(stage.acceptsPage(url))
    }
    for expected in [stage,load] {
      let value = expected.phase == .stage ? "" : expected.address
      let caret = NSRange(location:value.utf16.count,length:0)
      XCTAssertTrue(expected.acceptsField(value,selection:caret))
      XCTAssertFalse(expected.acceptsField(value+" ",selection:caret))
      XCTAssertFalse(expected.acceptsField(value,selection:NSRange(location:caret.location,length:1)))
      XCTAssertFalse(expected.acceptsField("https://other.org/",selection:caret))
      XCTAssertFalse(expected.acceptsField(value,selection:NSRange(location:1,length:0)))
    }
  }

  func testChromeExcludesPageSearchPopupsAndOtherNativeInputs() {
    let bounds = CGRect(x:0,y:0,width:900,height:600)
    let page = CGRect(x:0,y:95,width:900,height:505)
    let strip = CGRect(x:0,y:18,width:900,height:34)
    let bar = CGRect(x:125,y:55,width:510,height:26)
    for fault in ["ok","secure","role","missing","other","inPage","overlaps","outside","hover","popup",
                  "path","web","noBar","double","sheet","disabled","protected","composition","expanded"] {
      let path = ["path":["AXGroup"],"web":["AXGroup","AXWebArea","AXToolbar"],"noBar":["AXWindow"],
                  "double":["AXToolbar","AXToolbar"],"sheet":["AXToolbar","AXSheet"]][fault] ?? ["AXGroup","AXToolbar","AXGroup"]
      let frame = ["inPage":page,"overlaps":strip,"outside":bar.offsetBy(dx:700,dy:0)][fault] ?? bar
      let valid = LiveAddressBar.accepts(role:fault == "role" ? "AXComboBox":"AXTextField",
        subrole:fault == "missing" ? nil : fault == "secure" ? "AXSecureTextField":"",
        name:fault == "other" ? "Search":"Address and search bar", path:path, bounds:bounds,
        strip:strip,document:page,frame:frame,enabled:fault != "disabled",focused:fault != "hover",
        unprotected:fault != "protected",unmarked:fault != "composition",collapsed:fault != "expanded",
        quiet:fault != "popup")
      XCTAssertEqual(valid,fault == "ok",fault)
    }
  }

  func testExactAddressCannotOverrideSuggestionOrMarkedTextAtFinalDispatch() throws {
    let load = try XCTUnwrap(LiveBlankAddress(with("phase","load")))
    var end = CFRange(location:load.address.utf16.count,length:0)
    let caret = try XCTUnwrap(AXValueCreate(.cfRange,&end))
    var missing = AXError.noValue
    var unknown = AXError.attributeUnsupported
    let absent = try XCTUnwrap(AXValueCreate(.axError,&missing))
    let unsupported = try XCTUnwrap(AXValueCreate(.axError,&unknown))
    let good: [AnyObject] = [load.address as NSString,caret,kCFBooleanTrue,"" as NSString,[caret] as NSArray,
      kCFBooleanTrue,kCFBooleanFalse,[] as NSArray,absent]
    XCTAssertTrue(LiveAddressBar.confirmed(load,good))
    let source = try XCTUnwrap(CGEventSource(stateID:.privateState))
    for (index,value): (Int,AnyObject) in [(5,kCFBooleanFalse),(6,kCFBooleanTrue),(6,unsupported),(6,absent),
      (6,NSNumber(value:0)),(7,[caret] as NSArray),(7,unsupported),(8,caret),(8,unsupported),
      (2,kCFBooleanFalse),(4,[caret,caret] as NSArray),(0,"https://other.org/" as NSString)] {
      var current = good, posted = 0
      XCTAssertThrowsError(try Input.sendDocumentReturn(91,source:source,idle:{ _ in true },front:{ true },
        verify:{ XCTAssertTrue(LiveAddressBar.confirmed(load,current)) },
        recipient:{ LiveAddressBar.confirmed(load,current) },
        commit:{
          current[index] = value
          guard LiveAddressBar.confirmed(load,current) else { throw Refusal("field_changed") }
        },pair:{ pid,down,up,check in
          try SkyLight.deliverPair(pid,down:down,up:up,check:check,post:{ _,_ in posted += 1 },hold:{})
        }))
      XCTAssertEqual(posted,0,"attribute \(index)")
    }
  }

  func testOnlyACommittedPairCanReachReadback() throws {
    for outcome in ["missed","refused","ready","afterDown"] {
      let attempt = LiveAddressAttempt()
      let source = try XCTUnwrap(CGEventSource(stateID:.privateState))
      var posted = [CGEventType]()
      do {
        try Input.sendDocumentReturn(91,source:source,idle:{ _ in true },front:{ true },
          verify:{},recipient:{ true },commit:{
            try attempt.commit { if outcome == "refused" { throw Refusal("stale") } }
          },pair:{ pid,down,up,check in
            if outcome == "missed" { return }
            try SkyLight.deliverPair(pid,down:down,up:up,check:check,post:{ _,key in posted.append(key.type) },
              hold:{ if outcome == "afterDown" { throw Refusal("stopped") } })
          })
      } catch { XCTAssertTrue(["refused","afterDown"].contains(outcome)) }
      XCTAssertEqual(attempt.sent,["ready","afterDown"].contains(outcome))
      XCTAssertEqual(posted,attempt.sent ? [.keyDown,.keyUp] : [])
      if attempt.sent { XCTAssertThrowsError(try attempt.commit {}) }
    }
  }

  func testReadbackCanChangeOnlyThePreviouslySelectedTab() throws {
    typealias Strip = LiveTabStrip<Int>
    func snapshot(_ handles: [Int], _ titles: [String], selected: Int = 1, offset: Int = 0) throws -> Strip {
      var buttons = [Strip.Button]()
      for i in handles.indices {
        let box = CGRect(x:i*122+offset,y:5,width:120,height:24)
        buttons.append(.init(handle:handles[i],label:titles[i],selected:i == selected,frame:box))
      }
      return try XCTUnwrap(Strip(goal:nil,buttons:buttons,pageTitle:titles[selected],metrics:false))
    }
    let source = try snapshot([1,2],["Other","New Tab"])
    XCTAssertTrue(source.loadedSameTab(try snapshot([1,2],["Other","News"])))
    XCTAssertFalse(source.loadedSameTab(try snapshot([1,3],["Other","News"])))
    XCTAssertFalse(source.loadedSameTab(try snapshot([1,2],["Other","News"],selected:0)))
    XCTAssertFalse(source.loadedSameTab(try snapshot([1,2],["Other","News"],offset:1)))
    XCTAssertFalse(source.loadedSameTab(try snapshot([1,2],["Else","News"])))
    XCTAssertFalse(source.loadedSameTab(try snapshot([1,2,3],["Other","News","Ad"])))
  }
}
#endif
