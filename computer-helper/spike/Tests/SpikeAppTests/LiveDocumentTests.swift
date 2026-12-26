#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
import AppKit
import SpikeCore
@testable import SpikeApp

final class LiveDocumentTests: XCTestCase {
  func testRaiseWaitsOnlyForItsOwnWindowAndStopsIfTheReadIsInterrupted() throws {
    enum Halt: Error { case stop }
    typealias Position = LiveDocumentWindow.Position
    func assess(_ inputs:[Position], interrupt:Int? = nil, expired:Bool = false) throws -> Int {
      var reads = 0
      try LiveDocumentWindow.waitForRaise(read:{ deadline in
        XCTAssertEqual(deadline,0.15)
        defer { reads += 1 }
        return inputs.indices.contains(reads) ? inputs[reads] : .source
      }, check:{
        if reads == interrupt { throw Halt.stop }
      }, now:{ expired && reads > 0 ? 1 : 0 }, pause:{})
      return reads
    }
    XCTAssertEqual(try assess([.source,.source,.destination]),3)
    XCTAssertEqual(try assess([.destination]),1)
    XCTAssertThrowsError(try assess([.other,.destination]))
    XCTAssertThrowsError(try assess([.destination],interrupt:1)) { XCTAssertTrue($0 is Halt) }
    XCTAssertThrowsError(try assess([.destination],expired:true))
    XCTAssertThrowsError(try assess([]))
  }

  private func plan(_ operation: [String:Any], _ value: String, _ selection: NSRange? = nil) -> LiveDocumentPlan? {
    LiveDocumentOperation(operation)?.resolve(value:value,selection:selection ?? NSRange(location:value.utf16.count,length:0))
  }

  func testGuardedSelectionVerifiesWholeSentenceAndWritesWithoutReselecting() throws {
    let source = "Plan. We are waiting. End."
    let range = NSRange(location:6,length:15)
    let op = ["kind":"replace_selection","unit":"sentence","text":"We are ready."]
    let p = try XCTUnwrap(plan(op,source,range))
    XCTAssertEqual(p.range,range)
    XCTAssertEqual(p.result,"Plan. We are ready. End.")
    XCTAssertEqual(p.caret,NSRange(location:19,length:0))
    var sent = [String]()
    XCTAssertTrue(try p.apply(check:{ XCTAssertEqual($0,range) },
      select:{ _ in XCTFail("Never select an existing range again") },write:{ sent.append($0) },
      verify:{ value,caret in value == p.result && caret == p.caret }))
    XCTAssertEqual(sent,["We are ready."])
    XCTAssertThrowsError(try p.apply(check:{ _ in throw Refusal("field_changed") },
      select:{ _ in XCTFail() },write:{ _ in XCTFail() },verify:{ _,_ in true }))
    for bad in [NSRange(location:6,length:0),NSRange(location:6,length:14),NSRange(location:5,length:16),
                NSRange(location:9,length:12),NSRange(location:0,length:21)] {
      XCTAssertNil(plan(op,source,bad))
    }
    let spanish = "¡Sí! ¿Cómo estás?"
    let question = (spanish as NSString).range(of:"¿Cómo estás?")
    XCTAssertEqual(plan(op,spanish,question)?.result,"¡Sí! We are ready.")
    XCTAssertNil(plan(op,spanish,NSRange(location:question.location+1,length:question.length-1)))
  }

