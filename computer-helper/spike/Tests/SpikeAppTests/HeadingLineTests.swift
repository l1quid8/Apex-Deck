#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
import AppKit
import SpikeCore
@testable import SpikeApp

final class HeadingLineTests: XCTestCase {
  private func request(_ heading: String = "schedule",_ find: String = "Monday",_ text: String = "Friday") -> [String:Any] {
    ["kind":"replace_line","scope":"heading","heading":heading,"find":find,"text":text]
  }

  func testImplicitNameNeedsBothFileAndHeadingInTheSameDocument() throws {
    let ordinary = request()
    var named = ordinary
    named["scope"] = "named"
    let op = try XCTUnwrap(LiveDocumentOperation(named))
    let proof = try XCTUnwrap(op.heading)
    let original = Array("file:///tmp/Schedule.txt".utf8)
    let other = Array("file:///tmp/Backup.txt".utf8)
    XCTAssertNotNil(proof.focusedName(original))
    XCTAssertNil(proof.focusedName(other))
    XCTAssertNil(proof.focusedName(Array("file:///tmp/Schedule.old.txt".utf8)))
    XCTAssertNil(proof.focusedName(Array("file:///tmp/Schedule%20copy.txt".utf8)))
    XCTAssertNotNil(LiveDocumentOperation(ordinary)?.heading?.focusedName(other))
    XCTAssertNotEqual(LiveDocumentOperation(named),LiveDocumentOperation(ordinary))
    XCTAssertNil(op.resolve(value:"Backup\nMonday",selection:NSRange(location:0,length:0)))
    for value: Any in [false,NSNull(),"field","name",0] {
      named["scope"] = value
      XCTAssertNil(LiveDocumentOperation(named))
    }
    named.removeValue(forKey:"scope")
    XCTAssertNil(LiveDocumentOperation(named))
  }

  func testOneBodyLineInTheCurrentlyHeadedDocument() throws {
    let op = try XCTUnwrap(LiveDocumentOperation(request()))
    XCTAssertTrue(op.requiresSingleRange)
    let caret = NSRange(location:0,length:0)
    for newline in ["\n","\r\n"] {
      let input = ["Schedule","🍇","Monday","Next"].joined(separator:newline)
      let plan = try XCTUnwrap(op.resolve(value:input,selection:caret))
      XCTAssertEqual(plan.range, (input as NSString).range(of:"Monday"))
      XCTAssertEqual(plan.result,["Schedule","🍇","Friday","Next"].joined(separator:newline))
      XCTAssertEqual(plan.caret,NSRange(location:plan.range.location+6,length:0))
      XCTAssertFalse(plan.moveToEnd)
      XCTAssertFalse(plan.alreadySelected)
    }
    XCTAssertNotNil(op.resolve(value:"SCHEDULE\nMonday",selection:caret))
    XCTAssertNil(op.resolve(value:"Schedule\nMonday",selection:NSRange(location:0,length:1)))
    for other in ["Notes\nMonday","Schedule\nMonday morning","Schedule\nMonday\nMonday",
      "Schedule\nMonday\nschedule"," Schedule\nMonday","Schedule \nMonday","ſchedule\nMonday",
      "Schedule\nMonday\r\nFocus","Schedule\rMonday","Schedule\u{2028}Monday",
      "Schedule\nMondays\nMonday","Schedule\nOther Monday","Schedule\n Monday",
      "Schedule\nMonday\u{301}","Schedule\nMonday\n Schedule ","Schedule\nMonday\nSCHEDULE"] {
      XCTAssertNil(op.resolve(value:other,selection:caret),other)
    }
    let composed = try XCTUnwrap(LiveDocumentOperation(request("plan","café","tea")))
    XCTAssertNil(composed.resolve(value:"Plan\ncafe\u{301}",selection:caret))
    XCTAssertNotNil(composed.resolve(value:"Plan\ncafé",selection:caret))
  }

  func testHeadingIsADocumentConstraintAndNeverAFilePath() throws {
    for heading in [""," "," file","report ","report  title","user.txt","a/b","a:b","title\nname",
                    "file://name","v1","résumé","REPORT","t\u{200B}itle",String(repeating:"a",count:65)] {
      XCTAssertNil(LiveDocumentOperation(request(heading)))
    }
    XCTAssertNotNil(LiveDocumentOperation(request("field notes")))
    XCTAssertNil(LiveDocumentOperation(request("file","unchanged","unchanged")))
    var req = request()
    req["name"] = "Schedule.txt"
    XCTAssertNil(LiveDocumentOperation(req))
    req.removeValue(forKey:"heading")
    XCTAssertNil(LiveDocumentOperation(req))
    req = request()
    req["kind"] = "replace"
    XCTAssertNil(LiveDocumentOperation(req))
    let focused = try XCTUnwrap(LiveDocumentName(focusedDocument:Array("file:///tmp/Untitled.txt".utf8)))
    let location = URL(fileURLWithPath:"/tmp/Untitled.txt")
    XCTAssertEqual(LiveDocumentWindow.unique(focused,files:[location],count:1),0)
    XCTAssertNil(LiveDocumentWindow.unique(focused,files:[location,URL(fileURLWithPath:"/tmp/More.txt")],count:2))
    XCTAssertNil(LiveDocumentName(focusedDocument:Array("https://example.org/Untitled.txt".utf8)))
  }

  func testStopAfterSelectionLeavesTheOriginalTextAlone() throws {
    let op = try XCTUnwrap(LiveDocumentOperation(request()))
    let plan = try XCTUnwrap(op.resolve(value:"Schedule\nMonday",selection:NSRange(location:0,length:0)))
    var selects = 0, writes = 0
    enum Stop: Error { case now }
    XCTAssertThrowsError(try plan.apply(check:{ _ in throw Stop.now },select:{ _ in selects += 1 },
      write:{ _ in writes += 1 },verify:{ _,_ in false }))
    XCTAssertEqual(selects,1)
    XCTAssertEqual(writes,0)
  }
}
#endif
