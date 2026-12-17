import Foundation

/// Something that can say "the target just changed". `wait` blocks up to `timeout` seconds and
/// returns true as soon as a signal arrived (consuming it), false when the time ran out.
public protocol WakeSource {
  func wait(timeout: Double) -> Bool
}

/// A wait that ends early when the app reports a change and otherwise polls on a fixed beat,
/// never past its deadline. Pure: the clock and the signal source are injected.
public enum ActionWait {
  public static let poll = 0.2
  /// Even a signal storm leaves this much between samples, so a screenshot is never taken in a loop.
  public static let floor = 0.05
  public enum Outcome: Equatable { case woke, timedOut }

  @discardableResult
  public static func wait(_ seconds: Double, wake: WakeSource, now: () -> Double, poll: Double = ActionWait.poll,
    floor: Double = ActionWait.floor) -> Outcome {
    let start = now()
    let deadline = start + max(0, seconds)
    let minimum = min(start + floor, deadline)
    while true {
      let remaining = deadline - now()
      if remaining <= 0 { return .timedOut }
      if wake.wait(timeout: min(poll, remaining)) {
        // Honour the floor before reporting, so signals can't make samples back-to-back.
        let left = minimum - now()
        if left > 0 { _ = wake.wait(timeout: left) }
        return .woke
      }
    }
  }
}

/// A thread-safe wake flag. Signals coalesce; `wait` consumes them.
public final class WakeSignal: WakeSource {
  private let condition = NSCondition()
  private var pending = false
  public init() {}
  public func signal() {
    condition.lock(); pending = true; condition.signal(); condition.unlock()
  }
  public func wait(timeout: Double) -> Bool {
    condition.lock(); defer { condition.unlock() }
    if !pending { _ = condition.wait(until: Date(timeIntervalSinceNow: max(0, timeout))) }
    let was = pending
    pending = false
    return was
  }
}
