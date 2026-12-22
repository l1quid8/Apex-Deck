import XCTest
import SpikeCore
@testable import SpikeApp

final class ApexDriverTests: XCTestCase {
  private let args: [String: Any] = ["snapshot": "read", "element": 1, "text": "secret"]
  private let selected = ApexDriver.State(value: "old", selection: NSRange(location: 0, length: 3))

  func testDraftInsertionProvesThePrefixAndEachCaretAndNeverRepeatsAnInterruptedBatch() throws {
    let prefix = "Café "
    let text = String(repeating:"x",count:15) + "🟠 end"
    for mode in ["ok","stop","caret","value","readback","before"] {
      var value = prefix, posted = 0
      var cursor = NSRange(location:prefix.utf16.count,length:0)
      let driver = try ApexDriver(args.merging(["text":text]) { $1 })
      func read() throws -> ApexDriver.State {
        if mode == "before" || (mode == "stop" && posted == 1) { throw Refusal("stopped") }
        if mode == "readback" && posted == 2 { throw Refusal("stale") }
        return .init(value:value,selection:cursor)
      }
      do {
        try driver.append(original:prefix,inspect:read,post:{ key,expected in
          guard case .text(let units) = key else { return XCTFail("unexpected Return") }
          if posted == 1 {
            if mode == "caret" { cursor.location -= 1 }
            if mode == "value" { value = "X" + value.dropFirst() }
          }
          try expected.validateDispatch(read())
          XCTAssertEqual(cursor,NSRange(location:value.utf16.count,length:0))
          XCTAssertLessThanOrEqual(units.count,16)
          posted += 1
          value += String(decoding:units,as:UTF16.self)
          cursor = NSRange(location:value.utf16.count,length:0)
        })
        XCTAssertEqual(mode,"ok")
        XCTAssertEqual(value,prefix+text)
      } catch {
        XCTAssertNotEqual(mode,"ok")
        if posted > 0 { XCTAssertTrue((error as? Refusal)?.code.contains("delivery_uncertain") == true) }
      }
      XCTAssertEqual(posted,mode == "before" ? 0 : ["ok","readback"].contains(mode) ? 2 : 1,mode)
    }
    let submitting = try ApexDriver(args.merging(["submit":true]) { $1 })
    XCTAssertThrowsError(try submitting.append(original:prefix,inspect:{ self.selected },post:{ _,_ in XCTFail() }))
  }

  func testOnlyDeclaredSingleLineReplacementsAreAccepted() throws {
    XCTAssertFalse(try ApexDriver(args).submit)
    for (key, value): (String, Any) in [
      ("text", ""), ("text", "x\t"), ("text", "send\n"), ("text", "x\r\n"), ("text", "a\u{2028}b"),
      ("text", "x\0"), ("text", "z" + String(repeating: "\u{301}", count: 18)),
      ("foreground", true), ("submit", 1), ("submit", "true"), ("element", true), ("element", 0),
      ("element", 1.5), ("snapshot", "")] {
      XCTAssertThrowsError(try ApexDriver(args.merging([key: value]) { $1 }))
    }
    for key in args.keys { XCTAssertThrowsError(try ApexDriver(args.filter { $0.key != key })) }
  }

  func testUTF16LimitBeforeFieldAccess() throws {
    let limit = String(repeating: "🌍", count: 256)
    let valid = args.merging(["text": limit, "submit": true]) { $1 }
    XCTAssertEqual(try ApexDriver(valid).text.utf16.count, 512)
    for text in [limit + "a", String(repeating: "a", count: 513)] {
      XCTAssertThrowsError(try ApexDriver(valid.merging(["text": text]) { $1 }))
    }
  }

  func testSessionLockReadOnlyStaleReadingAndBrowserAreRefusedBeforeInput() throws {
    for access in ["ask", "read"] {
      var unlocked = true
      let server = Server(turns: TurnRegistry(sessionAvailable: { unlocked }))
      let turn: [String: Any] = ["threadId": "t", "participantId": "p", "turnToken": String(repeating: "e", count: 64),
        "enabled": true, "effectiveAccess": access, "grantScope": "test"]
      _ = try server.turns.register(turn, control: -1)
      server.activeState.token = try server.turns.bind(turn, latch: server.latch)
      server.latch.setTap(true)
      func refused(_ reason: String) {
        XCTAssertThrowsError(try server.call(["name": "enter_text", "arguments": args], id: "enter")) {
          let code = ($0 as? Refusal)?.code ?? ""
          XCTAssertTrue(code.hasPrefix(reason), code)
          XCTAssertFalse(code.contains("secret"))
        }
      }
      refused(access == "read" ? "observation_only_access" : "reading_required")
      server.activeState.usingBrowser = true
      refused("browser_target")
      unlocked = false
      refused("session_locked_or_unavailable")
    }
  }

  func testMutatingNativeToolOnly() throws {
    let tool = try XCTUnwrap(Server.tools.first { $0["name"] as? String == "enter_text" })
    XCTAssertEqual((tool["annotations"] as? [String: Bool])?["readOnlyHint"], false)
    let schema = try XCTUnwrap(tool["inputSchema"] as? [String: Any])
    let properties = try XCTUnwrap(schema["properties"] as? [String: [String: Any]])
    XCTAssertEqual(properties["text"]?["maxLength"] as? Int, 512)
    XCTAssertEqual(schema["required"] as? [String], ["snapshot", "element", "text"])
    XCTAssertEqual(schema["additionalProperties"] as? Bool, false)
    XCTAssertTrue(BrowserBroker.nativeOnly("enter_text"))
    XCTAssertFalse(BrowserBroker.routes("enter_text", args, active: true))
  }

