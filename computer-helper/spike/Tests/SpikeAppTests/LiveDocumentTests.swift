#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
import AppKit
import SpikeCore
@testable import SpikeApp

final class LiveDocumentTests: XCTestCase {
  private func plan(_ operation: [String:Any], _ value: String, _ selection: NSRange? = nil) -> LiveDocumentPlan? {
    LiveDocumentOperation(operation)?.resolve(value:value,selection:selection ?? NSRange(location:value.utf16.count,length:0))
  }

  func testAppendRequiresCurrentLineAtEndWithUnambiguousLineEnding() {
    let op = ["kind":"new_line","text":"🍏"]
    XCTAssertEqual(plan(op,"One")?.result,"One\n🍏")
    XCTAssertEqual(plan(op,"One\r\nTwo")?.result,"One\r\nTwo\r\n🍏")
    XCTAssertEqual(plan(op,"One\r\nTwo")?.caret, NSRange(location:12,length:0))
    XCTAssertNil(plan(op,"One\nTwo",NSRange(location:3,length:0)))
    XCTAssertNil(plan(op,"One",NSRange(location:0,length:3)))
    for input in ["","One\n","One\rTwo","One\nTwo\r\nThree","Four\u{2028}Five"] {
      XCTAssertNil(plan(op,input))
    }
  }

  func testDocumentMenuOperationsCannotTargetTextOrTakeArguments() {
    for kind in ["undo", "save"] {
      let operation = LiveDocumentOperation(["kind":kind])
      XCTAssertNotNil(operation)
      XCTAssertNil(operation?.resolve(value:"scratch",selection:NSRange(location:7,length:0)))
      for key in ["path", "text", "shortcut", "target", "find", "ordinal", "menu"] {
        XCTAssertNil(LiveDocumentOperation(["kind":kind,key:"elsewhere"]))
      }
    }
    for kind in ["save_as","redo","undo_all","save_all"] {
      XCTAssertNil(LiveDocumentOperation(["kind":kind]))
    }
  }

  func testOnlyOneExactEnabledCommandWithItsStandardShortcutCanBePressed() {
    for command: LiveDocumentMenu.Command in [.undo,.save] {
      typealias Item = LiveDocumentMenu.Command.Item
      func item(_ name: String?, _ key: String?, modifiers: Int? = 0, enabled: Bool = true, press: Bool = true) -> Item {
        Item(name:name,key:key,modifiers:modifiers,enabled:enabled,press:press)
      }
      let title = command.title, key = command.key
      let expected = item(title,key)
      let alternate = item(command == .save ? "Save As…" : "Redo",key,modifiers:1)
      XCTAssertEqual(command.index(in:[alternate,expected]),1)
      XCTAssertNil(command.index(in:[]))
      XCTAssertNil(command.index(in:[expected,expected]))
      XCTAssertNil(command.index(in:[expected,item("Other",key)]))
      XCTAssertNil(command.index(in:[expected,item(nil,key,modifiers:nil)]))
      for wrong in [alternate,item(title,nil),item("Other",key),item("Undo",key),item("Save…",key),
          item(title,"A"),item(title,key,modifiers:1),item(title,key,modifiers:nil),
          item(title,key,enabled:false),item(title,key,press:false)] {
        XCTAssertNil(command.index(in:[wrong]))
      }
    }
  }

  func testUnreachableMenuSiblingAndChangesDuringDocumentCheckAreRefused() {
    for failure: AXError in [.failure,.cannotComplete,.invalidUIElement,.apiDisabled] {
      XCTAssertNil(LiveDocumentMenu.metadata(status:failure,value:nil))
    }
    XCTAssertNil(LiveDocumentMenu.metadata(status:.success,value:NSNumber(value:true)))
    XCTAssertEqual(LiveDocumentMenu.metadata(status:.noValue,value:nil),"")
    XCTAssertEqual(LiveDocumentMenu.metadata(status:.attributeUnsupported,value:nil),"")
    let command = LiveDocumentMenu.Command.undo
    let approved = LiveDocumentMenu.Command.Item(name:"Undo Typing",key:"Z",modifiers:0,enabled:true,press:true)
    for change in ["name","chord","duplicate","focus","identity","late","none"] {
      var records = [approved], handle = 1
      let target = LiveDocumentMenu.resolve(checkDocument:{
        if change == "name" { records[0] = .init(name:"Undo Paste",key:"Z",modifiers:0,enabled:true,press:true) }
        if change == "chord" { records[0] = .init(name:"Undo Typing",key:"X",modifiers:0,enabled:true,press:true) }
        if change == "duplicate" { records.append(approved) }
        if change == "identity" { handle += 1 }
      }, refresh:{ command.index(in:records) == 0 && handle == 1 ? handle : nil },
        stillFocused:{
          if change == "late" { records[0] = .init(name:"Undo Paste",key:"Z",modifiers:0,enabled:true,press:true) }
          return change != "focus"
        },ready:{ $0 == 1 && command.index(in:records) == 0 })
      XCTAssertEqual(target,change == "none" ? 1 : nil)
    }
  }

