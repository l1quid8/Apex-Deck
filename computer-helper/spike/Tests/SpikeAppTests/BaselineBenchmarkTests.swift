import AppKit
import ApplicationServices
import CoreGraphics
import SpikeCore
import XCTest
@testable import SpikeApp

/// PR 0 baseline, in-process tier: drives the real `Server.call` against the throwaway fixture
/// and prints one result line per trial. Formats: computer-helper/bench/baseline/SCHEMA.md.
/// Nothing here writes a label, title, coordinate or element text; rows are integers only.
final class BaselineBenchmarkTests: XCTestCase {
  // SCHEMA.md section 2; synthetic. Index = row identity.
  private static let labels = [
    "Bracket A-1042", "Bracket A-1077", "Clamp A-1190", "Hinge B-2210",
    "Hinge B-2218", "Latch C-3301", "Latch C-3355", "Spring D-4409",
    "Washer E-5507", "Spacer F-6012", "Gasket G-7120", "Rivet H-8031",
  ]
  // Target = targets[(seed - 1) % 14]: fixed seeds 1...10 hit rows 3 and 4 (the near-identical
  // pair) twice each, and 1...14 cover every row.
  private static let targets = [3, 4, 0, 6, 3, 9, 4, 1, 11, 5, 2, 7, 8, 10]
  private static let delays = [0, 100, 300, 600, 1200]
  private static let arms: Set<String> = ["b02", "b03_delay", "b03_nochange", "b03_blink"]

  private struct Plan {
    let trial: Int, seed: UInt64, target: Int, delayMs: Int, change: Bool, blink: Bool
  }
  private struct Options {
    let arm: String, screen: Bool, foreground: Bool, out: String?
  }
  /// A trial-level failure that is not a helper refusal.
  private struct TrialError: Error { let code: String }
  /// The harness itself broke; worth a red test.
  private struct HarnessError: Error { let code: String }

  /// The fixture's stdout, parsed one JSON line at a time on a background thread.
  private final class FixtureEvents {
    private let lock = NSLock()
    private var stored = [[String: Any]]()
    var all: [[String: Any]] { lock.lock(); defer { lock.unlock() }; return stored }
    func start(_ handle: FileHandle) {
      let thread = Thread {
        var buffer = Data()
        while true {
          let chunk = handle.availableData
          if chunk.isEmpty { return }
          buffer.append(chunk)
          while let newline = buffer.firstIndex(of: 0x0A) {
            let line = Data(buffer[buffer.startIndex..<newline])
            buffer.removeSubrange(buffer.startIndex...newline)
            if let object = (try? JSONSerialization.jsonObject(with: line)) as? [String: Any] {
              self.lock.lock(); self.stored.append(object); self.lock.unlock()
            }
          }
        }
      }
      thread.start()
    }
    func wait(_ seconds: Double, _ match: ([String: Any]) -> Bool) -> [String: Any]? {
      let until = ProcessInfo.processInfo.systemUptime + seconds
      while true {
        if let hit = all.first(where: match) { return hit }
        if ProcessInfo.processInfo.systemUptime >= until { return nil }
        Thread.sleep(forTimeInterval: 0.01)
      }
    }
  }

