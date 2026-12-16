import AppKit
import ApplicationServices
import CryptoKit
import SpikeCore
import XCTest
@testable import SpikeApp

final class TypingBenchmarkTests: XCTestCase {
  func testReplaceAndSubmit() throws {
    let environment = ProcessInfo.processInfo.environment
    guard let path = environment["APEX_TYPING_FIXTURE"] else { throw XCTSkip("scripts/benchmark-typing.sh only") }
    guard Server.sessionAvailable() else { throw Refusal("session_locked_or_unavailable") }
    let app = URL(fileURLWithPath: path)
    let bundle = try XCTUnwrap(Bundle(url: app)?.bundleIdentifier)
    guard bundle.hasPrefix("dev.apexdeck.typingfixture.") else { throw Refusal("wrong_fixture") }
    let identity = try AppIdentity.capture(app, bundle: bundle)
    let ready = app.deletingLastPathComponent().appendingPathComponent("ready")
    let log = app.deletingLastPathComponent().appendingPathComponent("submits")
    try Data().write(to: log)
    let process = Process()
    process.executableURL = app.appendingPathComponent("Contents/MacOS/TypingFixture")
    process.arguments = [ready.path]
    process.standardOutput = try FileHandle(forWritingTo: log)
    try process.run()
    defer {
      BackgroundFocusManager.shared.release(pid: process.processIdentifier, sendDeactivate: true)
      if process.isRunning { process.terminate(); process.waitUntilExit() }
    }
    for _ in 0..<100 where !FileManager.default.fileExists(atPath: ready.path) { pause(0.05) }
    guard process.isRunning, FileManager.default.fileExists(atPath: ready.path) else { throw Refusal("fixture_start_failed") }
    let server = Server()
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
    let trials = min(50, max(1, Int(environment["APEX_TYPING_TRIALS"] ?? "") ?? 10))
    // The tap lives on the main run loop. Just like the real helper, run
    // synchronous AX calls on the action queue and leave the main loop free.
    let finished = expectation(description: "typing benchmark")
    server.queue.async {
      defer { finished.fulfill() }
      do { try self.runTrials(server, log: log, trials: trials) }
      catch { XCTFail("benchmark failed: \(error)") }
    }
    wait(for: [finished], timeout: Double(trials) * 90 + 30)
  }

  private func runTrials(_ server: Server, log: URL, trials: Int) throws {
    func median(_ times: [Int]) -> String {
      guard !times.isEmpty else { return "n/a" }
      let sorted = times.sorted()
      return String((sorted[(sorted.count - 1) / 2] + sorted[sorted.count / 2]) / 2)
    }
    func call(_ name: String, _ args: [String: Any]) throws {
      _ = try server.call(["name": name, "arguments": args], id: UUID().uuidString)
    }
    func field(_ index: Int, startingFocus: Int, canClick: Bool = true) throws -> [String: Any] {
      try call("read_screen", [:])
      let reading = try XCTUnwrap(server.snapshot)
      let fields = reading.elements.enumerated().filter { $0.element.role == "AXTextField" }
        .sorted { $0.element.frame.minY < $1.element.frame.minY }
      guard fields.count == 2 else { throw Refusal("fixture_fields_missing") }
      let ref = fields[startingFocus].element
      let root = AXUIElementCreateApplication(reading.target.app.processIdentifier)
      let control = try XCTUnwrap(ref.element)
      if !same(element(root, kAXFocusedUIElementAttribute), control) {
        guard canClick else { throw Refusal("fixture_focus_failed") }
        try call("click", ["snapshot": reading.id, "element": fields[startingFocus].offset + 1])
        return try field(index, startingFocus: startingFocus, canClick: false)
      }
      return ["snapshot": reading.id, "element": fields[index].offset + 1]
    }
    var cases: [(method: String, atLimit: Bool)] = [("set_value", false), ("type_text", false), ("enter_text", false),
      ("enter_text", true)]
    if ProcessInfo.processInfo.environment["APEX_TYPING_LIMIT_ONLY"] == "1" { cases.removeAll { !$0.atLimit } }
    func reports() throws -> [String] { try String(contentsOf: log, encoding: .utf8).components(separatedBy: "\n").filter { !$0.isEmpty } }
    for (index, label) in ["AppKit", "SwiftUI"].enumerated() {
      for (methodIndex, scenario) in cases.enumerated() {
        let method = scenario.method
        let name = scenario.atLimit ? "enter_text_unfocused_\(ApexDriver.maxUTF16Units)" : method
        var successes = 0, duplicates = 0, missed = 0, submitTimes = [Int](), toolTimes = [Int]()
        for trial in 1...trials {
          var expected = "Deck-\(methodIndex)-\(trial)-sample-🌍é"
          if scenario.atLimit {
            expected += String(repeating: "x", count: ApexDriver.maxUTF16Units - expected.utf16.count)
          }
          let digest = Data(SHA256.hash(data: Data(expected.utf8))).base64EncodedString()
          // Only the limit case requires the action itself to move focus.
          let args = try field(index, startingFocus: scenario.atLimit ? 1 - index : index)
          let before = try reports().count
          let start = ProcessInfo.processInfo.systemUptime
          do {
            switch method {
            case "set_value":
              try call(method, args.merging(["value": expected]) { $1 })
              try call("press_key", ["snapshot": args["snapshot"]!, "key": "Return"])
            case "type_text":
              try call("press_key", ["snapshot": args["snapshot"]!, "key": "Cmd-A"])
              try call(method, ["snapshot": args["snapshot"]!, "text": expected + "\n"])
            default:
              try call(method, args.merging(["text": expected, "submit": true]) { $1 })
            }
          } catch let error as Refusal {
            print("BENCH refused", label, name, error.code.components(separatedBy: ";")[0])
            if scenario.atLimit { throw error }
          }
          let completed = ProcessInfo.processInfo.systemUptime
          for _ in 0..<25 { if try reports().count > before { break }; pause(0.02) }
          pause(0.1)
          let new = try reports().dropFirst(before)
          if new.isEmpty { missed += 1 }
          if new.count > 1 { duplicates += 1 }
          guard new.count == 1, let report = new.first else { continue }
          let parts = report.split(separator: " ")
          if parts.count == 3, parts[0] == label, parts[1] == digest,
            let accepted = Double(parts[2]), accepted >= start {
            successes += 1
            submitTimes.append(Int((accepted - start) * 1000))
            toolTimes.append(Int((completed - start) * 1000))
          }
        }
        print("BENCH \(label) \(name) correct=\(successes)/\(trials) missed=\(missed) duplicates=\(duplicates)"
          + " submit_p50_ms=\(median(submitTimes)) tool_p50_ms=\(median(toolTimes))"
          + " tool_max_ms=\(toolTimes.max().map(String.init) ?? "n/a")")
        if scenario.atLimit { XCTAssertEqual(successes, trials, "\(label) \(name)") }
      }
    }
  }

  private func pause(_ seconds: Double) { Thread.sleep(forTimeInterval: seconds) }
}
