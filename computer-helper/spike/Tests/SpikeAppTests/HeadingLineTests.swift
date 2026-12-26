#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
import AppKit
import SpikeCore
@testable import SpikeApp

final class HeadingLineTests: XCTestCase {
  private func request(_ heading: String = "schedule",_ find: String = "Monday",_ text: String = "Friday") -> [String:Any] {
    ["kind":"replace_words","scope":"heading","heading":heading,"find":find,"text":text]
  }

  private func address(_ path: String) -> [UInt8] { Array(URL(fileURLWithPath:path).absoluteString.utf8) }

  /// An older Host asked the person about a whole line, in a document whose file and first line both have the name.
  func testAnOlderHostsWholeLineIsRefusedRatherThanReadAsWords() {
    XCTAssertNotNil(LiveDocumentOperation(request()))
    for scope in ["heading","named"] {
      XCTAssertNil(LiveDocumentOperation(request().merging(["kind":"replace_line","scope":scope]) { $1 }))
    }
  }

  /// Everything was read once, and then another window is saved under the name or its first line is changed to it.
  func testAnotherDocumentThatTakesTheNameAtTheLastMomentStopsTheWrite() throws {
    let caret = NSRange(location:0,length:0)
    for scope in ["heading","named"] {
      let heading = try XCTUnwrap(LiveDocumentOperation(request().merging(["scope":scope]) { $1 })?.heading)
      let name = try XCTUnwrap(heading.focusedName(address("/tmp/Notes.txt"),text:"Schedule\nMonday"))
      let files = [URL(fileURLWithPath:"/tmp/Notes.txt"),URL(fileURLWithPath:"/tmp/Work.txt")]
      func write(_ file: URL?, _ text: String?) -> Bool {
        var wrote = false
        do {
          try LiveDocumentWindow.confirmEditor(value:"Schedule\nMonday",range:caret,gate:{},members:{
            LiveDocumentWindow.stillAlone(name,at:0,count:2,address:{ $0 == 0 ? files[0] : file },
              text:{ XCTAssertEqual($0,1); return text })
          },focused:{ .init(value:"Schedule\nMonday",selection:caret) })
          wrote = true
        } catch {}
        return wrote
      }
      XCTAssertTrue(write(files[1],"Groceries\nMonday"),scope)
      XCTAssertFalse(write(files[1],"Schedule\nMonday"),scope)
      XCTAssertEqual(write(URL(fileURLWithPath:"/tmp/Schedule.txt"),"Groceries"),scope == "heading",scope)
      XCTAssertFalse(write(files[1],nil),"its text no longer reads")
      XCTAssertFalse(write(nil,"Groceries"),"it is no longer a file")
    }
  }

  func testANameInWordsIsTheFileOrTheFirstLineOfTheDocument() throws {
    let ordinary = request()
    var named = ordinary
    named["scope"] = "named"
    let words = try XCTUnwrap(LiveDocumentOperation(named)?.heading)
    let headed = try XCTUnwrap(LiveDocumentOperation(ordinary)?.heading)
    // A first line names a document whatever its file is called.
    let other = "/tmp/Tom's notes & plans, v2.txt"
    for (file,text) in [("/tmp/Schedule.txt","Weekly\nMonday"),("/tmp/SCHEDULE.md","Monday"),("/tmp/schedule",""),
      (other,"Schedule\nMonday"),(other,"SCHEDULE\r\nMonday"),(other,"schedule"),("/tmp/Schedule.txt","Schedule\nMonday")] {
      XCTAssertNotNil(words.focusedName(address(file),text:text),file+text)
      let first = text.lowercased().hasPrefix("schedule")
      XCTAssertEqual(headed.focusedName(address(file),text:text) != nil,first,file+text)
    }
    for (file,text) in [(other,"Weekly\nMonday"),(other,"Weekly\nSchedule\nMonday"),(other,"Schedules\nMonday"),(other,"Schedule for June"),
      (other," Schedule\nMonday"),(other,"Schedule \nMonday"),(other,"ſchedule\nMonday"),(other,"\nSchedule"),(other,"Schedul\ne"),
      (other,""),("/tmp/Schedule.old.txt","Weekly"),("/tmp/Schedule copy.txt","Weekly"),("/tmp/Schedule/Weekly.txt","Weekly")] {
      XCTAssertNil(words.focusedName(address(file),text:text),file+text)
      XCTAssertNil(headed.focusedName(address(file),text:text),file+text)
    }
    XCTAssertNil(words.focusedName(address("/tmp/Schedule.txt"),text:nil))
    XCTAssertNil(words.focusedName(nil,text:"Schedule\nMonday"))
    XCTAssertNil(words.focusedName(Array("https://example.org/Schedule.txt".utf8),text:"Schedule\nMonday"))
    XCTAssertNotEqual(LiveDocumentOperation(named),LiveDocumentOperation(ordinary))
    for value: Any in [false,NSNull(),"field","name",0] {
      named["scope"] = value
      XCTAssertNil(LiveDocumentOperation(named))
    }
    named.removeValue(forKey:"scope")
    XCTAssertNil(LiveDocumentOperation(named))
  }

