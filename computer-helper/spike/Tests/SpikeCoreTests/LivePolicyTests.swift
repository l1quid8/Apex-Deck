import XCTest
@testable import SpikeCore

final class LiveKeysTests: XCTestCase {
  func testComboAllowlistMatchesTheHost() {
    for ok in ["return", "tab", "escape", "cmd+t", "cmd+shift+n", "down", "space", "delete", "cmd+a", "fn+f5", "ctrl+option+left", "a", "7", "f12"] {
      XCTAssertTrue(LiveKeys.isCombo(ok), ok)
    }
    for bad in ["", "+", "cmd+", "cmd+rm -rf", "cmd+t; ls", "Cmd+T", "cmd+cmd+t", "t+cmd", "cmd+q", "shift+cmd+q",
      "cmd+option+escape", "super+t", "cmd+tt", "cmd + t", "cmd+return+tab", "return\n", "f13", "cmd+shift+option+ctrl+fn+x+y"] {
      XCTAssertFalse(LiveKeys.isCombo(bad), bad)
    }
  }

  func testUcuNamesResolveToRealKeyCodes() {
    XCTAssertEqual(LiveKeys.ucuName("cmd+shift+n"), "Cmd-Shift-N")
    XCTAssertEqual(LiveKeys.ucuName("delete"), "Backspace")
    for combo in ["return", "tab", "escape", "space", "delete", "forwarddelete", "up", "down", "left", "right", "home", "end", "pageup", "pagedown",
      "minus", "equal", "leftbracket", "rightbracket", "backslash", "semicolon", "quote", "comma", "period", "slash", "grave", "f1", "f9", "f12",
      "cmd+a", "cmd+0", "option+z", "ctrl+fn+left"] {
      guard let name = LiveKeys.ucuName(combo) else { return XCTFail(combo) }
      XCTAssertNotNil(Policy.key(name), "\(combo) -> \(name)")
    }
    for letter in "abcdefghijklmnopqrstuvwxyz0123456789" {
      XCTAssertNotNil(LiveKeys.ucuName(String(letter)).flatMap { Policy.key($0) }, String(letter))
    }
  }

  func testTypeTextRulesAllowNoControlCharacters() {
    XCTAssertTrue(LivePolicy.typeTextOK("a b c"))
    for hidden in ["a\nb", "a\tb", "hello\n", "hello\n\n", "a\u{85}b", "a\u{7f}b"] {
      XCTAssertFalse(LivePolicy.typeTextOK(hidden), hidden)
    }
    XCTAssertTrue(LivePolicy.typeTextOK(String(repeating: "x", count: 4000)))
    for bad in ["", String(repeating: "x", count: 4001), "a\rb", "a\u{1b}b", "a\u{2028}b", "a\u{0}b"] {
      XCTAssertFalse(LivePolicy.typeTextOK(bad), bad)
    }
    XCTAssertFalse(LivePolicy.fieldValueOK("a\nb"))
    // A line break by itself is no exception to this rule: `check` lets it through where the cursor is, and nowhere else.
    XCTAssertFalse(LivePolicy.typeTextOK(LivePolicy.newLine))
  }
}

final class LivePolicyTests: XCTestCase {
  let session = String(repeating: "ab", count: 32)
  func id(_ n: Int) -> String { String(format: "%032x", n) }

  func state(fence: Bool = true, takeover: Bool = false) -> LiveHelperState {
    LiveHelperState(session: session, generation: 7, intent: 3, latestView: 21, fenceOpen: fence, takeover: takeover)
  }
  func binding(action: Int = 1, owner: LiveBinding.Owner? = nil, gen: UInt64 = 7, intent: UInt64 = 3, view: UInt64 = 21) -> LiveBinding {
    LiveBinding(owner: owner ?? .driverSession(session: session), planningGeneration: gen, intentRevision: intent, view: view, actionID: id(action))
  }
  func proposal(_ json: String) -> LiveProposal { try! LiveProposal.decode(Data(json.utf8)) }
  let click = #"{"verb":"click","view":21,"ref":"e3"}"#

  func admit(_ p: String, level: LiveLevel = .supervised, b: LiveBinding? = nil, s: LiveHelperState? = nil,
    value: String? = nil, ledger: LiveActionLedger = LiveActionLedger()) -> LiveDecision {
    LivePolicy.admit(level: level, binding: b ?? binding(), state: s ?? state(), proposal: proposal(p), value: value, ledger: ledger)
  }