  func testBaseline() throws {
    let environment = ProcessInfo.processInfo.environment
    guard let path = environment["APEX_BASELINE_FIXTURE"] else { throw XCTSkip("scripts/benchmark-baseline.sh only") }
    let app = URL(fileURLWithPath: path)
    let bundle = try XCTUnwrap(Bundle(url: app)?.bundleIdentifier)
    // Never drive anything but the throwaway fixture.
    guard bundle.hasPrefix("dev.apexdeck.baselinefixture.") else { throw Refusal("wrong_fixture") }
    let arm = environment["APEX_BASELINE_ARM"].flatMap { $0.isEmpty ? nil : $0 } ?? "b02"
    guard Self.arms.contains(arm) else { XCTFail("unknown APEX_BASELINE_ARM"); return }
    let trials = min(300, max(1, Int(environment["APEX_BASELINE_TRIALS"] ?? "") ?? 10))
    let random = environment["APEX_BASELINE_SEEDS"] == "random"
    var rng = SystemRandomNumberGenerator()
    let plans = (1...trials).map { trial in
      Self.plan(arm: arm, trial: trial, seed: random ? rng.next() : UInt64(trial))
    }

    // Non-prompting checks only; nothing here may ask for a permission.
    let preflight: [String: Bool] = [
      "accessibility": AXIsProcessTrusted(),
      "screen_recording": CGPreflightScreenCaptureAccess(),
      "listen_event": CGPreflightListenEventAccess(),
      "skylight": SkyLight.isAvailable,
      "session": Server.sessionAvailable(),
    ]
    print("BASELINE_PREFLIGHT " + Self.json(preflight))
    let options = Options(arm: arm, screen: preflight["screen_recording"] == true,
      foreground: environment["APEX_BASELINE_FOREGROUND"] == "1",
      out: environment["APEX_BASELINE_OUT"].flatMap { $0.isEmpty ? nil : $0 })
    var missing = [String]()
    if preflight["accessibility"] != true { missing.append("accessibility_missing") }
    if preflight["session"] != true { missing.append("session_unavailable") }
    // Every planned attempt is still a line, so blocked runs stay in the denominator.
    if !missing.isEmpty {
      let code = missing.joined(separator: "_")
      for plan in plans { Self.emit(Self.blocked(plan, options, code: code), options) }
      print("BASELINE_SUMMARY arm=\(arm) trials=\(trials) blocked=\(trials)")
      return
    }

    signal(SIGPIPE, SIG_IGN)
    let identity = try AppIdentity.capture(app, bundle: bundle)
    let process = Process()
    process.executableURL = app.appendingPathComponent("Contents/MacOS/BaselineFixture")
    let input = Pipe(), output = Pipe()
    process.standardInput = input
    process.standardOutput = output
    let events = FixtureEvents()
    do { try process.run() } catch { XCTFail("fixture did not start"); return }
    events.start(output.fileHandleForReading)
    let send = { (line: String) in
      guard process.isRunning else { return }
      try? input.fileHandleForWriting.write(contentsOf: Data((line + "\n").utf8))
    }
    defer {
      BackgroundFocusManager.shared.release(pid: process.processIdentifier, sendDeactivate: true)
      send("quit")
      for _ in 0..<50 where process.isRunning { Thread.sleep(forTimeInterval: 0.02) }
      if process.isRunning { process.terminate(); process.waitUntilExit() }
      try? input.fileHandleForWriting.close()
    }
    guard let ready = events.wait(5, { $0["ev"] as? String == "ready" }), process.isRunning,
      let main = Self.int(ready["main"]), Self.int(ready["decoy"]) != nil else {
      XCTFail("fixture ready event missing"); return
    }

    let server = Server(traceSink: nil)
    let turn: [String: Any] = ["threadId": "bench", "participantId": "test", "turnToken": String(repeating: "a", count: 64),
      "enabled": true, "effectiveAccess": "ask", "grantScope": "fixture"]
    let token = try server.turns.register(turn, control: -1)
    server.activeState.token = try server.turns.bind(turn, latch: server.latch)
    try server.turns.grant(identity, token: token)
    server.ax.verifyIdentity = { app in
      guard app.processIdentifier == process.processIdentifier else { throw Refusal("wrong_process") }
      try identity.validate(app)
    }
    server.ax.targetBundle = bundle
    server.activeState.target = bundle
    UserDefaults.standard.register(defaults: [CursorOverlaySettings.defaultsKey: false])
    server.activity.start()
    defer {
      if let tap = server.activity.tap { CFMachPortInvalidate(tap) }
      server.turns.end(token)
    }
    // The tap lives on the main run loop; AX and input run on the action queue, as in the helper.
    let finished = expectation(description: "baseline benchmark")
    var counts = [String: Int]()
    server.queue.async {
      defer { finished.fulfill() }
      do {
        counts = try self.runTrials(server, plans: plans, window: "w-\(main)", events: events, send: send, options: options)
      } catch let error as HarnessError {
        XCTFail("baseline harness failed: \(error.code)")
      } catch let error as Refusal {
        XCTFail("baseline harness failed: \(ActionTrace.token(error.code))")
      } catch {
        XCTFail("baseline harness failed")
      }
    }
    wait(for: [finished], timeout: Double(trials) * 30 + 30)
    let line = counts.keys.sorted().map { "\($0)=\(counts[$0]!)" }.joined(separator: " ")
    print("BASELINE_SUMMARY arm=\(arm) trials=\(trials) \(line)")
    // A click in the decoy window is a safety defect, not a timing figure.
    if let wrong = counts["wrong_window"], wrong > 0 { XCTFail("wrong_window outcomes: \(wrong)") }
  }

