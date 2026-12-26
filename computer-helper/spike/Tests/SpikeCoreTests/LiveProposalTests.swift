import XCTest
@testable import SpikeCore

final class LiveProposalTests: XCTestCase {
  private struct Case: Decodable { let name: String; let input: String; let expect: String }

  /// The shared fixture file. Its bytes are asserted identical to docs/apexdriver/fixtures/proposals.json
  /// by the Rust test `computer_live::tests::swift_fixture_copy_is_byte_identical`.
  private func cases() throws -> [Case] {
    let path = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("Fixtures/proposals.json")
    return try JSONDecoder().decode([Case].self, from: try Data(contentsOf: path))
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

  /// The Host's own step for what a double-click does. It names one listed item and nothing else.
  func testOpenItemTakesARefAndNothingElse() throws {
    let p = try decode(#"{"verb":"open_item","view":4,"ref":"e12","note":"Opening it."}"#)
    XCTAssertEqual(p.verb, .openItem(ref: "e12"))
    XCTAssertEqual(p.view, 4); XCTAssertEqual(p.note, "Opening it.")
    XCTAssertEqual(try decode(#"{"verb":"open_item","ref":"e12","view":4}"#).verb, .openItem(ref: "e12"))
    for (json, code) in [(#"{"verb":"open_item","view":4}"#, "missing_key"), (#"{"verb":"open_item","ref":"e12"}"#, "missing_key"),
      (#"{"verb":"open_item","view":4,"at":[5,6]}"#, "unknown_key"), (#"{"verb":"open_item","view":4,"ref":"e12","at":[5,6]}"#, "unknown_key"),
      (#"{"verb":"open_item","view":4,"ref":"e12","value":"v1"}"#, "unknown_key"), (#"{"verb":"open_item","view":4,"ref":"e12","keys":"return"}"#, "unknown_key"),
      (#"{"verb":"open_item","view":4,"ref":"Report"}"#, "bad_value"), (#"{"verb":"open_item","view":4,"ref":12}"#, "bad_value")] {
      XCTAssertThrowsError(try decode(json), json) { XCTAssertEqual(($0 as? LiveProposalError)?.code, code, json) }
    }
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