  func testNoKeysOnStaleValuePartialSelectionOrAlreadyMatchingText() throws {
    let driver = try ApexDriver(args)
    for state in [ApexDriver.State(value: "new", selection: selected.selection),
      ApexDriver.State(value: "old", selection: NSRange(location: 1, length: 2)), selected] {
      let original = state.value == "old" && state.selection == selected.selection ? "secret" : "old"
      XCTAssertThrowsError(try driver.replace(original: original, inspect: { state },
        post: { _, _ in XCTFail("unexpected event") }, wait: {}))
    }
  }

  func testDelayedReadbackAndUnicodeWithAndWithoutSubmit() throws {
    let text = String(repeating: "a", count: 15) + "🌍e\u{301}👩🏽‍💻"
    for submit in [false, true] {
      let request = try ApexDriver(["text": text, "submit": submit, "element": 1, "snapshot": "id"])
      var value = "", returns = 0, chunks = 0, waits = 0
      var state = selected
      let reply = try request.replace(original: "old", inspect: { state }, post: { key, expected in
        try expected.validateDispatch(state)
        switch key {
        case .enter:
          XCTAssertEqual(value, text)
          returns += 1
        case .text(let units):
          XCTAssertLessThanOrEqual(units.count, 16)
          let part = String(decoding: units, as: UTF16.self)
          if chunks == 0 { XCTAssertEqual(part.count, 15) }
          value += part
          chunks += 1
        }
      }, wait: {
        waits += 1
        state = ApexDriver.State(value: value, selection: NSRange(location: value.utf16.count, length: 0))
      })
      XCTAssertEqual(waits, chunks)
      XCTAssertEqual(returns, submit ? 1 : 0)
      XCTAssertTrue(value.utf16.elementsEqual(text.utf16))
      XCTAssertTrue(reply.contains("field=verified"))
      XCTAssertEqual(reply.contains("submission=unknown"), submit)
      XCTAssertFalse(reply.contains(text))
    }
  }

  func testWrongReadbackOrLostFocusNeverRetriesOrSubmits() throws {
    let driver = try ApexDriver(args.merging(["submit": true]) { $1 })
    for failure in ["field_focus_changed", "cancelled_or_stopped", "human_input_during_action", "wrong_value", "wrong_caret"] {
      var posts = [ApexDriver.Key]()
      XCTAssertThrowsError(try driver.replace(original: "old", inspect: {
        if posts.isEmpty { return self.selected }
        if failure == "wrong_value" { return .init(value: "WRONG!", selection: NSRange(location: 6, length: 0)) }
        if failure == "wrong_caret" { return .init(value: "secret", selection: NSRange(location: 0, length: 0)) }
        throw Refusal(failure)
      }, post: { key, _ in posts.append(key) }, wait: {})) { error in
        let code = (error as? Refusal)?.code ?? ""
        XCTAssertTrue(code.contains("retry=unsafe"))
        XCTAssertFalse(code.contains("secret"))
      }
      XCTAssertEqual(posts, [.text(Array("secret".utf16))])
    }
  }

  func testAutocompleteAfterVerificationBlocksReturnEvenWithFocusIntact() throws {
    let request = try ApexDriver(args.merging(["submit": true]) { $1 })
    for change in ["autocomplete", "selection"] {
      var state = selected
      var events = [ApexDriver.Key]()
      XCTAssertThrowsError(try request.replace(original: "old", inspect: { state }, post: { key, expected in
        if key == .enter {
          state = change == "autocomplete"
            ? .init(value: "secret.com", selection: state.selection)
            : .init(value: state.value, selection: NSRange(location: 0, length: 6))
        }
        try expected.validateDispatch(state)
        events.append(key)
        state = .init(value: "secret", selection: NSRange(location: 6, length: 0))
      }, wait: {})) { error in
        XCTAssertTrue((error as? Refusal)?.code.contains("field_changed_before_dispatch") == true)
      }
      XCTAssertEqual(events, [.text(Array("secret".utf16))])
    }
  }

  func testHumanTakeoverBetweenChunksStopsDelivery() throws {
    let latch = Latch()
    latch.start()
    latch.setTap(true)
    let epoch = latch.state().0
    latch.beginAction("trial")
    defer { latch.endAction("trial") }
    let request = try ApexDriver(["snapshot": "id", "element": 1, "text": String(repeating: "x", count: 32), "submit": true])
    var count = 0
    XCTAssertThrowsError(try request.replace(original: "old", inspect: {
      try latch.check("trial", epoch: epoch)
      return self.selected
    }, post: { _, _ in count += 1; latch.motion() }, wait: {}))
    XCTAssertEqual(count, 1)
  }

  func testRepaintIsInsufficientEvenWhenTheLegacyCheckSeesAChange() throws {
    let before = ActionView(windowTitle: "first", focusedValue: 1)
    let after = ActionView(windowTitle: "second", focusedValue: 1)
    XCTAssertEqual(ActionCheck.changed(before, after), true)
    let driver = try ApexDriver(args.merging(["submit": true]) { $1 })
    var events = [ApexDriver.Key]()
    XCTAssertThrowsError(try driver.replace(original: "old", inspect: { self.selected },
      post: { key, _ in events.append(key) }, wait: {}))
    XCTAssertEqual(events.count, 1)
    XCTAssertFalse(events.contains(.enter))
  }
}