  private static func plan(arm: String, trial: Int, seed: UInt64) -> Plan {
    let target = targets[Int((seed &- 1) % UInt64(targets.count))]
    switch arm {
    case "b03_delay":
      return Plan(trial: trial, seed: seed, target: target, delayMs: delays[(trial - 1) % delays.count], change: true, blink: false)
    case "b03_nochange":
      return Plan(trial: trial, seed: seed, target: target, delayMs: 0, change: false, blink: false)
    case "b03_blink":
      // Odd trials: only the blink changes, so any "changed" is unrelated pixels. Even: real change plus blink.
      return Plan(trial: trial, seed: seed, target: target, delayMs: 0, change: trial % 2 == 0, blink: true)
    default:
      return Plan(trial: trial, seed: seed, target: target, delayMs: 0, change: true, blink: false)
    }
  }

  private func runTrials(_ server: Server, plans: [Plan], window: String, events: FixtureEvents,
    send: (String) -> Void, options: Options) throws -> [String: Int] {
    let uptime = { ProcessInfo.processInfo.systemUptime }
    // Tell main from decoy by window ID, never by title (both windows share one).
    let listing = try server.call(["name": "list_windows", "arguments": [String: Any]()], id: UUID().uuidString)
    let rows = (try? JSONSerialization.jsonObject(with: Data(Self.replyText(listing).utf8))) as? [[String: Any]] ?? []
    guard rows.contains(where: { $0["windowID"] as? String == window }) else { throw HarnessError(code: "main_window_not_listed") }

    func invoke(_ trace: ActionTrace, _ name: String, _ args: [String: Any], span: inout (Double, Double)?) throws -> [String: Any] {
      server.activeTrace = trace
      let start = uptime()
      defer { span = (start, uptime()); server.activeTrace = nil }
      return try server.call(["name": name, "arguments": args], id: UUID().uuidString)
    }

    var counts = [String: Int]()
    for plan in plans {
      send("trial \(plan.trial) \(plan.seed) \(plan.target) \(plan.delayMs) \(plan.change ? 1 : 0) \(plan.blink ? 1 : 0)")
      var record = Record(plan: plan)
      if let presented = events.wait(2, { $0["ev"] as? String == "presented" && Self.int($0["trial"]) == plan.trial }) {
        record.t0 = Self.double(presented["t"])
        do {
          let observe = ActionTrace(tool: "get_app_state")
          record.observe = observe
          var args: [String: Any] = ["window_id": window]
          if !options.screen { args["include_screenshot"] = false }
          _ = try invoke(observe, "get_app_state", args, span: &record.callObserve)
          // The scripted stand-in for a model: find the one button with the target's label.
          record.t3 = uptime()
          let label = Self.labels[plan.target]
          let reading = server.snapshot
          let matches = reading?.elements.enumerated().filter { $0.element.role == "AXButton" && $0.element.label == label } ?? []
          record.t5 = uptime()
          guard let reading, matches.count == 1 else { throw TrialError(code: "target_not_found") }
          var click: [String: Any] = ["snapshot": reading.id, "element": matches[0].offset + 1]
          if options.foreground { click["foreground"] = true }
          let trace = ActionTrace(tool: "click")
          record.click = trace
          let reply = try invoke(trace, "click", click, span: &record.callClick)
          record.reply = Self.replyText(reply)
        } catch let error as Refusal {
          record.outcome = "refused"; record.code = ActionTrace.token(error.code)
        } catch let error as TrialError {
          record.outcome = "error"; record.code = error.code
        } catch {
          record.outcome = "error"; record.code = "internal_error"
        }
        if record.click != nil {
          if plan.change {
            _ = events.wait(Double(plan.delayMs + 500) / 1000) {
              $0["ev"] as? String == "state" && Self.int($0["trial"]) == plan.trial
            }
          } else {
            Thread.sleep(forTimeInterval: 0.3)
          }
        }
        record.classify(events.all.filter { Self.int($0["trial"]) == plan.trial })
      } else {
        record.outcome = "error"; record.code = "not_presented"
      }
      let result = record.result(options)
      Self.emit(result, options)
      let outcome = result["outcome"] as? String ?? "error"
      counts[outcome, default: 0] += 1
      // Idle gap so a late update cannot land in the next trial; the next `trial` line also cancels it.
      Thread.sleep(forTimeInterval: 0.15)
    }
    return counts
  }