  func testAnotherOpenDocumentThatFitsTheNameTooIsNeverGuessedBetween() throws {
    func pick(_ front: String, _ text: String, _ others: [(String,String?)], scope: String = "named", at place: Int = 0) throws -> Int? {
      let heading = try XCTUnwrap(LiveDocumentOperation(request().merging(["scope":scope]) { $1 })?.heading)
      let name = try XCTUnwrap(heading.focusedName(address(front),text:text))
      var open: [(String,String?)] = others
      open.insert((front,nil),at:place)
      // The front document was read when it was named. Its words may change with the edit, so they aren't asked for again.
      return LiveDocumentWindow.unique(name,files:open.map { URL(fileURLWithPath:$0.0) },count:open.count,front:place) {
        XCTAssertNotEqual($0,place)
        return open[$0].1
      }
    }
    let file = "/tmp/Schedule.txt", weekly = "Weekly\nMonday"
    XCTAssertEqual(try pick(file,weekly,[]),0)
    XCTAssertEqual(try pick(file,weekly,[("/tmp/Report.txt","Report\nSchedule"),("/tmp/Schedule 2.txt","")]),0)
    XCTAssertEqual(try pick(file,weekly,[("/tmp/Report.txt","Report"),("/tmp/Notes.txt","Notes")],at:1),1)
    XCTAssertEqual(try pick("/tmp/a/Notes.txt","Schedule\nMonday",[("/tmp/b/Notes.txt","Groceries")]),0)
    for other: (String,String?) in [("/tmp/Report.txt","schedule\nTuesday"),("/tmp/Report.txt","Schedule"),("/tmp/Schedule.md","Report"),
      ("/tmp/b/Schedule.txt","Report"),("/tmp/Report.txt",nil)] {
      XCTAssertNil(try pick(file,weekly,[other]),other.0)
      XCTAssertNil(try pick("/tmp/Notes.txt","Schedule\nMonday",[("/tmp/Plan.txt","Plan"),other],at:2),other.0)
    }
    // "Headed" only ever means the first line.
    XCTAssertEqual(try pick("/tmp/Notes.txt","Schedule\nMonday",[(file,"Weekly")],scope:"heading"),0)
    XCTAssertNil(try pick("/tmp/Notes.txt","Schedule\nMonday",[("/tmp/Plan.txt","Schedule")],scope:"heading"))
    XCTAssertNil(try pick(file,"Schedule\nMonday",[("/tmp/Plan.txt",nil)],scope:"heading"))
  }

