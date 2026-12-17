import XCTest
@testable import SpikeCore

final class LiveProposalTests: XCTestCase {
  private struct Case: Decodable { let name: String; let input: String; let expect: String }

  private func cases() throws -> [Case] {
    try JSONDecoder().decode([Case].self, from: Data(liveProposalFixtureJSON.utf8))
  }

  func testFixtureCases() throws {
    let all = try cases()
    XCTAssertGreaterThanOrEqual(all.count, 40)
    for c in all {
      do {
        _ = try LiveProposal.decode(Data(c.input.utf8))
        XCTAssertEqual(c.expect, "ok", "\(c.name) decoded but expected \(c.expect)")
      } catch let e as LiveProposalError {
        XCTAssertEqual(e.code, c.expect, "\(c.name)")
      }
    }
  }

  /// The committed JSON copy (for the integrator to diff against the Rust fixture) must match the literal.
  func testFixtureFileMatchesLiteral() throws {
    let path = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("Fixtures/proposals.json")
    guard let data = try? Data(contentsOf: path) else { return }
    XCTAssertEqual(String(decoding: data, as: UTF8.self).trimmingCharacters(in: .newlines), liveProposalFixtureJSON)
  }

  func testEveryErrorCodeDecoderCanProduceIsCovered() throws {
    let codes = Set(try cases().map(\.expect))
    for code in ["ok", "malformed_json", "duplicate_key", "unknown_verb", "unknown_key", "missing_key", "bad_value", "too_large", "multiple_proposals", "incomplete"] {
      XCTAssertTrue(codes.contains(code), code)
    }
  }

  private func decode(_ s: String) throws -> LiveProposal { try LiveProposal.decode(Data(s.utf8)) }

