import Foundation

/// Pure rules for By Feel dials: one real, reversible numeric AX control.
/// No AX calls here; AXDial.swift feeds it readings and performs the writes it asks for.
public enum DialKind: Equatable {
  case slider, stepper, numericText

  /// Allow-list. Anything else is not a dial.
  public static func forRole(_ role: String) -> DialKind? {
    switch role {
    case "AXSlider": return .slider
    case "AXIncrementor", "AXStepper": return .stepper
    case "AXTextField": return .numericText
    default: return nil
    }
  }
}

public enum DialRefusal: String, Error, Equatable {
  case notAllowed = "not_allowed"
  case noBounds = "no_bounds"
  case elementStale = "element_stale"
  case badValue = "bad_value"
  case notOpen = "not_open"
}

/// What the caller must do after `set`.
public enum DialStep: Equatable {
  case write(Double)   // write this clamped value now
  case deferred(Double) // too soon (rate limit) or write-on-release; value is stored, nothing to write
}

public struct DialFrame: Equatable {
  public var x, y, w, h: Double
  public init(_ x: Double, _ y: Double, _ w: Double, _ h: Double) { self.x = x; self.y = y; self.w = w; self.h = h }
}

public struct DialPolicy {
  public static let maxWritesPerSecond = 15.0
  public static let minInterval = 1.0 / maxWritesPerSecond

  public let kind: DialKind
  public let original: Double
  public let min: Double
  public let max: Double
  public private(set) var pending: Double?
  public private(set) var current: Double
  private let role: String
  private let frame: DialFrame?
  private var lastWrite: TimeInterval?
  private var wrote = false

  /// Parse a numeric text value: finite, plain number only.
  public static func parse(_ text: String) -> Double? {
    let t = text.trimmingCharacters(in: .whitespaces)
    guard !t.isEmpty, t.utf8.count <= 32, let v = Double(t), v.isFinite else { return nil }
    return v
  }

  /// `min`/`max` nil means the element gave no bound. Sliders/steppers without bounds refuse too:
  /// clamping needs real limits, and we never invent them.
  public init(role: String, frame: DialFrame?, original: Double, min: Double?, max: Double?) throws {
    guard let kind = DialKind.forRole(role) else { throw DialRefusal.notAllowed }
    guard original.isFinite else { throw DialRefusal.badValue }
    guard let lo = min, let hi = max, lo.isFinite, hi.isFinite, lo < hi else { throw DialRefusal.noBounds }
    self.kind = kind; self.role = role; self.frame = frame
    self.original = original; self.min = lo; self.max = hi; self.current = original
  }

  public func clamp(_ v: Double) -> Double { Swift.min(max, Swift.max(min, v)) }

  /// Same element? Role and frame must match what `begin` saw. (Identity via CFEqual is the caller's check.)
  public func isStale(role now: String, frame nowFrame: DialFrame?) -> Bool {
    now != role || nowFrame != frame
  }

  public mutating func set(_ value: Double, now: TimeInterval) throws -> DialStep {
    guard value.isFinite else { throw DialRefusal.badValue }
    let v = clamp(value)
    pending = v
    if kind == .numericText { return .deferred(v) }  // write-on-release
    if let last = lastWrite, now - last < Self.minInterval { return .deferred(v) }
    return commit(v, now: now)
  }

  private mutating func commit(_ v: Double, now: TimeInterval) -> DialStep {
    lastWrite = now; wrote = true; current = v; pending = nil
    return .write(v)
  }

  /// Release: the final value is always written once if it differs from what is on the element.
  public mutating func end(now: TimeInterval) -> Double? {
    defer { pending = nil }
    guard let v = pending else { return nil }
    if kind != .numericText, wrote, v == current { return nil }
    if kind == .numericText, v == original, !wrote { return nil }
    current = v; wrote = true; lastWrite = now
    return v
  }

  /// Back to the original value. Unrate-limited: reverting must always land.
  public mutating func revert() -> Double? {
    pending = nil
    guard wrote || current != original else { return nil }
    current = original; wrote = false
    return original
  }
}
