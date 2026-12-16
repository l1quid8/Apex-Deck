import Foundation

/// Timing marks for one tool call, for the PR 0 baseline (docs/apexdriver/pr0-baseline.md).
///
/// Content-free by construction: a mark holds a phase from a fixed list, an edge, a monotonic
/// time, and two small numbers. Nothing here can carry text, a title, a coordinate or a path.
/// The only free-form inputs (`tool`, `code`, note values) pass through `token`, which keeps
/// lowercase letters, digits and underscores and replaces everything else with "other".
///
/// Tracing is off unless a caller creates an `ActionTrace`. Every hook takes an optional trace
/// and, when it is nil, runs the wrapped work and nothing else: no clock read, no allocation.
public enum TracePhase: String, CaseIterable, Sendable {
  // Server: one tool call, in the order it runs.
  case request        // point: the tools/call frame was parsed
  case admitted       // point: the 8 s busy wait ended and this call owns the action slot
  case queue          // point: the action queue began running this call
  case call           // span: Server.call
  case reply          // span: the reply was written to the socket
  // Observation tools.
  case axRead = "ax_read"       // span: ClientSession.read (the accessibility walk)
  case capture                  // span: WindowScreenshot.capture (ScreenCaptureKit + JPEG)
  // ActionCheck.run, as wrapped by Server.checked.
  case validate                 // span: argument checks and delivery mode
  case focus                    // span: foreground focus, including its 150 ms repaint wait
  case prepare                  // span: the pre-baseline step (type_text's field click)
  case observe                  // span: one ActionView; n = 0 is the baseline, n >= 1 follow the action
  case act                      // span: the input itself (Input.click and friends)
  case wait                     // span: one sleep in the check loop; n = 0 is the fixed 250 ms, n >= 1 are polls; ms = asked duration
  case restore                  // span: handing the front app back after background input
  // Input.click.
  case inputPrepare = "input_prepare"   // span: verify, background focus and its 50 ms settle
  case move                             // point: pointer move posted
  case primerDown = "primer_down"       // point: off-screen primer down posted (background left click)
  case primerUp = "primer_up"           // point: off-screen primer up posted
  case pointerDown = "pointer_down"     // point: target button down posted; n = click number from 1
  case pointerUp = "pointer_up"         // point: target button up posted; n = click number from 1
}

public enum TraceEdge: String, Sendable { case start = "s", end = "e", point = "p" }

public enum TraceOutcome: String, Sendable { case ok, refused, error, busy }

/// Fixed keys for the few facts a run needs besides times.
public enum TraceNote: String, CaseIterable, Sendable {
  case mode      // background | foreground
  case change    // changed | unchanged | unchecked  (ActionCheck.changed on the final pair)
  case stray     // yes | no  (another app was seen in front)
}

public struct TraceMark: Equatable, Sendable {
  public let phase: TracePhase
  public let edge: TraceEdge
  /// Seconds on ProcessInfo.systemUptime, the same clock the fixture logs with.
  public let t: Double
  /// Ordinal within the phase, when the phase repeats.
  public let n: Int?
  /// A requested duration in milliseconds (wait only).
  public let ms: Int?
}

/// Where finished traces go. The helper's only real sink is Dev-channel only (ActionTraceFile).
public protocol ActionTraceSink: AnyObject {
  /// Called once per tool call, after its reply has been written. Must never throw or block long.
  func write(_ trace: ActionTrace)
}

/// Keeps finished traces in memory. For tests and the in-process baseline runner.
public final class MemoryTraceSink: ActionTraceSink {
  private let lock = NSLock()
  private var stored = [ActionTrace]()
  public init() {}
  public func write(_ trace: ActionTrace) { lock.lock(); stored.append(trace); lock.unlock() }
  public var traces: [ActionTrace] { lock.lock(); defer { lock.unlock() }; return stored }
}

public final class ActionTrace {
  public static let schemaVersion = 1
  /// Tool names a trace may record. Anything else is written as "other".
  public static let tools: Set<String> = ["list_apps", "request_app", "list_windows", "get_screenshot", "read_screen",
    "get_app_state", "enter_text", "set_value", "click_point", "click", "drag", "scroll", "type_text", "press_key", "reveal"]

  private static let seqLock = NSLock()
  private static var lastSeq: UInt64 = 0
  private static func nextSeq() -> UInt64 { seqLock.lock(); defer { seqLock.unlock() }; lastSeq += 1; return lastSeq }

