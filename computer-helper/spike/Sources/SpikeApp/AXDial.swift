#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import ApplicationServices
import Foundation
import SpikeCore

/// The AX operations a dial needs, so the state machine is testable without a real app.
protocol DialElement {
  var role: String { get }
  var frame: DialFrame? { get }
  func isSame(_ other: DialElement) -> Bool
  func readNumber() -> Double?            // current value as a finite number
  func bound(_ key: String) -> Double?    // AXMinValue / AXMaxValue / AXValueIncrement
  func valueSettable() -> Bool
  func write(_ v: Double) -> Bool         // AXValue write only; never input events
}

struct AXDialElement: DialElement {
  let ax: AXUIElement
  var role: String { string(ax, kAXRoleAttribute) ?? "" }
  var frame: DialFrame? { rect(ax).map { DialFrame($0.origin.x, $0.origin.y, $0.size.width, $0.size.height) } }
  func isSame(_ other: DialElement) -> Bool { (other as? AXDialElement).map { CFEqual(ax, $0.ax) } ?? false }
  func readNumber() -> Double? {
    guard let v = attr(ax, kAXValueAttribute) else { return nil }
    if let n = v as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID(), n.doubleValue.isFinite { return n.doubleValue }
    if let s = v as? String { return DialPolicy.parse(s) }
    return nil
  }
  func bound(_ key: String) -> Double? {
    guard let n = attr(ax, key) as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID(), n.doubleValue.isFinite else { return nil }
    return n.doubleValue
  }
  func valueSettable() -> Bool {
    guard attr(ax, kAXEnabledAttribute) as? Bool != false, safe(ax) else { return false }
    var settable: DarwinBoolean = false
    return AXUIElementIsAttributeSettable(ax, kAXValueAttribute as CFString, &settable) == .success && settable.boolValue
  }
  func write(_ v: Double) -> Bool {
    // A numeric NSTextField publishes a string even when its bounds are numbers.
    // Match the control's AXValue type on the first write. Never retry a write.
    guard v.isFinite, let current = attr(ax, kAXValueAttribute) else { return false }
    let value: CFTypeRef
    if role == kAXTextFieldRole, let text = current as? String, DialPolicy.parse(text) != nil {
      value = NSNumber(value: v).stringValue as CFString
    } else if let number = current as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID(), number.doubleValue.isFinite {
      value = NSNumber(value: v)
    } else { return false }
    return AXUIElementSetAttributeValue(ax, kAXValueAttribute as CFString, value) == .success
  }
}

/// One open dial. `driver/dial` handlers (lane h6) create it with `begin`, then call set/end/revert.
/// The caller refuses dials during takeover/cue/act/stop and calls `abort()` on onset/takeover/stop;
/// abort never writes.
final class AXDial {
  struct Reading: Equatable { let value: Double; let min: Double; let max: Double }
  private let element: DialElement
  private var policy: DialPolicy
  private var lastObserved: Double
  private let increment: Double?
  private var open = true
  private let clock: () -> TimeInterval

  /// The checks every dial start shares: role, settable value, a finite reading, bounds. `begin` and
  /// `probe` both go through here so they can never accept different elements. Reads only.
  private static func start(_ element: DialElement) throws -> (DialPolicy, Reading) {
    guard DialKind.forRole(element.role) != nil else { throw DialRefusal.notAllowed }
    guard element.valueSettable() else { throw DialRefusal.notAllowed }
    guard let original = element.readNumber() else { throw DialRefusal.badValue }
    let policy = try DialPolicy(role: element.role, frame: element.frame, original: original,
      min: element.bound(kAXMinValueAttribute), max: element.bound(kAXMaxValueAttribute))
    return (policy, Reading(value: original, min: policy.min, max: policy.max))
  }

  /// Returns the dial plus its starting reading, or throws a refusal code.
  static func begin(_ element: DialElement, clock: @escaping () -> TimeInterval = { ProcessInfo.processInfo.systemUptime })
    throws -> (AXDial, Reading) {
    let (policy, reading) = try start(element)
    return (AXDial(element, policy, clock), reading)
  }

  /// The reading `begin` would return, with no dial opened and nothing written to the element.
  static func probe(_ element: DialElement) throws -> Reading { try start(element).1 }

  private init(_ e: DialElement, _ p: DialPolicy, _ c: @escaping () -> TimeInterval) {
    element = e; policy = p; clock = c
    lastObserved = p.original
    increment = e.bound(kAXValueIncrementAttribute)
  }

