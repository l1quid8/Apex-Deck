import AppKit
import ApplicationServices
import CryptoKit
import SpikeCore
import XCTest
@testable import SpikeApp

/// Types into the web typing fixture (computer-helper/bench/typing) with the helper's own tools,
/// in the background, the way an agent would. That folder's run.mjs starts it and owns the
/// window; this test only ever reads or types into the one process it is handed, and tells the
/// fixture nothing about the text but its length and hash.
final class WebTypingBenchmarkTests: XCTestCase {
  private struct Plan: Decodable {
    let url: URL
    let app: String
    let pid: Int32
    let trials: Int
    let fields: [String]
    let methods: [String]
    /// "mixed" adds an emoji and an accented letter; "ascii" does not.
    let text: String
    /// A file run.mjs made for the results, one line per cell, so they never have to be
    /// picked out of this process's other output.
    let rows: String
  }
  private static let labels = ["native": "Native field", "react": "React controlled field", "search": "Search field"]
  private static let methods = ["set_value", "type_text", "enter_text"]
  /// The notes the helper adds to a reply. Only these names are ever kept, never a reply's text.
  /// The first set says the action may not have worked. The second is about the app in front:
  /// `front_app_changed` is split by whether it names the bench window or some other app, since
  /// only the first is this bench getting in the person's way.
  private static let cautions: Set<String> = ["no_visible_change", "change_not_checked"]
  private static let fronts: Set<String> = ["bench_window_came_forward", "another_app_came_forward",
    "front_app_restored", "front_app_not_restored", "front_app_kept"]

  /// What one cell's trials added up to: counts and times, nothing typed.
  private struct Tally {
    var passed = 0, failedSilently = 0, refusedLanded = 0
    var reasons = [String: Int](), refused = [String: Int](), readRetries = [String: Int]()
    var flaggedPassed = [String: Int](), flaggedFailed = [String: Int](), front = [String: Int]()
    var times = [Int](), readTimes = [Int]()

    /// Every trial ends exactly one way: refused, passed or failed.
    mutating func record(declined: String?, grade: (pass: Bool, reasons: [String]), said: Set<String>) {
      for note in said.intersection(WebTypingBenchmarkTests.fronts) { front[note, default: 0] += 1 }
      let flagged = said.intersection(WebTypingBenchmarkTests.cautions)
      if let declined = declined {
        // The helper said no. That is a result of its own, kept apart from typing that went
        // wrong, and it is never a pass: an agent told no tries again. Whether the text went
        // in anyway is counted, because then trying again types it twice.
        refused[declined, default: 0] += 1
        if grade.pass { refusedLanded += 1 }
      } else if grade.pass {
        passed += 1
        // A caution on a call that worked is a false alarm.
        for note in flagged { flaggedPassed[note, default: 0] += 1 }
      } else {
        for reason in grade.reasons { reasons[reason, default: 0] += 1 }
        // The worst kind: the helper gave no sign that anything was wrong.
        if flagged.isEmpty { failedSilently += 1 }
        for note in flagged { flaggedFailed[note, default: 0] += 1 }
      }
    }

    func cell(field: String, method: String, trials: Int) -> [String: Any] {
      let times = self.times.sorted(), readTimes = self.readTimes.sorted()
      var cell: [String: Any] = ["field": field, "method": method, "trials": trials, "passed": passed,
        "reasons": reasons, "failedSilently": failedSilently, "flagged": ["passed": flaggedPassed, "failed": flaggedFailed],
        "refused": refused, "refusedLanded": refusedLanded, "front": front, "readRetries": readRetries,
        "readP50Ms": readTimes[readTimes.count / 2]]
      if !times.isEmpty { cell["toolP50Ms"] = times[times.count / 2]; cell["toolMaxMs"] = times[times.count - 1] }
      return cell
    }
  }

  func testTypeIntoWebFields() throws {
    guard let raw = ProcessInfo.processInfo.environment["APEX_WEB_TYPING_BENCH"] else {
      throw XCTSkip("computer-helper/bench/typing/run.mjs only")
    }
    // run.mjs reads "benchmark stopped: <code>" to say why a run ended early.
    do { try drive(raw) }
    catch let refusal as Refusal { XCTFail("benchmark stopped: \(refusal.code)") }
    catch { XCTFail("benchmark stopped: \(error)") }
  }