  func testSupervisedClickAllowed() {
    XCTAssertEqual(admit(click), .allow(.click(ref: "e3")))
  }

  func testScrollAndReplaceAllowed() {
    XCTAssertEqual(admit(#"{"verb":"scroll","view":21,"ref":"e3","direction":"down","steps":2}"#),
      .allow(.scroll(ref: "e3", direction: "down", steps: 2)))
    XCTAssertEqual(admit(#"{"verb":"replace_field","view":21,"ref":"e3","value":"v1"}"#, value: "Hello"),
      .allow(.replaceField(ref: "e3", text: "Hello")))
  }

  /// Opening an item is judged as a click is: the same view, fence, takeover, level and one use of an id.
  func testOpenItemIsAnEffectUnderEveryRuleOfAClick() {
    let open = #"{"verb":"open_item","view":21,"ref":"e3"}"#, ledger = LiveActionLedger()
    XCTAssertEqual(admit(open, ledger: ledger), .allow(.openItem(ref: "e3")))
    XCTAssertEqual(admit(open, ledger: ledger), .refuse("replayed"))
    XCTAssertEqual(admit(open, value: "x"), .refuse("unexpected_value"))
    XCTAssertEqual(admit(open, level: .preview), .refuse("not_supervised"))
    XCTAssertEqual(admit(open, s: state(takeover: true)), .refuse("takeover"))
    XCTAssertEqual(admit(open, s: state(fence: false)), .refuse("fence_closed"))
    XCTAssertEqual(admit(open, b: binding(gen: 6)), .refuse("stale"))
    XCTAssertEqual(admit(#"{"verb":"open_item","view":20,"ref":"e3"}"#), .refuse("stale"))
    XCTAssertEqual(admit(open, b: binding(owner: .threadTurn(turnToken: "t"))), .refuse("wrong_owner"))
  }

  func testPreviewLevelRefusesEveryEffect() {
    for p in [click, #"{"verb":"scroll","view":21,"ref":"e3","direction":"down","steps":2}"#] {
      XCTAssertEqual(admit(p, level: .preview), .refuse("not_supervised"))
    }
    XCTAssertEqual(admit(#"{"verb":"replace_field","view":21,"ref":"e3","value":"v1"}"#, level: .preview, value: "x"), .refuse("not_supervised"))
  }

  func testNonEffectVerbsAreNoEffectAtBothLevels() {
    let verbs = [#"{"verb":"point","view":21,"ref":"e1"}"#, #"{"verb":"inspect","view":21,"ref":"e1"}"#,
      #"{"verb":"wait","view":21,"predicate":"window_changed","seconds":2}"#,
      #"{"verb":"ask","view":21,"reason":"other","candidates":[]}"#, #"{"verb":"finish","view":21,"refs":[]}"#,
      #"{"verb":"stop","view":21,"reason":"other"}"#]
    for v in verbs {
      for level in [LiveLevel.preview, .supervised] {
        // closed fence and no cue needed: they never post input
        XCTAssertEqual(admit(v, level: level, s: state(fence: false)), .noEffect, v)
      }
    }
  }

  func testNoEffectVerbsStillNeedAFreshBinding() {
    XCTAssertEqual(admit(#"{"verb":"point","view":21,"ref":"e1"}"#, b: binding(gen: 6)), .refuse("stale"))
  }

  func testStaleBindingFields() {
    XCTAssertEqual(admit(click, b: binding(gen: 6)), .refuse("stale"))
    XCTAssertEqual(admit(click, b: binding(intent: 2)), .refuse("stale"))
    XCTAssertEqual(admit(click, b: binding(view: 20)), .refuse("stale"))
    XCTAssertEqual(admit(#"{"verb":"click","view":20,"ref":"e3"}"#), .refuse("stale"))   // proposal view ≠ binding view
    var older = state(); older.latestView = 22
    XCTAssertEqual(admit(click, s: older), .refuse("stale"))   // latest view only
  }

  func testOwnerAndSession() {
    XCTAssertEqual(admit(click, b: binding(owner: .threadTurn(turnToken: "t"))), .refuse("wrong_owner"))
    XCTAssertEqual(admit(click, b: binding(owner: .driverSession(session: String(repeating: "cd", count: 32)))), .refuse("wrong_session"))
    XCTAssertEqual(admit(click, b: binding(owner: .driverSession(session: "short"))), .refuse("bad_binding"))
    XCTAssertEqual(admit(click, b: LiveBinding(owner: .driverSession(session: session), planningGeneration: 7, intentRevision: 3, view: 21, actionID: "XYZ")), .refuse("bad_binding"))
  }

  func testTakeoverAndFence() {
    XCTAssertEqual(admit(click, s: state(takeover: true)), .refuse("takeover"))
    XCTAssertEqual(admit(click, s: state(fence: false)), .refuse("fence_closed"))
  }

  func testReplayRefusedEvenAfterRefusedDispatchAndAcrossBindings() {
    let ledger = LiveActionLedger()
    XCTAssertEqual(admit(click, ledger: ledger), .allow(.click(ref: "e3")))
    XCTAssertEqual(admit(click, ledger: ledger), .refuse("replayed"))
    // same id after a generation bump is still burnt
    XCTAssertEqual(admit(click, b: binding(gen: 8), s: LiveHelperState(session: session, generation: 8, intent: 3, latestView: 21, fenceOpen: true, takeover: false), ledger: ledger), .refuse("replayed"))
    XCTAssertEqual(admit(click, b: binding(action: 2), ledger: ledger), .allow(.click(ref: "e3")))
  }

  func testRefusedAdmissionDoesNotBurnTheID() {
    let ledger = LiveActionLedger()
    XCTAssertEqual(admit(click, s: state(fence: false), ledger: ledger), .refuse("fence_closed"))
    XCTAssertFalse(ledger.contains(id(1)))
    XCTAssertEqual(admit(click, ledger: ledger), .allow(.click(ref: "e3")))
  }

  func testCheckDoesNotRecord() {
    let ledger = LiveActionLedger()
    _ = LivePolicy.check(level: .supervised, binding: binding(), state: state(), proposal: proposal(click), ledger: ledger)
    XCTAssertFalse(ledger.contains(id(1)))
  }

  func testLedgerBoundedTo256() {
    let ledger = LiveActionLedger()
    for n in 0..<300 { XCTAssertTrue(ledger.record(id(n))) }
    XCTAssertFalse(ledger.contains(id(0)))
    XCTAssertFalse(ledger.contains(id(43)))
    XCTAssertTrue(ledger.contains(id(44)))
    XCTAssertTrue(ledger.contains(id(299)))
    XCTAssertFalse(ledger.record(id(299)))
  }

  func testValueRules() {
    let rf = #"{"verb":"replace_field","view":21,"ref":"e3","value":"v1"}"#
    XCTAssertEqual(admit(rf), .refuse("needs_value"))
    XCTAssertEqual(admit(click, value: "x"), .refuse("unexpected_value"))
    XCTAssertEqual(admit(#"{"verb":"point","view":21,"ref":"e1"}"#, value: "x"), .refuse("unexpected_value"))
    XCTAssertEqual(admit(rf, value: ""), .refuse("invalid_value"))
    XCTAssertEqual(admit(rf, value: "line\nbreak"), .refuse("invalid_value"))
    XCTAssertEqual(admit(rf, value: "tab\there"), .refuse("invalid_value"))
    XCTAssertEqual(admit(rf, value: "nul\u{0}"), .refuse("invalid_value"))
    XCTAssertEqual(admit(rf, value: String(repeating: "a", count: 513)), .refuse("invalid_value"))
    XCTAssertEqual(admit(rf, value: String(repeating: "a", count: 512)), .allow(.replaceField(ref: "e3", text: String(repeating: "a", count: 512))))
  }

  func testGraphemeAndUTF16Limits() {
    // 16 UTF-16 units in one grapheme is allowed, 17 is not (same as ApexDriver).
    let ok = "e" + String(repeating: "\u{0301}", count: 14)           // 1 + 14 = 15 units
    let tooLong = "e" + String(repeating: "\u{0301}", count: 16)      // 17 units
    XCTAssertTrue(LivePolicy.fieldValueOK(ok))
    XCTAssertFalse(LivePolicy.fieldValueOK(tooLong))
    // 257 two-unit emoji = 514 units > 512
    XCTAssertFalse(LivePolicy.fieldValueOK(String(repeating: "😀", count: 257)))
    XCTAssertTrue(LivePolicy.fieldValueOK(String(repeating: "😀", count: 256)))
  }

  func testFieldRulesMatchApexDriverAnchors() {
    XCTAssertEqual(LivePolicy.maxUTF16Units, 512)
  }
}
