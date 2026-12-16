import XCTest
@testable import SpikeCore

final class ActionTraceTests: XCTestCase {
  struct Boom: Error, Equatable {}

  /// A clock that hands out 10, 11, 12… so every mark's time is predictable.
  final class Ticks {
    private(set) var value = 9.0
    func next() -> Double { value += 1; return value }
  }
  func trace(_ tool: String = "click") -> (ActionTrace, Ticks) {
    let ticks = Ticks()
    return (ActionTrace(tool: tool, now: { ticks.next() }), ticks)
  }
  func object(_ trace: ActionTrace) throws -> [String: Any] {
    try XCTUnwrap(try JSONSerialization.jsonObject(with: trace.jsonLine()) as? [String: Any])
  }

  // MARK: token

  func testTokenKeepsRefusalCodes() {
    XCTAssertEqual(ActionTrace.token("point_outside_window"), "point_outside_window")
    XCTAssertEqual(ActionTrace.token("point_outside_window; the point 10,20 is outside Doc"), "point_outside_window")
    XCTAssertEqual(ActionTrace.token("abc123_x"), "abc123_x")
    XCTAssertEqual(ActionTrace.token(String(repeating: "a", count: 48)), String(repeating: "a", count: 48))
  }
  func testTokenRejectsEverythingElse() {
    for raw in ["", ";", ";point_outside_window", "Point", "POINT_OUTSIDE", "two words", "café", "🙂", "a-b", "a.b",
      "/Users/someone/file.txt", "line\nbreak", " leading", "trailing ", String(repeating: "a", count: 49)] {
      XCTAssertEqual(ActionTrace.token(raw), "other", raw)
    }
  }
  func testUnknownToolBecomesOther() {
    XCTAssertEqual(ActionTrace(tool: "click").tool, "click")
    XCTAssertEqual(ActionTrace(tool: "type_text").tool, "type_text")
    XCTAssertEqual(ActionTrace(tool: "Click").tool, "other")
    XCTAssertEqual(ActionTrace(tool: "delete_everything").tool, "other")
    XCTAssertEqual(ActionTrace(tool: "").tool, "other")
  }

  // MARK: span

  func testSpanWithoutTraceRunsBodyOnce() throws {
    var runs = 0
    let value = ActionTrace.span(nil, .act) { () -> Int in runs += 1; return 42 }
    XCTAssertEqual(value, 42)
    XCTAssertEqual(runs, 1)
    XCTAssertThrowsError(try ActionTrace.span(nil, .act) { () -> Int in runs += 1; throw Boom() }) {
      XCTAssertEqual($0 as? Boom, Boom())
    }
    XCTAssertEqual(runs, 2)
  }
  func testSpanWritesStartThenEndWithSameN() {
    let (t, _) = trace()
    var runs = 0
    let value = ActionTrace.span(t, .wait, n: 3, ms: 200) { () -> String in
      runs += 1
      XCTAssertEqual(t.marks.count, 1, "start is written before the body")
      return "done"
    }
    XCTAssertEqual(value, "done")
    XCTAssertEqual(runs, 1)
    XCTAssertEqual(t.marks, [TraceMark(phase: .wait, edge: .start, t: 10, n: 3, ms: 200),
      TraceMark(phase: .wait, edge: .end, t: 11, n: 3, ms: nil)])
  }
  func testSpanWritesEndWhenBodyThrows() {
    let (t, _) = trace()
    var runs = 0
    XCTAssertThrowsError(try ActionTrace.span(t, .observe, n: 0) { () -> Int in runs += 1; throw Boom() }) {
      XCTAssertEqual($0 as? Boom, Boom())
    }
    XCTAssertEqual(runs, 1)
    XCTAssertEqual(t.marks.map(\.edge), [.start, .end])
    XCTAssertEqual(t.marks.map(\.phase), [.observe, .observe])
    XCTAssertEqual(t.marks.map(\.n), [0, 0])
  }

  // MARK: marks, notes, outcome