  private func check(_ current: DialElement) throws {
    guard open else { throw DialRefusal.notOpen }
    guard element.isSame(current), !policy.isStale(role: current.role, frame: current.frame),
      current.valueSettable(), current.bound(kAXMinValueAttribute) == policy.min,
      current.bound(kAXMaxValueAttribute) == policy.max,
      current.bound(kAXValueIncrementAttribute) == increment else {
      open = false
      throw DialRefusal.elementStale
    }
    // Do not overwrite an edit that happened since begin or the last confirmed write.
    _ = try reading()
  }

  // Only a post-write read can differ from the previous observation. Accept the
  // actual wire representation, or the nearest tick of an advertised increment.
  // Never infer precision from an arbitrary edit or retry an ignored setter.
  private func confirms(_ value: Double, requested: Double) -> Bool {
    if value == requested { return true }
    guard (requested > lastObserved && value > lastObserved) ||
      (requested < lastObserved && value < lastObserved) else { return false }
    if policy.kind == .numericText, DialPolicy.parse(NSNumber(value: requested).stringValue) == value {
      return true
    }
    if policy.kind == .slider, Float(value).isFinite, Float(value) == Float(requested) { return true }
    guard let step = increment, step.isFinite, step > 0, step <= policy.max - policy.min else { return false }
    let ticks = ((requested - policy.original) / step).rounded()
    return value == policy.original + ticks * step
  }

  private func reading(afterWrite requested: Double? = nil) throws -> Reading {
    guard let value = element.readNumber(), value.isFinite, (policy.min...policy.max).contains(value),
      requested.map({ confirms(value, requested: $0) }) ?? (value == lastObserved) else {
      open = false
      throw DialRefusal.elementStale
    }
    lastObserved = value
    return Reading(value: value, min: policy.min, max: policy.max)
  }

  private func writeAndRead(_ value: Double?) throws -> Reading {
    if let value, !element.write(value) { open = false; throw DialRefusal.notAllowed }
    return try reading(afterWrite: value)
  }

  /// `live` is the element re-resolved by the caller from the same ref; it must still be the same one.
  func set(_ value: Double, live: DialElement) throws -> Reading {
    try check(live)
    switch try policy.set(value, now: clock()) {
    case .write(let v):
      return try writeAndRead(v)
    case .deferred(let v):
      return Reading(value: v, min: policy.min, max: policy.max)
    }
  }

  func end(live: DialElement) throws -> Reading {
    try check(live)
    open = false
    return try writeAndRead(policy.end(now: clock()))
  }

  func revert(live: DialElement) throws -> Reading {
    try check(live)
    open = false
    return try writeAndRead(policy.revert())
  }

  /// Onset, takeover, stop: end with no further write.
  func abort() { open = false }
  var isOpen: Bool { open }
}

/// The one open-dial slot of a helper session, with the op dispatch `driver/dial` needs.
/// Separate from the AX plumbing so it is testable with fake elements.
final class DialSlot {
  private let lock = NSLock()
  private var open: (dial: AXDial, view: UInt64, ref: String)?
  private var closed = false

  /// `live` is the element the caller resolved from `ref`. Throws `Refusal` with the wire code.
  func run(view: UInt64, ref: String, op: String, value: Double?, live: DialElement) throws -> AXDial.Reading {
    func refuse(_ error: Error) -> Refusal { Refusal((error as? DialRefusal)?.rawValue ?? "not_allowed") }
    lock.lock()
    defer { lock.unlock() }
    if closed { throw Refusal("not_allowed") }
    if op == "probe" {
      // Read-only: the same checks as `begin`, but no dial opens and nothing is written.
      guard open == nil else { throw Refusal("not_allowed") }
      do { return try AXDial.probe(live) } catch { throw refuse(error) }
    }
    if op == "begin" {
      guard open == nil else { throw Refusal("not_allowed") }
      do {
        let (dial, reading) = try AXDial.begin(live)
        open = (dial, view, ref)
        return reading
      } catch { throw refuse(error) }
    }
    guard let current = open, current.view == view, current.ref == ref else { throw Refusal("not_open") }
    do {
      switch op {
      case "set":
        guard let value else { throw DialRefusal.badValue }
        return try current.dial.set(value, live: live)
      case "end":
        open = nil
        return try current.dial.end(live: live)
      default:
        open = nil
        return try current.dial.revert(live: live)
      }
    } catch {
      if (error as? DialRefusal) != .badValue { open = nil }
      throw refuse(error)
    }
  }

  var hasOpenDial: Bool { lock.lock(); defer { lock.unlock() }; return open != nil }

  func abort() {
    lock.lock(); defer { lock.unlock() }
    open?.dial.abort()
    open = nil
  }

  /// Ends the slot for good. Returns false when it was already shut down.
  func shutdown() -> Bool {
    lock.lock(); defer { lock.unlock() }
    let already = closed
    closed = true
    open?.dial.abort(); open = nil
    return !already
  }
}
#endif