  func testAmbiguousOverlapsOrPartialGraphemesNeverBecomeRanges() {
    let replace = ["kind":"replace","find":"cat","text":"🦊"]
    XCTAssertNil(plan(replace,"cat cat"))
    XCTAssertNil(plan(replace,"Cat"))
    XCTAssertNil(plan(replace,"cat",NSRange(location:0,length:1)))
    XCTAssertEqual(plan(replace,"🐈 cat.")?.result,"🐈 🦊.")
    XCTAssertEqual(plan(replace,"🐈 cat.")?.caret, NSRange(location:5,length:0))
    let select: [String:Any] = ["kind":"select","find":"tea","ordinal":2]
    XCTAssertEqual(plan(select,"tea 🐾 tea")?.range,NSRange(location:7,length:3))
    XCTAssertNil(plan(select,"tea"))
    XCTAssertNil(plan(["kind":"select","find":"ana","ordinal":2],"banana"))
    XCTAssertNil(plan(["kind":"replace","find":"e","text":"f"],"e\u{301}"))
    XCTAssertNil(plan(["kind":"replace","find":"👩","text":"A"],"👩‍🎓"))
    XCTAssertNil(plan(["kind":"replace","find":"é","text":"z"],"e\u{301}"))
    XCTAssertNil(plan(["kind":"replace","find":"oo","text":"x"],"ooo"))
  }

  func testNoKeyControlOrCoercionCanBeSmuggledInsideARequest() {
    for raw in [["kind":"select","find":"k","ordinal":false] as [String:Any],
        ["kind":"select","find":"a","ordinal":1.0],["kind":"select","find":"b","ordinal":"1"],
        ["kind":"select","find":"b","ordinal":0],["kind":"replace","find":"a","text":"a"],
        ["kind":"replace","find":"a","text":"\n"],["kind":"new_line","text":"hello\tworld"],
        ["kind":"new_line","text":"a","keys":"return"],["kind":"new_line","text":"   "],
        ["kind":"select","find":"👩","ordinal":1,"app":"other"]] {
      XCTAssertNil(LiveDocumentOperation(raw))
    }
  }

  func testAnAXTimeoutOrCancellationAfterSelectionIsNeverReportedAsZeroEffects() throws {
    let p = try XCTUnwrap(plan(["kind":"replace","find":"old","text":"next"],"old plan"))
    for mode in ["before","timeout","after","otherWindow","write"] {
      let attempt = LiveDocumentAttempt()
      var calls = 0
      func post() throws {
        try attempt.set(gate:{
          if mode == "before" || (mode == "after" && attempt.sent) { throw LiveNotDelivered(code:"fence_closed") }
        },invoke:{
          calls += 1
          return mode == "timeout" || (mode == "write" && calls == 2) ? .cannotComplete : .success
        })
      }
      XCTAssertThrowsError(try p.apply(check:{ _ in
        if mode == "otherWindow" { throw LiveNotDelivered(code:"target_changed") }
      },select:{ _ in try post() },write:{ _ in try post() },verify:{ _,_ in XCTFail(); return false })) { error in
        let result = LiveHelperBackend.settled(error,sent:attempt.sent,acting:false)
        XCTAssertEqual(result is LiveNotDelivered,mode == "before",mode)
      }
      XCTAssertEqual(calls,mode == "before" ? 0 : mode == "write" ? 2 : 1)
    }
  }

  func testASelectOnlyRequestChecksContextBeforeVerifyingAndNeverWrites() throws {
    let p = try XCTUnwrap(plan(["kind":"select","find":"bus","ordinal":2],"bus and bus"))
    var phases = [String]()
    XCTAssertThrowsError(try p.apply(check:{ _ in
      phases.append("check")
      throw LiveNotDelivered(code:"target_changed")
    },select:{ _ in phases.append("select") },write:{ _ in XCTFail() },verify:{ _,_ in XCTFail(); return true }))
    XCTAssertEqual(phases,["select","check"])
  }

  func testASelectedRangeIsNeverRetriedOrRestoredOnInterruption() throws {
    let p = try XCTUnwrap(plan(["kind":"replace","find":"old","text":"next"],"old plan"))
    enum Stop: Error { case now }
    for stop in ["selection","check","write","verify","none"] {
      var trace = [String]()
      func log(_ phase: String) throws { trace.append(phase); if stop == phase { throw Stop.now } }
      do {
        let ok = try p.apply(check:{ _ in try log("check") },select:{ _ in try log("selection") },
          write:{ _ in try log("write") },verify:{ _,_ in try log("verify"); return true })
        XCTAssertTrue(ok && stop == "none")
      } catch { XCTAssertNotEqual(stop,"none") }
      let expected = ["selection","check","write","verify"]
      XCTAssertEqual(trace,Array(expected.prefix((expected.firstIndex(of:stop) ?? 3)+1)))
    }
  }
}
#endif