  func testTheSpaceOrLineBreakSelectedWithASentenceIsPutBack() throws {
    let op = ["kind":"replace_selection","unit":"sentence","text":"We are ready."]
    let opening = "Plan. ", sentence = "We are waiting."
    for space in [" ","  ","\t","\u{A0}","\n","\r\n"," \n","\u{2029}"] {
      for next in ["","End.","\nEnd."] {
        let source = opening+sentence+space+next
        let range = NSRange(location:opening.utf16.count,length:(sentence+space).utf16.count)
        let p = try XCTUnwrap(plan(op,source,range),source.debugDescription)
        XCTAssertEqual(p.range,range)
        XCTAssertEqual(p.replacement,"We are ready."+space)
        XCTAssertEqual(p.result,opening+"We are ready."+space+next)
        XCTAssertEqual(p.caret,NSRange(location:(opening+"We are ready."+space).utf16.count,length:0))
        XCTAssertTrue(p.alreadySelected)
        XCTAssertFalse(p.moveToEnd)
      }
    }
    let gap = "We are waiting.  End."
    XCTAssertEqual(plan(op,gap,NSRange(location:0,length:16))?.result,"We are ready.  End.")
    // Another paragraph, another sentence, half a sentence and words that are already there change nothing.
    for (source,selected) in [("We are waiting.\n\nEnd.","We are waiting.\n\n"),("We are waiting.\n  End.","We are waiting.\n  "),
      ("We are waiting. End.","We are waiting. E"),("We are waiting. End.","waiting. "),("We are waiting. End."," "),
      ("Plan.  End."," End."),("We are ready. End.","We are ready. ")] {
      XCTAssertNil(plan(op,source,(source as NSString).range(of:selected)),selected.debugDescription)
    }
    let word = ["kind":"replace_selection","unit":"word","text":"tea"]
    XCTAssertNil(plan(word,"A cup here",NSRange(location:2,length:4)))
  }

  func testGuardedSelectionDistinguishesWordTextAndInvalidWire() {
    let s = "A café 🦋"
    let word = ["kind":"replace_selection","unit":"word","text":"tea"]
    let text = ["kind":"replace_selection","unit":"text","text":"tea"]
    for guarded in [word,text,["kind":"fill_blank","text":"tea"],
      ["kind":"insert_after","text":"tea","expected":"X"],
      ["kind":"line_after","text":"tea","expected":"X"]] {
      XCTAssertEqual(LiveDocumentOperation(guarded)?.requiresSingleRange,true)
    }
    XCTAssertEqual(LiveDocumentOperation(["kind":"new_line","text":"tea"])?.requiresSingleRange,false)
    let good = NSRange(location:2,length:4)
    XCTAssertEqual(plan(word,s,good)?.result,"A tea 🦋")
    XCTAssertNil(plan(word,s,NSRange(location:2,length:3)))
    XCTAssertNil(plan(word,s,NSRange(location:0,length:6)))
    XCTAssertEqual(plan(text,s,NSRange(location:0,length:6))?.result,"tea 🦋")
    XCTAssertEqual(plan(text,s,NSRange(location:7,length:2))?.result,"A café tea")
    XCTAssertNil(plan(text,s,NSRange(location:7,length:1)))
    XCTAssertNil(plan(text,s,NSRange(location:8,length:1)))
    XCTAssertNil(plan(text,"e\u{301}x",NSRange(location:0,length:1)))
    XCTAssertNil(plan(text,"tea",NSRange(location:0,length:3)))
    XCTAssertNil(plan(text,s))
    XCTAssertNil(plan(["kind":"new_line","text":"next"],s,good))
    XCTAssertNil(plan(["kind":"replace","find":"café","text":"tea"],s,good))
    for wire in [
      ["kind":"replace_selection","unit":"paragraph","text":"New"],
      ["kind":"replace_selection","text":"New"],
      ["kind":"replace_selection","unit":"word","text":"New","find":"X"],
      ["kind":"replace_selection","unit":"text","text":"A\nB"],
      ["kind":"replace_selection","unit":"text","text":String(repeating:"x",count:101)],
      ["kind":"replace_selection","unit":"sentence","text":"New","location":"0"],
      ["kind":"fill_blank","unit":"text","text":"New"]
    ] { XCTAssertNil(LiveDocumentOperation(wire)) }
  }