  func testDecodedShapes() throws {
    let p = try decode(#"{"verb":"scroll","view":7,"ref":"e4","direction":"up","steps":3}"#)
    XCTAssertEqual(p.view, 7)
    XCTAssertEqual(p.verb, .scroll(ref: "e4", direction: "up", steps: 3))
    XCTAssertEqual(try decode(#"{"verb":"inspect","view":1,"crop":[1,2,3,4]}"#).verb, .inspect(.crop([1, 2, 3, 4])))
    XCTAssertEqual(try decode(#"{"verb":"point","view":1,"at":[5,6]}"#).verb, .point(.at([5, 6])))
    XCTAssertEqual(try decode(#"{"verb":"wait","view":1,"predicate":"window_changed","seconds":3}"#).verb,
      .wait(predicate: "window_changed", ref: nil, seconds: 3))
  }

  func testNoteKeptWhenPlainDroppedWhenCodey() throws {
    XCTAssertEqual(try decode(#"{"verb":"stop","view":1,"reason":"other","note":"All done here."}"#).note, "All done here.")
    for codey in ["Clicking at 12.5", "It is 40%", "color #ff00aa", "x=3", "at 12, 34", "10px wide", "0123456789abcdef"] {
      XCTAssertNil(try decode(#"{"verb":"stop","view":1,"reason":"other","note":"\#(codey)"}"#).note, codey)
    }
  }

  func testEscapedUnicodeNoteDecodes() throws {
    XCTAssertEqual(try decode(#"{"verb":"stop","view":1,"reason":"other","note":"café 😀"}"#).note, "café 😀")
    XCTAssertEqual((try? decode(#"{"verb":"stop","view":1,"reason":"other","note":"\ud83d"}"#)), nil)
  }

  func testByteLimitBoundary() throws {
    let head = #"{"verb":"stop","view":1,"reason":"other","note":""#, tail = #""}"#
    // 120-char note is far under 4 KiB; pad via whitespace to hit the exact byte limit.
    let base = head + String(repeating: "a", count: 20) + tail
    let pad = String(repeating: " ", count: LiveProposal.maxBytes - base.utf8.count)
    XCTAssertNoThrow(try decode(base + pad))
    XCTAssertThrowsError(try decode(base + pad + " ")) { XCTAssertEqual(($0 as? LiveProposalError)?.code, "too_large") }
  }

  func testInvalidUTF8IsMalformed() {
    XCTAssertThrowsError(try LiveProposal.decode(Data([0x7B, 0xFF, 0x7D]))) {
      XCTAssertEqual(($0 as? LiveProposalError)?.code, "malformed_json")
    }
  }

  func testDeepNestingCannotOverflowStack() {
    let deep = String(repeating: "[", count: 3000)
    XCTAssertThrowsError(try decode(deep))
    XCTAssertThrowsError(try decode(String(repeating: "{\"a\":", count: 1000)))
  }

  // MARK: binding and receipt

  private let session = String(repeating: "ab", count: 32)
  private let action = String(repeating: "cd", count: 16)

  func testBindingDecodesDriverSession() throws {
    let json = #"{"owner":{"kind":"driver_session","session":"\#(session)"},"planning_generation":7,"intent_revision":3,"view":21,"action_id":"\#(action)"}"#
    let b = try LiveBinding.decode(Data(json.utf8))
    XCTAssertEqual(b, LiveBinding(owner: .driverSession(session: session), planningGeneration: 7, intentRevision: 3, view: 21, actionID: action))
  }

  func testBindingThreadTurnDecodesButIsDistinct() throws {
    let json = #"{"owner":{"kind":"thread_turn","turn_token":"tok"},"planning_generation":1,"intent_revision":1,"view":1,"action_id":"\#(action)"}"#
    XCTAssertEqual(try LiveBinding.decode(Data(json.utf8)).owner, .threadTurn(turnToken: "tok"))
  }

  func testBindingRejectsBadDocuments() {
    let bads = [
      #"{"owner":{"kind":"driver_session","session":"abc"},"planning_generation":1,"intent_revision":1,"view":1,"action_id":"\#(action)"}"#,
      #"{"owner":{"kind":"driver_session","session":"\#(session)"},"planning_generation":1,"intent_revision":1,"view":1,"action_id":"ABCD"}"#,
      #"{"owner":{"kind":"driver_session","session":"\#(session)"},"planning_generation":1.5,"intent_revision":1,"view":1,"action_id":"\#(action)"}"#,
      #"{"owner":{"kind":"driver_session","session":"\#(session)"},"planning_generation":1,"intent_revision":1,"view":1,"view":2,"action_id":"\#(action)"}"#,
      #"{"owner":{"kind":"driver_session","session":"\#(session)"},"planning_generation":1,"intent_revision":1,"view":1}"#,
      #"{"owner":{"kind":"other"},"planning_generation":1,"intent_revision":1,"view":1,"action_id":"\#(action)"}"#,
    ]
    for b in bads { XCTAssertThrowsError(try LiveBinding.decode(Data(b.utf8)), b) }
  }

  func testReceiptJSONKeys() {
    let b = LiveBinding(owner: .driverSession(session: session), planningGeneration: 1, intentRevision: 1, view: 21, actionID: action)
    let r = LiveReceipt.refused(b, detail: "stale", stale: true).json
    XCTAssertEqual(r["status"] as? String, "stale")
    XCTAssertEqual(r["effects"] as? Int, 0)
    XCTAssertEqual(Set(r.keys), ["action_id", "view", "status", "effects", "detail", "next_view"])
    XCTAssertTrue(r["next_view"] is NSNull)
    XCTAssertEqual(LiveReceipt.Status.noVisibleChange.rawValue, "no_visible_change")
  }
}

// Embedded copy of Fixtures/proposals.json (SwiftPM cannot bundle it; Package.swift is not ours).
let liveProposalFixtureJSON = #"""
[
 {
  "name": "click",
  "input": "{\"verb\":\"click\",\"view\":21,\"ref\":\"e3\"}",
  "expect": "ok"
 },
 {
  "name": "click_whitespace",
  "input": "  {\"verb\" : \"click\" ,\n \"view\":21,\"ref\":\"e3\"}\n",
  "expect": "ok"
 },
 {
  "name": "click_max_ref",
  "input": "{\"verb\":\"click\",\"view\":1,\"ref\":\"e9999\"}",
  "expect": "ok"
 },
 {
  "name": "click_max_view",
  "input": "{\"verb\":\"click\",\"view\":18446744073709551615,\"ref\":\"e1\"}",
  "expect": "ok"
 },
 {
  "name": "inspect_ref",
  "input": "{\"verb\":\"inspect\",\"view\":2,\"ref\":\"e1\"}",
  "expect": "ok"
 },
 {
  "name": "inspect_crop",
  "input": "{\"verb\":\"inspect\",\"view\":2,\"crop\":[0,0,100,50]}",
  "expect": "ok"
 },
 {
  "name": "point_ref",
  "input": "{\"verb\":\"point\",\"view\":2,\"ref\":\"e12\"}",
  "expect": "ok"
 },
 {
  "name": "point_at",
  "input": "{\"verb\":\"point\",\"view\":2,\"at\":[10,20]}",
  "expect": "ok"
 },
 {
  "name": "scroll",
  "input": "{\"verb\":\"scroll\",\"view\":2,\"ref\":\"e4\",\"direction\":\"down\",\"steps\":5}",
  "expect": "ok"
 },
 {
  "name": "replace_field",
  "input": "{\"verb\":\"replace_field\",\"view\":2,\"ref\":\"e4\",\"value\":\"v1\"}",
  "expect": "ok"
 },
 {
  "name": "replace_field_v999",
  "input": "{\"verb\":\"replace_field\",\"view\":2,\"ref\":\"e4\",\"value\":\"v999\"}",
  "expect": "ok"
 },
 {
  "name": "wait_window",
  "input": "{\"verb\":\"wait\",\"view\":2,\"predicate\":\"window_changed\",\"seconds\":10}",
  "expect": "ok"
 },
 {
  "name": "wait_element",
  "input": "{\"verb\":\"wait\",\"view\":2,\"predicate\":\"element_appears\",\"ref\":\"e2\",\"seconds\":1}",
  "expect": "ok"
 },
 {
  "name": "ask",
  "input": "{\"verb\":\"ask\",\"view\":2,\"reason\":\"ambiguous_target\",\"candidates\":[\"e1\",\"e2\"]}",
  "expect": "ok"
 },
 {
  "name": "ask_empty",
  "input": "{\"verb\":\"ask\",\"view\":2,\"reason\":\"other\",\"candidates\":[]}",
  "expect": "ok"
 },
 {
  "name": "finish",
  "input": "{\"verb\":\"finish\",\"view\":2,\"refs\":[\"e1\"]}",
  "expect": "ok"
 },
 {
  "name": "finish_empty",
  "input": "{\"verb\":\"finish\",\"view\":2,\"refs\":[]}",
  "expect": "ok"
 },
 {
  "name": "stop",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"unsafe\"}",
  "expect": "ok"
 },
 {
  "name": "note_plain",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\",\"note\":\"Nothing matched your request.\"}",
  "expect": "ok"
 },
 {
  "name": "note_codey_dropped",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\",\"note\":\"Clicking at 12.5 now\"}",
  "expect": "ok"
 },
 {
  "name": "note_escaped_unicode",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\",\"note\":\"caf\\u00e9 \\ud83d\\ude00\"}",
  "expect": "ok"
 },
 {
  "name": "unknown_verb",
  "input": "{\"verb\":\"type\",\"view\":2}",
  "expect": "unknown_verb"
 },
 {
  "name": "unknown_verb_case",
  "input": "{\"verb\":\"Click\",\"view\":2,\"ref\":\"e1\"}",
  "expect": "unknown_verb"
 },
 {
  "name": "unknown_key",
  "input": "{\"verb\":\"click\",\"view\":2,\"ref\":\"e1\",\"x\":1}",
  "expect": "unknown_key"
 },
 {
  "name": "unknown_key_pid",
  "input": "{\"verb\":\"click\",\"view\":2,\"ref\":\"e1\",\"pid\":123}",
  "expect": "unknown_key"
 },
 {
  "name": "missing_view",
  "input": "{\"verb\":\"click\",\"ref\":\"e1\"}",
  "expect": "missing_key"
 },
 {
  "name": "missing_ref",
  "input": "{\"verb\":\"click\",\"view\":2}",
  "expect": "missing_key"
 },
 {
  "name": "missing_verb",
  "input": "{\"view\":2,\"ref\":\"e1\"}",
  "expect": "missing_key"
 },
 {
  "name": "inspect_neither",
  "input": "{\"verb\":\"inspect\",\"view\":2}",
  "expect": "missing_key"
 },
 {
  "name": "wait_element_no_ref",
  "input": "{\"verb\":\"wait\",\"view\":2,\"predicate\":\"value_changed\",\"seconds\":2}",
  "expect": "missing_key"
 },
 {
  "name": "duplicate_top",
  "input": "{\"verb\":\"click\",\"view\":2,\"ref\":\"e1\",\"ref\":\"e2\"}",
  "expect": "duplicate_key"
 },
 {
  "name": "duplicate_verb",
  "input": "{\"verb\":\"stop\",\"verb\":\"click\",\"view\":2,\"reason\":\"other\"}",
  "expect": "duplicate_key"
 },
 {
  "name": "duplicate_escaped",
  "input": "{\"verb\":\"click\",\"ver\\u0062\":\"stop\",\"view\":2,\"ref\":\"e1\"}",
  "expect": "duplicate_key"
 },
 {
  "name": "duplicate_nested",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\",\"note\":{\"a\":1,\"a\":2}}",
  "expect": "duplicate_key"
 },
 {
  "name": "float_view",
  "input": "{\"verb\":\"click\",\"view\":2.0,\"ref\":\"e1\"}",
  "expect": "bad_value"
 },
 {
  "name": "exp_view",
  "input": "{\"verb\":\"click\",\"view\":2e0,\"ref\":\"e1\"}",
  "expect": "bad_value"
 },
 {
  "name": "negative_view",
  "input": "{\"verb\":\"click\",\"view\":-1,\"ref\":\"e1\"}",
  "expect": "bad_value"
 },
 {
  "name": "zero_view",
  "input": "{\"verb\":\"click\",\"view\":0,\"ref\":\"e1\"}",
  "expect": "bad_value"
 },
 {
  "name": "bool_view",
  "input": "{\"verb\":\"click\",\"view\":true,\"ref\":\"e1\"}",
  "expect": "bad_value"
 },
 {
  "name": "string_view",
  "input": "{\"verb\":\"click\",\"view\":\"2\",\"ref\":\"e1\"}",
  "expect": "bad_value"
 },
 {
  "name": "null_view",
  "input": "{\"verb\":\"click\",\"view\":null,\"ref\":\"e1\"}",
  "expect": "bad_value"
 },
 {
  "name": "overflow_view",
  "input": "{\"verb\":\"click\",\"view\":18446744073709551616,\"ref\":\"e1\"}",
  "expect": "bad_value"
 },
 {
  "name": "ref_zero",
  "input": "{\"verb\":\"click\",\"view\":2,\"ref\":\"e0\"}",
  "expect": "bad_value"
 },
 {
  "name": "ref_leading_zero",
  "input": "{\"verb\":\"click\",\"view\":2,\"ref\":\"e01\"}",
  "expect": "bad_value"
 },
 {
  "name": "ref_five_digits",
  "input": "{\"verb\":\"click\",\"view\":2,\"ref\":\"e10000\"}",
  "expect": "bad_value"
 },
 {
  "name": "ref_uppercase",
  "input": "{\"verb\":\"click\",\"view\":2,\"ref\":\"E1\"}",
  "expect": "bad_value"
 },
 {
  "name": "ref_empty",
  "input": "{\"verb\":\"click\",\"view\":2,\"ref\":\"\"}",
  "expect": "bad_value"
 },
 {
  "name": "ref_number",
  "input": "{\"verb\":\"click\",\"view\":2,\"ref\":1}",
  "expect": "bad_value"
 },
 {
  "name": "scroll_steps_zero",
  "input": "{\"verb\":\"scroll\",\"view\":2,\"ref\":\"e1\",\"direction\":\"up\",\"steps\":0}",
  "expect": "bad_value"
 },
 {
  "name": "scroll_steps_six",
  "input": "{\"verb\":\"scroll\",\"view\":2,\"ref\":\"e1\",\"direction\":\"up\",\"steps\":6}",
  "expect": "bad_value"
 },
 {
  "name": "scroll_steps_float",
  "input": "{\"verb\":\"scroll\",\"view\":2,\"ref\":\"e1\",\"direction\":\"up\",\"steps\":2.5}",
  "expect": "bad_value"
 },
 {
  "name": "scroll_sideways",
  "input": "{\"verb\":\"scroll\",\"view\":2,\"ref\":\"e1\",\"direction\":\"left\",\"steps\":1}",
  "expect": "bad_value"
 },
 {
  "name": "replace_literal_value",
  "input": "{\"verb\":\"replace_field\",\"view\":2,\"ref\":\"e1\",\"value\":\"hello\"}",
  "expect": "bad_value"
 },
 {
  "name": "replace_ref_as_value",
  "input": "{\"verb\":\"replace_field\",\"view\":2,\"ref\":\"e1\",\"value\":\"e1\"}",
  "expect": "bad_value"
 },
 {
  "name": "replace_v0",
  "input": "{\"verb\":\"replace_field\",\"view\":2,\"ref\":\"e1\",\"value\":\"v0\"}",
  "expect": "bad_value"
 },
 {
  "name": "replace_v1000",
  "input": "{\"verb\":\"replace_field\",\"view\":2,\"ref\":\"e1\",\"value\":\"v1000\"}",
  "expect": "bad_value"
 },
 {
  "name": "wait_seconds_eleven",
  "input": "{\"verb\":\"wait\",\"view\":2,\"predicate\":\"window_changed\",\"seconds\":11}",
  "expect": "bad_value"
 },
 {
  "name": "wait_seconds_zero",
  "input": "{\"verb\":\"wait\",\"view\":2,\"predicate\":\"window_changed\",\"seconds\":0}",
  "expect": "bad_value"
 },
 {
  "name": "wait_bad_predicate",
  "input": "{\"verb\":\"wait\",\"view\":2,\"predicate\":\"forever\",\"seconds\":2}",
  "expect": "bad_value"
 },
 {
  "name": "wait_window_with_ref",
  "input": "{\"verb\":\"wait\",\"view\":2,\"predicate\":\"window_changed\",\"ref\":\"e1\",\"seconds\":2}",
  "expect": "bad_value"
 },
 {
  "name": "ask_six_candidates",
  "input": "{\"verb\":\"ask\",\"view\":2,\"reason\":\"other\",\"candidates\":[\"e1\",\"e2\",\"e3\",\"e4\",\"e5\",\"e6\"]}",
  "expect": "bad_value"
 },
 {
  "name": "ask_bad_reason",
  "input": "{\"verb\":\"ask\",\"view\":2,\"reason\":\"why\",\"candidates\":[]}",
  "expect": "bad_value"
 },
 {
  "name": "ask_candidate_not_ref",
  "input": "{\"verb\":\"ask\",\"view\":2,\"reason\":\"other\",\"candidates\":[\"x\"]}",
  "expect": "bad_value"
 },
 {
  "name": "finish_eleven",
  "input": "{\"verb\":\"finish\",\"view\":2,\"refs\":[\"e1\",\"e2\",\"e3\",\"e4\",\"e5\",\"e6\",\"e7\",\"e8\",\"e9\",\"e10\",\"e11\"]}",
  "expect": "bad_value"
 },
 {
  "name": "stop_bad_reason",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"because\"}",
  "expect": "bad_value"
 },
 {
  "name": "point_both",
  "input": "{\"verb\":\"point\",\"view\":2,\"ref\":\"e1\",\"at\":[1,1]}",
  "expect": "bad_value"
 },
 {
  "name": "at_wrong_length",
  "input": "{\"verb\":\"point\",\"view\":2,\"at\":[1,2,3]}",
  "expect": "bad_value"
 },
 {
  "name": "at_negative",
  "input": "{\"verb\":\"point\",\"view\":2,\"at\":[-1,2]}",
  "expect": "bad_value"
 },
 {
  "name": "at_float",
  "input": "{\"verb\":\"point\",\"view\":2,\"at\":[1.5,2]}",
  "expect": "bad_value"
 },
 {
  "name": "crop_zero_width",
  "input": "{\"verb\":\"inspect\",\"view\":2,\"crop\":[0,0,0,10]}",
  "expect": "bad_value"
 },
 {
  "name": "crop_three",
  "input": "{\"verb\":\"inspect\",\"view\":2,\"crop\":[0,0,10]}",
  "expect": "bad_value"
 },
 {
  "name": "crop_bool",
  "input": "{\"verb\":\"inspect\",\"view\":2,\"crop\":[0,0,true,10]}",
  "expect": "bad_value"
 },
 {
  "name": "note_empty",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\",\"note\":\"\"}",
  "expect": "bad_value"
 },
 {
  "name": "note_121",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\",\"note\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"}",
  "expect": "bad_value"
 },
 {
  "name": "note_newline",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\",\"note\":\"a\\nb\"}",
  "expect": "bad_value"
 },
 {
  "name": "note_number",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\",\"note\":5}",
  "expect": "bad_value"
 },
 {
  "name": "nesting_too_deep",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\",\"note\":[[[1]]]}",
  "expect": "bad_value"
 },
 {
  "name": "top_level_array",
  "input": "[{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\"}]",
  "expect": "bad_value"
 },
 {
  "name": "top_level_string",
  "input": "\"stop\"",
  "expect": "bad_value"
 },
 {
  "name": "oversize",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\",\"note\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"}",
  "expect": "too_large"
 },
 {
  "name": "two_objects",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\"}{\"verb\":\"stop\",\"view\":3,\"reason\":\"other\"}",
  "expect": "multiple_proposals"
 },
 {
  "name": "two_objects_newline",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\"}\n{\"verb\":\"click\",\"view\":3,\"ref\":\"e1\"}",
  "expect": "multiple_proposals"
 },
 {
  "name": "fenced",
  "input": "```json\n{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\"}\n```",
  "expect": "malformed_json"
 },
 {
  "name": "prose_prefix",
  "input": "Sure! {\"verb\":\"stop\",\"view\":2,\"reason\":\"other\"}",
  "expect": "malformed_json"
 },
 {
  "name": "trailing_comma",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\",}",
  "expect": "malformed_json"
 },
 {
  "name": "single_quotes",
  "input": "{'verb':'stop'}",
  "expect": "malformed_json"
 },
 {
  "name": "leading_zero_view",
  "input": "{\"verb\":\"click\",\"view\":02,\"ref\":\"e1\"}",
  "expect": "malformed_json"
 },
 {
  "name": "raw_newline_in_string",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\",\"note\":\"a\nb\"}",
  "expect": "malformed_json"
 },
 {
  "name": "bad_escape",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"o\\xther\"}",
  "expect": "malformed_json"
 },
 {
  "name": "trailing_garbage",
  "input": "{\"verb\":\"stop\",\"view\":2,\"reason\":\"other\"} x",
  "expect": "malformed_json"
 },
 {
  "name": "truncated",
  "input": "{\"verb\":\"click\",\"view\":2,\"ref\":\"e",
  "expect": "incomplete"
 },
 {
  "name": "truncated_after_colon",
  "input": "{\"verb\":",
  "expect": "incomplete"
 },
 {
  "name": "empty",
  "input": "",
  "expect": "incomplete"
 },
 {
  "name": "whitespace_only",
  "input": "  \n",
  "expect": "incomplete"
 }
]
"""#