  /// Lowercase letters, digits and underscores, at most 48 characters; anything else is "other".
  /// A refusal code keeps only the part before its first ";", which is where its prose begins.
  public static func token(_ raw: String) -> String {
    let head = raw.split(separator: ";", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? ""
    guard !head.isEmpty, head.utf8.count <= 48,
      head.utf8.allSatisfy({ ($0 >= 97 && $0 <= 122) || ($0 >= 48 && $0 <= 57) || $0 == 95 }) else { return "other" }
    return head
  }

  /// Process-wide ordinal, so traces from one helper run sort in the order calls arrived.
  public let seq: UInt64
  public let tool: String
  private let now: () -> Double
  private let lock = NSLock()
  private var stored = [TraceMark]()
  private var notes = [TraceNote: String]()
  private var result: (outcome: TraceOutcome, code: String?)?

  public init(tool: String, now: @escaping () -> Double = { ProcessInfo.processInfo.systemUptime }) {
    self.seq = Self.nextSeq()
    self.tool = Self.tools.contains(tool) ? tool : "other"
    self.now = now
    stored.reserveCapacity(48)
  }

  public func mark(_ phase: TracePhase, _ edge: TraceEdge = .point, n: Int? = nil, ms: Int? = nil) {
    let t = now()
    lock.lock(); stored.append(TraceMark(phase: phase, edge: edge, t: t, n: n, ms: ms)); lock.unlock()
  }
  public func note(_ key: TraceNote, _ value: String) {
    let value = Self.token(value)
    lock.lock(); notes[key] = value; lock.unlock()
  }
  /// The first outcome wins, so a late catch can't overwrite what the call already recorded.
  public func finish(_ outcome: TraceOutcome, code: String? = nil) {
    lock.lock(); defer { lock.unlock() }
    guard result == nil else { return }
    // SCHEMA.md: `code` is absent when ok.
    result = (outcome, outcome == .ok ? nil : code.map(Self.token))
  }

  public var marks: [TraceMark] { lock.lock(); defer { lock.unlock() }; return stored }
  public var outcome: TraceOutcome? { lock.lock(); defer { lock.unlock() }; return result?.outcome }
  public var code: String? { lock.lock(); defer { lock.unlock() }; return result?.code }
  public func noted(_ key: TraceNote) -> String? { lock.lock(); defer { lock.unlock() }; return notes[key] }

  /// Runs `body` between a start and an end mark. With no trace it only runs `body`.
  /// The end mark is written even when `body` throws.
  @inline(__always)
  public static func span<T>(_ trace: ActionTrace?, _ phase: TracePhase, n: Int? = nil, ms: Int? = nil,
    _ body: () throws -> T) rethrows -> T {
    guard let trace else { return try body() }
    trace.mark(phase, .start, n: n, ms: ms)
    defer { trace.mark(phase, .end, n: n) }
    return try body()
  }

  /// Hands out 0, 1, 2… for a phase that repeats inside one call (observe, wait).
  /// Not thread-safe; one counter belongs to one ActionCheck.run.
  public struct Counter {
    public private(set) var value = 0
    public init() {}
    public mutating func next() -> Int { defer { value += 1 }; return value }
  }

  /// One JSON object on one line, without the trailing newline. See bench/baseline/SCHEMA.md.
  public func jsonLine() -> Data {
    lock.lock(); let marks = stored, notes = notes, result = result; lock.unlock()
    var object: [String: Any] = ["v": Self.schemaVersion, "seq": seq, "tool": tool,
      "outcome": (result?.outcome ?? .error).rawValue,
      "marks": marks.map { mark -> [String: Any] in
        var row: [String: Any] = ["p": mark.phase.rawValue, "e": mark.edge.rawValue, "t": mark.t]
        if let n = mark.n { row["n"] = n }
        if let ms = mark.ms { row["ms"] = ms }
        return row
      }]
    if let code = result?.code { object["code"] = code }
    if !notes.isEmpty { object["notes"] = Dictionary(uniqueKeysWithValues: notes.map { ($0.key.rawValue, $0.value) }) }
    // A NaN or infinite `t` (only possible from an injected clock) makes JSONSerialization raise an
    // Objective-C exception that `try?` cannot catch, so check first.
    guard JSONSerialization.isValidJSONObject(object) else { return Data("{}".utf8) }
    return (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])) ?? Data("{}".utf8)
  }
}