  func testCursorScopeRequiresAnExplicitExactSingleLineOperation() throws {
    let local = ["kind":"insert_after","expected":"Café ","text":"next"]
    let scoped = local.merging(["scope":"focused_editor"]) { $1 }
    let original = try XCTUnwrap(LiveDocumentOperation(local))
    XCTAssertNotEqual(LiveDocumentOperation(scoped),original)
    XCTAssertEqual(plan(scoped,"Café ")?.result,"Café next")
    XCTAssertNil(plan(scoped,"Cafe\u{301} "))
    XCTAssertNil(plan(scoped,"Café ",NSRange(location:4,length:0)))
    XCTAssertNil(plan(scoped,"Café ",NSRange(location:0,length:5)))
    for (key,bad) in [("scope","field"),("scope",""),("kind","line_after"),("kind","replace"),
      ("text","next\n"),("text","a\tb"),("expected",""),("other","field")] {
      var invalid = scoped
      invalid[key] = bad
      XCTAssertNil(LiveDocumentOperation(invalid),key)
    }
  }

  func testGuardedEditsMatchTheWholeValueAndCaretWithoutNormalization() throws {
    let source = "Été 🦋 "
    let line = ["kind":"line_after","expected":source,"text":"Next"]
    let insert = ["kind":"insert_after","expected":source,"text":"next"]
    let blank = ["kind":"fill_blank","text":"First"]
    XCTAssertEqual(plan(blank,"")?.result, "First")
    for other in [" ","\n","A"] { XCTAssertNil(plan(blank,other)) }
    // Only a new line can go somewhere other than right at the cursor.
    XCTAssertNil(plan(insert,source+"\n"))
    XCTAssertNil(plan(insert,source,NSRange(location:0,length:0)))
    for op in [line,insert] {
      for value in ["","Été 🦋","E\u{301}té 🦋 ",source+"\n\n",source+"Next","a"+source] {
        XCTAssertNil(plan(op,value))
      }
      XCTAssertNil(plan(op,source,NSRange(location:source.utf16.count-1,length:1)))
      let resolved = try XCTUnwrap(plan(op,source))
      let payload = op["kind"] == "line_after" ? "\nNext" : "next"
      XCTAssertEqual(resolved.result,source+payload)
      XCTAssertEqual(resolved.caret,NSRange(location:(source+payload).utf16.count,length:0))
      XCTAssertEqual(resolved.range,NSRange(location:source.utf16.count,length:0))
      var writes = [String]()
      enum Halt: Error { case changed }
      XCTAssertThrowsError(try resolved.apply(check:{ _ in throw Halt.changed },
        select:{ _ in XCTFail() },write:{ writes.append($0) },verify:{ _,_ in true }))
      XCTAssertTrue(writes.isEmpty)
      XCTAssertFalse(try resolved.apply(check:{ _ in },select:{ _ in XCTFail() },
        write:{ writes.append($0) },verify:{ _,_ in false }))
      XCTAssertEqual(writes,[payload])
    }
  }

