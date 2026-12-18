import Foundation

/// Ground-truth reporter. Every change prints one JSON line to stdout so a harness can score
/// independently of what the driver believes. No other output channel, no files, no network.
final class Truth {
  var selectedRow: String? = nil
  var note = ""
  var warmth = 0.5
  var size = 24.0
  var delayedCount = 0
  var rowOrder: [String] = []
  var innerY = 0.0, outerY = 0.0
  var innerMax = 0.0, outerMax = 0.0
  private(set) var sequence = 0
  var onChange: (() -> Void)?

  func line(event: String) -> String {
    var o: [String: Any] = [
      "seq": sequence, "uptime_ms": Int(ProcessInfo.processInfo.systemUptime * 1000),
      "inner_y": innerY, "inner_max": innerMax, "outer_y": outerY, "outer_max": outerMax,
      "event": event, "note": note, "warmth": warmth, "size": size,
      "delayed_count": delayedCount, "row_order": rowOrder,
    ]
    o["selected_row"] = selectedRow ?? NSNull()
    let data = try! JSONSerialization.data(withJSONObject: o, options: [.sortedKeys])
    return String(decoding: data, as: UTF8.self)
  }

  func emit(_ event: String) {
    sequence += 1
    let s = line(event: event)
    FileHandle.standardOutput.write(Data((s + "\n").utf8))
    onChange?()
  }
}

/// Deterministic shuffle for `--seed N` (SplitMix64) so a run is repeatable.
struct SplitMix64 {
  var state: UInt64
  mutating func next() -> UInt64 {
    state &+= 0x9E37_79B9_7F4A_7C15
    var z = state
    z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
    z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
    return z ^ (z >> 31)
  }
}

func seededOrder<T>(_ items: [T], seed: UInt64?) -> [T] {
  guard let seed else { return items }
  var g = SplitMix64(state: seed)
  var a = items
  var i = a.count - 1
  while i > 0 {
    let j = Int(g.next() % UInt64(i + 1))
    a.swapAt(i, j)
    i -= 1
  }
  return a
}

struct Options {
  var seed: UInt64? = nil
  var delayMs = 0
  static func parse(_ args: [String]) -> Options {
    var o = Options()
    var i = 1
    while i < args.count {
      switch args[i] {
      case "--seed": if i + 1 < args.count, let v = UInt64(args[i + 1]) { o.seed = v; i += 1 }
      case "--delay": if i + 1 < args.count, let v = Int(args[i + 1]), v >= 0 { o.delayMs = min(v, 60_000); i += 1 }
      default: break
      }
      i += 1
    }
    return o
  }
}