  private func drive(_ raw: String) throws {
    let plan = try JSONDecoder().decode(Plan.self, from: Data(raw.utf8))
    guard plan.trials >= 1, plan.trials <= 50, !plan.fields.isEmpty, !plan.methods.isEmpty,
      plan.fields.allSatisfy({ Self.labels[$0] != nil }), plan.methods.allSatisfy(Self.methods.contains),
      ["mixed", "ascii"].contains(plan.text), plan.url.host == "127.0.0.1"
    else { throw Refusal("invalid_plan") }
    guard Server.sessionAvailable() else { throw Refusal("session_locked_or_unavailable") }
    let path = URL(fileURLWithPath: plan.app)
    let bundle = try XCTUnwrap(Bundle(url: path)?.bundleIdentifier)
    guard bundle.hasPrefix("dev.apexdeck.typingbench.") else { throw Refusal("wrong_fixture") }
    let identity = try AppIdentity.capture(path, bundle: bundle)
    guard let app = NSRunningApplication(processIdentifier: plan.pid), app.bundleIdentifier == bundle else {
      throw Refusal("fixture_not_running")
    }
    let server = Server()
    let turn: [String: Any] = ["threadId": "bench", "participantId": "test", "turnToken": String(repeating: "c", count: 64),
      "enabled": true, "effectiveAccess": "ask", "grantScope": "fixture"]
    let token = try server.turns.register(turn, control: -1)
    server.activeState.token = try server.turns.bind(turn, latch: server.latch)
    try server.turns.grant(identity, token: token)
    // Whatever else is open, only the process run.mjs started is ever read or typed into.
    server.ax.verifyIdentity = { candidate in
      guard candidate.processIdentifier == plan.pid else { throw Refusal("wrong_process") }
      try identity.validate(candidate)
    }
    server.ax.targetBundle = bundle
    server.activeState.target = bundle
    // The person's typing in their own apps is theirs. Only input that reaches this window stops a trial.
    server.latch.setTarget(plan.pid)
    UserDefaults.standard.register(defaults: [CursorOverlaySettings.defaultsKey: false])
    server.activity.start()
    defer {
      if let tap = server.activity.tap { CFMachPortInvalidate(tap) }
      BackgroundFocusManager.shared.release(pid: plan.pid, sendDeactivate: true)
      server.electron.release(token)
      server.turns.end(token)
    }
    // Without the tap the helper cannot see the person take over, and refuses every action.
    guard server.latch.state().2 else { throw Refusal("human_event_tap_unavailable") }
    // The tap lives on the main run loop. Like the real helper, run the synchronous
    // accessibility calls on the action queue and leave the main loop free.
    let finished = expectation(description: "web typing benchmark")
    server.queue.async {
      defer { finished.fulfill() }
      do { try self.run(plan, server: server, app: app, token: token) }
      catch let refusal as Refusal { XCTFail("benchmark stopped: \(refusal.code)") }
      catch { XCTFail("benchmark stopped: \(error)") }
    }
    wait(for: [finished], timeout: Double(plan.trials * plan.fields.count * plan.methods.count) * 30 + 60)
  }

  private func run(_ plan: Plan, server: Server, app: NSRunningApplication, token: String) throws {
    // The name the helper's notes use for the bench window's app.
    let benchName = app.localizedName ?? app.bundleIdentifier ?? "the app"
    /// Runs one tool and returns the names of the notes its reply carried.
    @discardableResult
    func call(_ name: String, _ args: [String: Any]) throws -> Set<String> {
      let result = try server.call(["name": name, "arguments": args], id: UUID().uuidString)
      let text = ((result["content"] as? [[String: Any]]) ?? []).compactMap { $0["text"] as? String }.joined(separator: "\n")
      let known = Self.cautions.union(Self.fronts)
      return Set(text.split(separator: "\n").compactMap { line -> String? in
        if line.hasPrefix("front_app_changed: ") {
          return line.hasPrefix("front_app_changed: \(benchName) ") ? "bench_window_came_forward" : "another_app_came_forward"
        }
        return known.first { line.hasPrefix($0 + ": ") }
      })
    }
    /// A fresh reading, the number it gives the field with this label, and how long the read took.
    /// A read that is refused or comes back without the field is tried again for a few seconds
    /// and counted in `retried`: the window is there, so that is the helper's reading going wrong.
    func locate(_ label: String, retried: inout [String: Int]) throws -> (target: [String: Any], ms: Int) {
      var last = ""
      let deadline = ProcessInfo.processInfo.systemUptime + 5
      repeat {
        let started = ProcessInfo.processInfo.systemUptime
        do {
          try call("read_screen", [:])
          let reading = server.snapshot
          let fields = (reading?.elements ?? []).enumerated().filter { $0.element.role == "AXTextField" && $0.element.label.hasPrefix(label) }
          if let reading = reading, fields.count == 1 {
            let frame = fields[0].element.frame
            if frame.width > 0, frame.height > 0 {
              return (["snapshot": reading.id, "element": fields[0].offset + 1],
                Int((ProcessInfo.processInfo.systemUptime - started) * 1000))
            }
            // The helper will not click what it cannot see. That is the window being too
            // small for the page, not a typing result, so it stops the run.
            last = "field_off_screen"
          } else {
            last = "field_not_in_reading"
          }
        } catch let refusal as Refusal {
          last = refusal.code.components(separatedBy: ";")[0]
        }
        retried[last, default: 0] += 1
        pause(0.25)
      } while ProcessInfo.processInfo.systemUptime < deadline
      throw Refusal("fixture_not_readable; \(last)")
    }
    let tools = Set(Server.tools.compactMap { $0["name"] as? String })
    // The same switch request_app throws for an Electron app; without it the page reads as empty.
    server.electron.ensure(app, token: token)
    // Chromium builds the page's tree a moment after that. Wait for it here, so a retry
    // counted in a cell is never just the page arriving.
    var arriving = [String: Int]()
    _ = try locate(Self.labels[plan.fields[0]] ?? "", retried: &arriving)
    for field in plan.fields {
      let label = Self.labels[field] ?? ""
      let submit = field == "search"
      for method in plan.methods {
        guard tools.contains(method) else {
          try emit(["field": field, "method": method, "skipped": "tool_not_in_this_helper"], to: plan.rows)
          continue
        }
        var tally = Tally()
        for trial in 1...plan.trials {
          let text = Self.sample(plan.text, trial)
          let armed = try arm(plan.url, field: field, text: text)
          let (target, readMs) = try locate(label, retried: &tally.readRetries)
          tally.readTimes.append(readMs)
          let started = ProcessInfo.processInfo.systemUptime
          var declined: String?
          var said = Set<String>()
          do {
            switch method {
            case "set_value":
              said.formUnion(try call(method, target.merging(["value": text]) { $1 }))
              if submit { said.formUnion(try call("press_key", ["snapshot": target["snapshot"]!, "key": "Return"])) }
            case "type_text":
              said.formUnion(try call(method, target.merging(["text": submit ? text + "\n" : text]) { $1 }))
            default:
              said.formUnion(try call(method, target.merging(["text": text, "submit": submit]) { $1 }))
            }
            tally.times.append(Int((ProcessInfo.processInfo.systemUptime - started) * 1000))
          } catch let refusal as Refusal {
            declined = refusal.code.components(separatedBy: ";")[0]
          }
          tally.record(declined: declined, grade: try score(plan.url, trial: armed), said: said)
        }
        try emit(tally.cell(field: field, method: method, trials: plan.trials), to: plan.rows)
      }
    }
  }

