import Foundation

// Non-UI half of the baseline fixture: rows, the stdin command reader and the stdout event log.
// The formats are fixed by computer-helper/bench/baseline/SCHEMA.md section 2; change that first.

enum FixtureRows {
  // Index = row identity, never the on-screen position. Rows 3 and 4 are the near-identical pair.
  static let labels: [String] = [
    "Bracket A-1042", "Bracket A-1077", "Clamp A-1190", "Hinge B-2210",
    "Hinge B-2218", "Latch C-3301", "Latch C-3355", "Spring D-4409",
    "Washer E-5507", "Spacer F-6012", "Gasket G-7120", "Rivet H-8031",
  ]

  // On-screen order for one window: result[position] = row identity.
  //
  // Reproduce exactly (all arithmetic wrapping on UInt64):
  //   SplitMix64 next():
  //     state = state &+ 0x9E3779B97F4A7C15
  //     z = state
  //     z = (z ^ (z >> 30)) &* 0xBF58476D1CE4E5B9
  //     z = (z ^ (z >> 27)) &* 0x94D049BB133111EB
  //     return z ^ (z >> 31)
  //   starting from state = seed (seed 0 is fine: the first add makes it nonzero).
  //   Fisher-Yates, downward: a = [0, 1, ..., 11]; for i in 11 down to 1:
  //     j = Int(next() % UInt64(i + 1)); swap a[i], a[j]
  // The modulo bias is below 2^-59 per draw, which is irrelevant here.
  // Main uses `seed`, decoy uses `seed ^ 0x9E3779B97F4A7C15` (the caller applies the xor).
  static func order(seed: UInt64) -> [Int] {
    var state = seed
    func next() -> UInt64 {
      state = state &+ 0x9E37_79B9_7F4A_7C15
      var z = state
      z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
      z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
      return z ^ (z >> 31)
    }
    var a = Array(0..<labels.count)
    var i = a.count - 1
    while i > 0 {
      let j = Int(next() % UInt64(i + 1))
      a.swapAt(i, j)
      i -= 1
    }
    return a
  }
}

struct TrialSpec {
  let trial: Int
  let seed: UInt64
  let target: Int
  let delayMs: Int
  let change: Bool
  let blink: Bool
}

enum FixtureCommand {
  case trial(TrialSpec)
  case quit

  // Strict: `trial <trial> <seed> <target> <delay_ms> <0|1> <0|1>` or `quit`, single spaces,
  // plain decimal digits only (no sign). Surrounding whitespace (a CR from the runner) is tolerated.
  // Anything else is nil and the caller ignores it.
  static func parse(_ line: String) -> FixtureCommand? {
    let s = line.trimmingCharacters(in: .whitespacesAndNewlines)
    if s == "quit" { return .quit }
    let f = s.split(separator: " ", omittingEmptySubsequences: false).map(String.init)
    guard f.count == 7, f[0] == "trial" else { return nil }
    func digits(_ x: String) -> Bool {
      !x.isEmpty && x.utf8.allSatisfy { $0 >= 48 && $0 <= 57 }
    }
    func flag(_ x: String) -> Bool? { x == "0" ? false : x == "1" ? true : nil }
    guard f[1...4].allSatisfy(digits),
          let trial = Int(f[1]), trial >= 1,
          let seed = UInt64(f[2]),
          let target = Int(f[3]), (0...11).contains(target),
          let delay = Int(f[4]), (0...5000).contains(delay),
          let change = flag(f[5]), let blink = flag(f[6])
    else { return nil }
    return .trial(TrialSpec(trial: trial, seed: seed, target: target, delayMs: delay,
                            change: change, blink: blink))
  }
}

final class FixtureLog {
  static let shared = FixtureLog()
  private let lock = NSLock()

  private init() {}

  // Each method reads the clock before anything else, so `t` is the call instant.
  func ready(main: Int, decoy: Int, blinkArea: Double) {
    let t = ProcessInfo.processInfo.systemUptime
    let wall = Date().timeIntervalSince1970
    emit("{\"ev\":\"ready\",\"t\":\(num(t)),\"wall\":\(num(wall)),\"main\":\(main),\"decoy\":\(decoy),\"blink_area\":\(num(blinkArea))}")
  }

  func presented(trial: Int, target: Int) {
    let t = ProcessInfo.processInfo.systemUptime
    emit("{\"ev\":\"presented\",\"t\":\(num(t)),\"trial\":\(trial),\"target\":\(target),\"proxy\":\"app_display_pass\"}")
  }

  func received(trial: Int, window: String, row: Int, kind: String, eventTime: Double) {
    let t = ProcessInfo.processInfo.systemUptime
    let k = kind == "down" || kind == "up" ? kind : "other"
    emit("{\"ev\":\"received\",\"t\":\(num(t)),\"event_t\":\(num(eventTime)),\"trial\":\(trial),\"window\":\"\(role(window))\",\"row\":\(row),\"kind\":\"\(k)\"}")
  }

  func action(trial: Int, window: String, row: Int) {
    let t = ProcessInfo.processInfo.systemUptime
    emit("{\"ev\":\"action\",\"t\":\(num(t)),\"trial\":\(trial),\"window\":\"\(role(window))\",\"row\":\(row)}")
  }

  func state(trial: Int, row: Int) {
    let t = ProcessInfo.processInfo.systemUptime
    emit("{\"ev\":\"state\",\"t\":\(num(t)),\"trial\":\(trial),\"row\":\(row)}")
  }

  func focus(trial: Int, window: String) {
    let t = ProcessInfo.processInfo.systemUptime
    emit("{\"ev\":\"focus\",\"t\":\(num(t)),\"trial\":\(trial),\"window\":\"\(role(window))\"}")
  }

  // Only fixed words ever reach the log.
  private func role(_ w: String) -> String { w == "main" || w == "decoy" ? w : "other" }

  // Swift's Double description is the shortest string that round-trips, so full precision.
  // Non-finite values cannot be JSON numbers; they never occur for these clocks.
  private func num(_ x: Double) -> String { x.isFinite ? "\(x)" : "0" }

  private func emit(_ json: String) {
    let bytes = Array((json + "\n").utf8)
    lock.lock()
    defer { lock.unlock() }
    bytes.withUnsafeBytes { buf in
      var off = 0
      // One write in practice; the loop only covers a short write on a full pipe.
      while off < buf.count {
        let n = write(STDOUT_FILENO, buf.baseAddress! + off, buf.count - off)
        if n < 0 { if errno == EINTR { continue }; return }
        off += n
      }
    }
  }
}

final class FixtureCommands {
  // Reads stdin on a background thread and hands commands to `handler` on the main queue,
  // in arrival order. Malformed lines are dropped. End of file delivers `.quit`.
  static func listen(_ handler: @escaping (FixtureCommand) -> Void) {
    let thread = Thread {
      while let line = readLine(strippingNewline: true) {
        guard let cmd = FixtureCommand.parse(line) else { continue }
        DispatchQueue.main.async { handler(cmd) }
        if case .quit = cmd { return }
      }
      DispatchQueue.main.async { handler(.quit) }
    }
    thread.name = "fixture-stdin"
    thread.start()
  }
}