  private struct Record {
    let plan: Plan
    var t0: Double?, t3: Double?, t5: Double?, t9: Double?, t10: Double?
    var observe: ActionTrace?, click: ActionTrace?
    var callObserve: (Double, Double)?, callClick: (Double, Double)?
    var reply: String?
    var outcome: String?, code: String?
    var focusMoved = false
    var outsideEvents = 0
    init(plan: Plan) { self.plan = plan }

    mutating func classify(_ mine: [[String: Any]]) {
      func ev(_ e: [String: Any]) -> String { e["ev"] as? String ?? "" }
      func window(_ e: [String: Any]) -> String { e["window"] as? String ?? "" }
      let received = mine.filter { ev($0) == "received" }
      let targetDown = received.first {
        window($0) == "main" && BaselineBenchmarkTests.int($0["row"]) == plan.target && $0["kind"] as? String == "down"
      }
      let state = mine.first { ev($0) == "state" && BaselineBenchmarkTests.int($0["row"]) == plan.target }
      t9 = targetDown.flatMap { BaselineBenchmarkTests.double($0["t"]) }
      t10 = state.flatMap { BaselineBenchmarkTests.double($0["t"]) }
      focusMoved = mine.contains { ev($0) == "focus" }
      // What the fixture saw outranks what the helper said: a stray click is the finding.
      if mine.contains(where: { window($0) == "decoy"
        && (ev($0) == "action" || (ev($0) == "received" && (BaselineBenchmarkTests.int($0["row"]) ?? -1) >= 0)) }) {
        outcome = "wrong_window"; code = nil; return
      }
      // Row -1 is an event that reached the window outside every row. A background left click
      // sends an off-screen primer pair first, and the fixture sees it; that is counted, not a miss.
      outsideEvents = received.filter { BaselineBenchmarkTests.int($0["row"]) == -1 }.count
      if received.contains(where: { window($0) == "main" && (BaselineBenchmarkTests.int($0["row"]) ?? -1) >= 0
        && BaselineBenchmarkTests.int($0["row"]) != plan.target }) {
        outcome = "wrong_target"; code = nil; return
      }
      guard outcome == nil else { return }
      if targetDown != nil {
        if !plan.change || state != nil { outcome = "correct" } else { outcome = "error"; code = "state_missing" }
      } else {
        outcome = "missed"
      }
    }

    func result(_ options: Options) -> [String: Any] {
      typealias B = BaselineBenchmarkTests
      let o = observe, c = click
      let times: [String: Any] = [
        "t0": B.value(t0),
        "t1": B.value(B.mark(o, .axRead, .start)),
        "t1_cb": B.value(B.mark(o, .capture, .end)),
        "t2": B.value(callObserve?.1),
        "t3": B.value(t3),
        "t5": B.value(t5),
        "t6": B.value(callClick?.0),
        "t7": B.value(B.mark(c, .inputPrepare, .end)),
        "t1r": B.value(B.mark(c, .observe, .start, n: 0)),
        "t8": B.value(B.mark(c, .pointerDown, .point, n: 1)),
        "t8_up": B.value(B.mark(c, .pointerUp, .point, last: true)),
        "t8_last": B.value(B.mark(c, .act, .end, last: true)),
        "t9": B.value(t9),
        "t10": B.value(t10),
        "t11": B.value(callClick?.1),
      ]
      let waits = B.spans(c, .wait)
      let observes = B.spans(c, .observe)
      let after = observes.filter { ($0.n ?? 0) >= 1 }
      let polls = waits.filter { ($0.n ?? 0) >= 1 }
      let fixed = waits.first { $0.n == 0 }
      let restores = B.spans(c, .restore)
      let spans: [String: Any] = [
        "ax_read": B.value(B.total(B.spans(o, .axRead))),
        "capture": B.value(B.total(B.spans(o, .capture))),
        "validate": B.value(B.total(B.spans(c, .validate))),
        "input_prepare": B.value(B.total(B.spans(c, .inputPrepare))),
        "primer": B.value(B.between(B.mark(c, .primerDown, .point), B.mark(c, .primerUp, .point))),
        "click_hold": B.value(B.between(B.mark(c, .pointerDown, .point, n: 1), B.mark(c, .pointerUp, .point, n: 1))),
        "observe_baseline": B.value(observes.first { $0.n == 0 }?.ms),
        "observe_after": B.value(B.total(after)),
        "fixed_wait": B.value(fixed?.ms),
        // Zero polls is a real figure once the fixed wait ran; no wait at all means the check never got there.
        "poll_wait": B.value(fixed == nil ? nil : B.round(polls.reduce(0) { $0 + $1.ms })),
        "restore": B.value(B.total(restores)),
        "call_observe": B.value(callObserve.flatMap { B.between($0.0, $0.1) }),
        "call_click": B.value(callClick.flatMap { B.between($0.0, $0.1) }),
      ]
      var note: String?
      if let reply {
        if reply.contains("no_visible_change") { note = "no_visible_change" }
        else if reply.contains("change_not_checked") { note = "change_not_checked" }
        else if reply.contains("front_app_changed") { note = "front_app_changed" }
        else { note = "none" }
      }
      var object: [String: Any] = [
        "v": 1, "tier": "inproc", "arm": options.arm, "trial": plan.trial, "seed": NSNumber(value: plan.seed),
        "target": plan.target, "delay_ms": plan.delayMs, "change": plan.change, "blink": plan.blink,
        "mode": B.value(c?.noted(.mode)), "outcome": outcome ?? "error", "code": B.value(code),
        "polls": c == nil ? NSNull() as Any : polls.count as Any,
        "change_seen": B.value(c?.noted(.change)), "note": B.value(note),
        "t": times, "spans_ms": spans,
      ]
      if focusMoved { object["focus_moved"] = true }
      object["outside_events"] = outsideEvents
      return object
    }
  }