  func testMarksUseInjectedClockInCallOrder() {
    let (t, _) = trace()
    t.mark(.request)
    t.mark(.admitted)
    t.mark(.call, .start)
    t.mark(.pointerDown, n: 1)
    t.mark(.call, .end)
    XCTAssertEqual(t.marks.map(\.t), [10, 11, 12, 13, 14])
    XCTAssertEqual(t.marks.map(\.phase), [.request, .admitted, .call, .pointerDown, .call])
    XCTAssertEqual(t.marks.map(\.edge), [.point, .point, .start, .point, .end])
    XCTAssertEqual(t.marks[3].n, 1)
  }
  func testFirstOutcomeWins() {
    let (t, _) = trace()
    XCTAssertNil(t.outcome)
    XCTAssertNil(t.code)
    t.finish(.refused, code: "point_outside_window; prose")
    t.finish(.error, code: "late_catch")
    t.finish(.ok)
    XCTAssertEqual(t.outcome, .refused)
    XCTAssertEqual(t.code, "point_outside_window")
  }
  func testOkCarriesNoCode() throws {
    let (t, _) = trace()
    t.finish(.ok, code: "stray_code")
    XCTAssertEqual(t.outcome, .ok)
    XCTAssertNil(t.code)
    XCTAssertNil(try object(t)["code"])
  }
  func testNotesAreTokenized() {
    let (t, _) = trace()
    t.note(.mode, "background")
    t.note(.stray, "Yes")
    XCTAssertEqual(t.noted(.mode), "background")
    XCTAssertEqual(t.noted(.stray), "other")
    XCTAssertNil(t.noted(.change))
    t.note(.mode, "foreground")
    XCTAssertEqual(t.noted(.mode), "foreground")
  }
  func testCounter() {
    var counter = ActionTrace.Counter()
    XCTAssertEqual(counter.value, 0)
    XCTAssertEqual(counter.next(), 0)
    XCTAssertEqual(counter.next(), 1)
    XCTAssertEqual(counter.next(), 2)
    XCTAssertEqual(counter.value, 3)
  }
  func testSeqStrictlyIncreases() {
    let seqs = (0..<20).map { _ in ActionTrace(tool: "click").seq }
    for (a, b) in zip(seqs, seqs.dropFirst()) { XCTAssertLessThan(a, b) }
  }

  // MARK: jsonLine

  func testJSONLineMinimalKeys() throws {
    let (t, _) = trace("read_screen")
    t.mark(.request)
    t.finish(.ok)
    let line = t.jsonLine()
    XCTAssertFalse(line.contains(UInt8(ascii: "\n")))
    XCTAssertFalse(line.contains(UInt8(ascii: "\r")))
    let json = try object(t)
    XCTAssertEqual(Set(json.keys), ["v", "seq", "tool", "outcome", "marks"])
    XCTAssertEqual(json["v"] as? Int, 1)
    XCTAssertEqual((json["seq"] as? NSNumber)?.uint64Value, t.seq)
    XCTAssertEqual(json["tool"] as? String, "read_screen")
    XCTAssertEqual(json["outcome"] as? String, "ok")
    let marks = try XCTUnwrap(json["marks"] as? [[String: Any]])
    XCTAssertEqual(marks.count, 1)
    XCTAssertEqual(Set(marks[0].keys), ["p", "e", "t"])
    XCTAssertEqual(marks[0]["p"] as? String, "request")
    XCTAssertEqual(marks[0]["e"] as? String, "p")
    XCTAssertEqual(marks[0]["t"] as? Double, 10)
  }
  func testJSONLineFullKeys() throws {
    let (t, _) = trace()
    t.mark(.axRead, .start)
    ActionTrace.span(t, .wait, n: 1, ms: 200) {}
    t.note(.mode, "background")
    t.note(.change, "changed")
    t.note(.stray, "no")
    t.finish(.refused, code: "point_outside_window; the point is outside")
    let line = t.jsonLine()
    XCTAssertFalse(line.contains(UInt8(ascii: "\n")))
    let json = try object(t)
    XCTAssertEqual(Set(json.keys), ["v", "seq", "tool", "outcome", "code", "notes", "marks"])
    XCTAssertEqual(json["outcome"] as? String, "refused")
    XCTAssertEqual(json["code"] as? String, "point_outside_window")
    XCTAssertEqual(json["notes"] as? [String: String], ["mode": "background", "change": "changed", "stray": "no"])
    let marks = try XCTUnwrap(json["marks"] as? [[String: Any]])
    XCTAssertEqual(marks.map { $0["p"] as? String }, ["ax_read", "wait", "wait"])
    XCTAssertEqual(marks.map { $0["e"] as? String }, ["s", "s", "e"])
    XCTAssertEqual(marks.map { $0["t"] as? Double }, [10, 11, 12])
    XCTAssertEqual(Set(marks[0].keys), ["p", "e", "t"])
    XCTAssertEqual(Set(marks[1].keys), ["p", "e", "t", "n", "ms"])
    XCTAssertEqual(marks[1]["n"] as? Int, 1)
    XCTAssertEqual(marks[1]["ms"] as? Int, 200)
    XCTAssertEqual(Set(marks[2].keys), ["p", "e", "t", "n"])
  }
  func testJSONLineWithoutFinishSaysError() throws {
    let (t, _) = trace()
    XCTAssertEqual(try object(t)["outcome"] as? String, "error")
    XCTAssertEqual((try object(t)["marks"] as? [Any])?.count, 0)
  }
  func testNonFiniteClockDoesNotCrash() {
    let t = ActionTrace(tool: "click", now: { .nan })
    t.mark(.request)
    XCTAssertEqual(t.jsonLine(), Data("{}".utf8))
  }
  func testEveryPhaseRoundTrips() throws {
    let t = ActionTrace(tool: "click", now: { 1 })
    for phase in TracePhase.allCases { t.mark(phase) }
    let marks = try XCTUnwrap(try object(t)["marks"] as? [[String: Any]])
    XCTAssertEqual(marks.compactMap { $0["p"] as? String }.compactMap(TracePhase.init(rawValue:)), TracePhase.allCases)
  }