  func testWordsAreFoundWhereverTheyStandOnceAsWholeWords() throws {
    let caret = NSRange(location:0,length:0)
    func result(_ value: String, _ find: String = "Monday", _ text: String = "Friday") throws -> String? {
      let op = try XCTUnwrap(LiveDocumentOperation(request("schedule",find,text)))
      XCTAssertTrue(op.requiresSingleRange)
      guard let plan = op.resolve(value:value,selection:caret) else { return nil }
      XCTAssertEqual((value as NSString).substring(with:plan.range),find)
      XCTAssertEqual(plan.caret,NSRange(location:plan.range.location+text.utf16.count,length:0))
      XCTAssertFalse(plan.moveToEnd)
      XCTAssertFalse(plan.alreadySelected)
      return plan.result
    }
    for (value,expected) in [("Monday","Friday"),("Schedule\n🍇\nMonday\nNext","Schedule\n🍇\nFriday\nNext"),
      ("Schedule\r\n🍇 Monday\r\n","Schedule\r\n🍇 Friday\r\n"),("Standup on Monday at 9.","Standup on Friday at 9."),
      ("- Monday: standup","- Friday: standup"),("(Monday)","(Friday)"),("“Monday,” she said","“Friday,” she said"),
      ("Open Monday-Thursday","Open Friday-Thursday"),("Schedule\n Monday ","Schedule\n Friday "),
      // The same letters inside a longer word are another word, before or after the one that is meant.
      ("Mondays\nMonday","Mondays\nFriday"),("Monday\nBlueMonday Monday2","Friday\nBlueMonday Monday2"),
      ("Schedule\nMonday\nschedule","Schedule\nFriday\nschedule"),("One\nMonday\r\nTwo\rThree","One\nFriday\r\nTwo\rThree")] {
      XCTAssertEqual(try result(value),expected,value)
    }
    for value in ["","Schedule","Schedule\nTuesday","monday","Mondays","Monday's plan","Monday’s plan","BlueMonday","Monday2","Monday_plan",
      "Monday\u{301}","Monday\nMonday","Monday, then Monday","Schedule for Monday\nMonday"] {
      XCTAssertNil(try result(value),value)
    }
    XCTAssertEqual(try result("June 1, then June 10","June 1","June 2"),"June 2, then June 10")
    for value in ["June 10","June 1.5","June 1st","June 1 and June 1"] { XCTAssertNil(try result(value,"June 1","June 2"),value) }
    // A mark has a word edge on both sides, so a letter or digit right against it still makes a longer word.
    XCTAssertEqual(try result("C++11, then C++ (new)","C++","Java"),"C++11, then Java (new)")
    XCTAssertEqual(try result("US$5, then $5.","$5","$6"),"US$5, then $6.")
    for (value,find) in [("C++11 notes","C++"),("US$5 each","$5"),("Room#1","#1"),("50%off","50%")] {
      XCTAssertNil(try result(value,find),value)
    }
    XCTAssertNil(try result("a b a b a","a b a","c"))
    XCTAssertEqual(try result("今天会议取消","会议","讨论"),"今天讨论取消")
    XCTAssertEqual(try result("Plan\ncafé","café","tea"),"Plan\ntea")
    XCTAssertNil(try result("Plan\ncafe\u{301}","café","tea"))
    let op = try XCTUnwrap(LiveDocumentOperation(request()))
    XCTAssertNil(op.resolve(value:"Schedule\nMonday",selection:NSRange(location:0,length:1)))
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
    let heading = try XCTUnwrap(LiveDocumentOperation(request("field notes"))?.heading)
    let focused = try XCTUnwrap(LiveDocumentName(focusedDocument:address("/tmp/Untitled.txt"),heading:heading))
    XCTAssertNotEqual(focused,LiveDocumentName("Untitled.txt"))
    XCTAssertNil(LiveDocumentWindow.unique(focused,files:[URL(fileURLWithPath:"/tmp/Untitled.txt")],count:1))
    for address in ["https://example.org/Untitled.txt","file://elsewhere/Untitled.txt","file:///tmp/x%2FUntitled.txt","file:///tmp/"] {
      XCTAssertNil(LiveDocumentName(focusedDocument:Array(address.utf8),heading:heading),address)
    }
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