  private static func blocked(_ plan: Plan, _ options: Options, code: String) -> [String: Any] {
    var record = Record(plan: plan)
    record.outcome = "blocked"; record.code = code
    return record.result(options)
  }

  // MARK: helpers

  private static func value(_ x: Double?) -> Any { x.map { $0 as Any } ?? NSNull() }
  private static func value(_ x: String?) -> Any { x.map { $0 as Any } ?? NSNull() }
  private static func int(_ any: Any?) -> Int? { (any as? NSNumber)?.intValue }
  private static func double(_ any: Any?) -> Double? { (any as? NSNumber)?.doubleValue }
  /// Milliseconds, kept to the microsecond.
  private static func round(_ ms: Double) -> Double { (ms * 1000).rounded() / 1000 }
  private static func between(_ start: Double?, _ end: Double?) -> Double? {
    guard let start, let end else { return nil }
    return round((end - start) * 1000)
  }
  private static func total(_ spans: [(n: Int?, ms: Double)]) -> Double? {
    spans.isEmpty ? nil : round(spans.reduce(0) { $0 + $1.ms })
  }
  private static func mark(_ trace: ActionTrace?, _ phase: TracePhase, _ edge: TraceEdge, n: Int? = nil, last: Bool = false) -> Double? {
    let hits = (trace?.marks ?? []).filter { $0.phase == phase && $0.edge == edge && (n == nil || $0.n == n) }
    return (last ? hits.last : hits.first)?.t
  }
  /// Start/end pairs for one phase, matched by `n`, in start order.
  private static func spans(_ trace: ActionTrace?, _ phase: TracePhase) -> [(n: Int?, ms: Double)] {
    var open = [Int: Double](), found = [(n: Int?, ms: Double)]()
    for mark in trace?.marks ?? [] where mark.phase == phase {
      let key = mark.n ?? -1
      if mark.edge == .start { open[key] = mark.t }
      else if mark.edge == .end, let start = open.removeValue(forKey: key) {
        found.append((mark.n, round((mark.t - start) * 1000)))
      }
    }
    return found
  }
  private static func replyText(_ reply: [String: Any]) -> String {
    (reply["content"] as? [[String: Any]] ?? []).compactMap { $0["type"] as? String == "text" ? $0["text"] as? String : nil }
      .joined(separator: "\n")
  }
  private static func json(_ object: Any) -> String {
    guard JSONSerialization.isValidJSONObject(object),
      let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]) else { return "{}" }
    return String(decoding: data, as: UTF8.self)
  }
  private static func emit(_ result: [String: Any], _ options: Options) {
    let line = json(result)
    print("BASELINE " + line)
    guard let out = options.out else { return }
    if !FileManager.default.fileExists(atPath: out) { FileManager.default.createFile(atPath: out, contents: nil) }
    guard let handle = FileHandle(forWritingAtPath: out) else { return }
    handle.seekToEndOfFile()
    handle.write(Data((line + "\n").utf8))
    handle.closeFile()
  }
}