  func testALineAfterTheWholeTextGoesToItsEndFromAnyCursorPosition() throws {
    let op = ["kind":"line_after","expected":"Agenda 🦋","text":"Budget"]
    for (value,payload) in [("Agenda 🦋","\nBudget"),("Agenda 🦋\n","Budget"),("Agenda 🦋\r\n","Budget")] {
      let end = NSRange(location:value.utf16.count,length:0)
      for location in [0,3,7,end.location] {
        let p = try XCTUnwrap(plan(op,value,NSRange(location:location,length:0)),"\(value.debugDescription) \(location)")
        XCTAssertEqual(p.range,end)
        XCTAssertEqual(p.result,value+payload)
        XCTAssertEqual(p.caret,NSRange(location:(value+payload).utf16.count,length:0))
        var steps = [String]()
        XCTAssertTrue(try p.apply(check:{ XCTAssertEqual($0,end); steps.append("check") },
          select:{ XCTAssertEqual($0,end); steps.append("move") },write:{ steps.append($0) },
          verify:{ $0 == p.result && $1 == p.caret }))
        XCTAssertEqual(steps,location == end.location ? ["check",payload] : ["move","check",payload])
        XCTAssertThrowsError(try p.apply(check:{ _ in throw Refusal("field_changed") },select:{ _ in },
          write:{ _ in XCTFail("changed after caret move") },verify:{ _,_ in true }))
      }
      for selected in [NSRange(location:0,length:6),NSRange(location:0,length:end.location),NSRange(location:end.location,length:1)] {
        XCTAssertNil(plan(op,value,selected))
      }
      XCTAssertNil(plan(op,value,NSRange(location:8,length:0)))
    }
    for value in ["agenda 🦋","Agenda 🦋\n\n","Agenda 🦋\n ","Agenda 🦋 \n","\nAgenda 🦋","Agenda 🦋\nMonday","Agenda 🦋\nMonday\n","Agenda 🦋\r","Agenda 🦋\u{2028}","\n"] {
      XCTAssertNil(plan(op,value,NSRange(location:0,length:0)),value.debugDescription)
      XCTAssertNil(plan(op,value),value.debugDescription)
    }
  }

  func testGuardedEditsRequireStrictIndependentLiterals() {
    for kind in ["line_after","insert_after"] {
      XCTAssertNotNil(LiveDocumentOperation(["kind":kind,"expected":"notes","text":"body"]))
      for invalid in ["", "  ", "B\nC", "\u{2029}",String(repeating:"a",count:101)] {
        XCTAssertNil(LiveDocumentOperation(["kind":kind,"expected":invalid,"text":"write"]))
        XCTAssertNil(LiveDocumentOperation(["kind":kind,"expected":"seed","text":invalid]))
      }
      XCTAssertNil(LiveDocumentOperation(["kind":kind,"expected":"notes"]))
      XCTAssertNil(LiveDocumentOperation(["kind":kind,"text":"body"]))
      XCTAssertNil(LiveDocumentOperation(["kind":kind,"text":"body","expected":"seed","name":"Cafe.txt"]))
      XCTAssertNil(LiveDocumentOperation(["kind":kind,"text":"body","expected":true]))
    }
    for kind in ["new_line","fill_blank"] {
      XCTAssertNil(LiveDocumentOperation(["kind":kind,"expected":"notes","text":"body"]))
    }
  }

  func testWindowChoiceNeedsAnExactUniqueLocalFileAndCompleteEnumeration() throws {
    let goal = try XCTUnwrap(LiveDocumentName("Notes.txt"))
    let match = URL(fileURLWithPath:"/tmp/Notes.txt")
    let other = URL(fileURLWithPath:"/tmp/Other.txt")
    func pick(_ files:[URL?], _ count:Int? = nil) -> Int? {
      LiveDocumentWindow.unique(goal,files:files,count:count ?? files.count)
    }
    XCTAssertEqual(pick([other, match]),1)
    XCTAssertEqual(pick([match]),0)
    XCTAssertNil(pick([match],2))
    XCTAssertNil(pick([match,nil]))
    XCTAssertNil(pick([URL(fileURLWithPath:"/elsewhere/Notes.txt"),match]))
    XCTAssertNil(pick([URL(fileURLWithPath:"/elsewhere/notes.TXT"),match]))
    XCTAssertNil(pick([URL(fileURLWithPath:"/tmp/notes.txt")]))
    XCTAssertNil(pick([URL(fileURLWithPath:"/tmp/LongerNotes.txt")]))
    for u in ["https://example.org/Notes.txt","file://elsewhere/Notes.txt","file:///tmp/Notes.txt/",
              "file:///tmp/Notes.txt?x","file:///tmp/Notes.txt#x","file:///tmp/x%2FNotes.txt",
              "file:///tmp/../Notes.txt","file:///tmp/%2E%2E/Notes.txt"] {
      XCTAssertNil(pick([URL(string:u)]),u)
    }
    XCTAssertNil(LiveDocumentOperation(["kind":"focus","name":"Notes.txt","text":"write"]))
    XCTAssertNil(LiveDocumentOperation(["kind":"focus","name":"Notes.txt"])?.resolve(
      value:"Notes",selection:NSRange(location:0,length:0)))
  }