  // MARK: sink and threads

  func testMemorySinkKeepsOrder() {
    let sink = MemoryTraceSink()
    let traces = (0..<5).map { _ in ActionTrace(tool: "click") }
    for t in traces { sink.write(t) }
    XCTAssertEqual(sink.traces.map(\.seq), traces.map(\.seq))
    XCTAssertTrue(zip(sink.traces, traces).allSatisfy { $0 === $1 })
  }
  func testConcurrentMarksAreNotLost() {
    let t = ActionTrace(tool: "click", now: { 1 })
    let sink = MemoryTraceSink()
    let count = 2_000
    DispatchQueue.concurrentPerform(iterations: count) { i in
      t.mark(.observe, .start, n: i)
      t.note(.mode, i % 2 == 0 ? "background" : "foreground")
      if i % 100 == 0 { _ = t.jsonLine() }
      t.finish(i % 2 == 0 ? .ok : .refused, code: "busy_code")
      sink.write(ActionTrace(tool: "scroll"))
    }
    XCTAssertEqual(t.marks.count, count)
    XCTAssertEqual(Set(t.marks.compactMap(\.n)), Set(0..<count))
    XCTAssertNotNil(t.outcome)
    XCTAssertEqual(sink.traces.count, count)
    XCTAssertEqual(Set(sink.traces.map(\.seq)).count, count, "seq is unique across threads")
  }

  // MARK: content safety

  func testHostileStringsNeverReachTheTrace() throws {
    let long = String(repeating: "k", count: 5_000)
    let hostile = ["/Users/zqxjowner/Documents/zqxjsecret.txt", "Bracket A-1042", "zqxj hello world", "zqxj🙂emoji",
      "🔑", long, "zqxjtitle; zqxjprose", "ZQXJUPPER", "dev.apexdeck.zqxjbundle"]
    var lines = [String]()
    for raw in hostile {
      let t = ActionTrace(tool: raw, now: { 1 })
      t.mark(.request)
      t.note(.mode, raw)
      t.note(.change, raw)
      t.note(.stray, raw)
      t.finish(.refused, code: raw)
      lines.append(try XCTUnwrap(String(data: t.jsonLine(), encoding: .utf8)))
    }
    let all = lines.joined(separator: "\n")
    for raw in hostile where raw != "zqxjtitle; zqxjprose" {
      XCTAssertFalse(all.contains(raw), raw.prefix(40).description)
    }
    // The code's head "zqxjtitle" is a valid token by design; its prose must still be gone.
    XCTAssertFalse(all.contains("zqxjprose"))
    for fragment in ["Users", "Documents", "secret", "Bracket", "1042", "hello", "emoji", "🙂", "🔑", "kkkk", "ZQXJ",
      "apexdeck", "bundle", "zqxjowner"] {
      XCTAssertFalse(all.contains(fragment), fragment)
    }
    for line in lines {
      let json = try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any])
      XCTAssertEqual(json["tool"] as? String, "other")
      XCTAssertLessThan(line.utf8.count, 400)
    }
  }
}