  /// The word in the middle is fresh each time, so no trial can be passed by an older one's text.
  private static func sample(_ kind: String, _ trial: Int) -> String {
    let tag = String(format: "%04x", UInt16.random(in: 0...UInt16.max))
    return "Deck-\(tag)-\(trial)-sample-" + (kind == "ascii" ? "text" : "🌍é")
  }

  private func arm(_ base: URL, field: String, text: String) throws -> String {
    let hash = SHA256.hash(data: Data(text.utf8)).map { String(format: "%02x", $0) }.joined()
    let (status, reply) = try http("POST", base.appendingPathComponent("arm"),
      body: ["field": field, "expected": ["len": text.utf16.count, "hash": hash]])
    guard status == 200, let trial = reply["trial"] as? String else {
      throw Refusal("fixture_arm_failed; \(reply["error"] as? String ?? String(status))")
    }
    return trial
  }

  private func score(_ base: URL, trial: String) throws -> (pass: Bool, reasons: [String]) {
    var url = URLComponents(url: base.appendingPathComponent("score"), resolvingAgainstBaseURL: false)!
    url.queryItems = [URLQueryItem(name: "trial", value: trial)]
    let (status, reply) = try http("GET", url.url!)
    guard status == 200, let pass = reply["pass"] as? Bool, let reasons = reply["reasons"] as? [String] else {
      throw Refusal("fixture_score_failed; \(reply["error"] as? String ?? String(status))")
    }
    return (pass, reasons)
  }

  private final class Reply { var value: (Int, [String: Any])? }
  private func http(_ method: String, _ url: URL, body: [String: Any]? = nil) throws -> (Int, [String: Any]) {
    var request = URLRequest(url: url, timeoutInterval: 20)
    request.httpMethod = method
    if let body = body {
      request.httpBody = try JSONSerialization.data(withJSONObject: body)
      request.setValue("application/json", forHTTPHeaderField: "content-type")
    }
    let reply = Reply(), done = DispatchSemaphore(value: 0)
    URLSession.shared.dataTask(with: request) { data, response, _ in
      if let status = (response as? HTTPURLResponse)?.statusCode,
        let object = data.flatMap({ try? JSONSerialization.jsonObject(with: $0) }) as? [String: Any] {
        reply.value = (status, object)
      }
      done.signal()
    }.resume()
    done.wait()
    guard let value = reply.value else { throw Refusal("fixture_unreachable") }
    return value
  }

  /// One line per cell for run.mjs. Counts and times only.
  private func emit(_ cell: [String: Any], to rows: String) throws {
    var line = try JSONSerialization.data(withJSONObject: cell, options: [.sortedKeys])
    line.append(10)
    guard let file = FileHandle(forWritingAtPath: rows) else { throw Refusal("rows_file_missing") }
    defer { try? file.close() }
    try file.seekToEnd()
    try file.write(contentsOf: line)
  }

  private func pause(_ seconds: Double) { Thread.sleep(forTimeInterval: seconds) }
}