  func testFileAtSameNameCannotInheritTheOldWindow() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at:folder,withIntermediateDirectories:false)
    defer { try? FileManager.default.removeItem(at:folder) }
    let original = folder.resolvingSymlinksInPath().appendingPathComponent("Daily.txt")
    try Data("test".utf8).write(to:original)
    let saved = try XCTUnwrap(LiveDocumentWindow.file(original))
    XCTAssertEqual(LiveDocumentWindow.file(original),saved)
    let other = original.deletingLastPathComponent().appendingPathComponent("Alias.txt")
    try FileManager.default.createSymbolicLink(at:other,withDestinationURL:original)
    XCTAssertNil(LiveDocumentWindow.file(other))
    try Data("test".utf8).write(to:original,options:.atomic)
    XCTAssertNotEqual(LiveDocumentWindow.file(original),saved)
  }

  func testNamedAppendMovesOnceThenChecksExactEndBeforeWriting() throws {
    let op = ["kind":"append","text":"🎗","name":"日誌.txt"]
    let value = "A🟠\n"
    let p = try XCTUnwrap(plan(op,value,NSRange(location:0,length:0)))
    let end = NSRange(location:4,length:0)
    XCTAssertEqual(p.range,end)
    XCTAssertEqual(p.result,value + "🎗")
    var steps = [String]()
    XCTAssertTrue(try p.apply(check:{ XCTAssertEqual($0,end); steps.append("check") },
      select:{ XCTAssertEqual($0,end); steps.append("move") },
      write:{ XCTAssertEqual($0,"🎗"); steps.append("write") },
      verify:{ $0 == value + "🎗" && $1 == NSRange(location:6,length:0) }))
    XCTAssertEqual(steps,["move","check","write"])
    XCTAssertThrowsError(try p.apply(check:{ _ in throw Refusal("stale") },select:{ _ in },
      write:{ _ in XCTFail("changed after caret move") },verify:{ _,_ in false }))
    let atEnd = try XCTUnwrap(plan(op,value))
    XCTAssertTrue(try atEnd.apply(check:{ _ in },select:{ _ in XCTFail("already at end") },
      write:{ _ in },verify:{ _,_ in true }))
    XCTAssertNil(plan(op,value,NSRange(location:0,length:1)))
    XCTAssertNil(plan(op,value,NSRange(location:2,length:0)))
    XCTAssertNil(plan(["kind":"append","name":"A.txt","text":"\u{301}"],"e"))
    for name in [".x","", "x.txt/", "a/b.txt","A.txt..","file:///tmp/A.txt","../a"," x","x ","x\u{202e}t"] {
      XCTAssertNil(LiveDocumentOperation(["kind":"append","text":"ok","name":name]))
    }
    XCTAssertNil(LiveDocumentOperation(["kind":"append","text":"ok"]))
    XCTAssertNil(LiveDocumentOperation(["kind":"append","text":"ok","name":"A.txt","path":"A.txt"]))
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

  func testAPlainEditChangesWholeWordsOnly() {
    let replace = ["kind":"replace","find":"Monday","text":"Friday"]
    XCTAssertNil(plan(replace,"Mondays are busy"))
    XCTAssertNil(plan(replace,"CyberMonday"))
    XCTAssertEqual(plan(replace,"Mondays start on Monday.")?.result,"Mondays start on Friday.")
    XCTAssertEqual(plan(["kind":"replace","find":"$5","text":"$6"],"It costs $5, not $50.")?.result,"It costs $6, not $50.")
    XCTAssertEqual(plan(["kind":"select","find":"Monday","ordinal":1],"Mondays")?.range,NSRange(location:0,length:6))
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
