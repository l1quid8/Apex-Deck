import Foundation

/// Pure pixel evidence for "did the action change the window". The old check compared one
/// before/after pair, so a blinking caret or spinner that happened to be in the other phase read
/// as a change. Three guards fix that: the quiet range accounts for ambient movement,
/// a pixel-only change must show in two consecutive post-action
/// samples, and a tiny region that also blinked beforehand is never enough.
public enum ChangeEvidence {
  /// A pixel moves when its grey level differs by more than this (same threshold as the old check).
  public static let moveThreshold = 12
  /// Share of unmasked pixels that must move: 0.3 %.
  public static let areaPermille = 3
  /// A moved region this small (0.5 % of the thumbnail) that also blinked is ambient, not a change.
  public static let blinkRegionPermille = 5
  /// Samples confirming a pixel-only change must be at least this far apart.
  public static let minSampleGap = 0.15

  /// true where the two quiet observations differ: caret blink, spinners, clocks.
  /// Mismatched or empty thumbnails give an empty mask (nothing masked).
  public static func ambientMask(_ a: [UInt8], _ b: [UInt8]) -> [Bool] {
    guard a.count == b.count, !a.isEmpty else { return [] }
    return zip(a, b).map { abs(Int($0) - Int($1)) > moveThreshold }
  }

  /// Whether `after` differs from `before` outside the mask, by more than 0.3 % of the unmasked
  /// pixels. Size mismatch or empty is a change (the window itself was resized or replaced).
  public static func pixelsDiffer(_ before: [UInt8], _ after: [UInt8], mask: [Bool] = []) -> Bool {
    pixelsDiffer(before, after, mask: mask, high: nil)
  }

  /// With a quiet range, even a blinking pixel can reveal a real change outside its
  /// range. Keep the mask for the small blink-edge exception only.
  static func pixelsDiffer(_ reference: Envelope.Reference, _ after: [UInt8], mask: [Bool], ignoring title: CGRect?) -> Bool {
    pixelsDiffer(reference.low, after, mask: mask, high: reference.high, title: title)
  }

  private static func pixelsDiffer(_ before: [UInt8], _ after: [UInt8], mask: [Bool], high: [UInt8]?, title: CGRect? = nil) -> Bool {
    guard before.count == after.count, !before.isEmpty else { return true }
    let useMask = mask.count == before.count
    var unmasked = 0, moved = 0
    var first = -1, last = -1
    var blinked = false
    for i in 0..<before.count {
      if high == nil, useMask, mask[i] { continue }
      unmasked += 1
      let value = Int(after[i])
      if value < Int(before[i]) - moveThreshold || value > Int(high?[i] ?? before[i]) + moveThreshold {
        if let title, title.contains(CGPoint(x: i % ThumbnailGrid.width, y: i / ThumbnailGrid.width)) { continue }
        moved += 1
        if first < 0 { first = i }
        last = i
      }
    }
    guard unmasked > 0, moved * 1000 > unmasked * areaPermille else { return false }
    // A small cluster that sits inside a stretch which also blinked is the same blink seen with
    // a slightly different edge, not new content.
    if useMask, last - first + 1 <= before.count * blinkRegionPermille / 1000 {
      for i in first...last where mask[i] { blinked = true; break }
      // Also look just outside the span: the blink's own rows/columns border the moved span.
      if !blinked {
        let pad = max(1, before.count * blinkRegionPermille / 1000)
        for i in max(0, first - pad)..<min(before.count, last + 1 + pad) where mask[i] { blinked = true; break }
      }
      if blinked { return false }
    }
    return true
  }

  /// Folds post-action samples into a verdict. Feed one sample at a time with its clock reading;
  /// `confirmed` becomes true only on a second hit at least `minSampleGap` after the first,
  /// with no miss between them. A first sample alone can never confirm.
  public struct Persistence: Equatable {
    public private(set) var confirmed = false
    private var firstHit: Double?
    public init() {}
    public mutating func add(hit: Bool, at time: Double) {
      guard !confirmed else { return }
      guard hit else { firstHit = nil; return }
      if let first = firstHit {
        if time - first >= ChangeEvidence.minSampleGap { confirmed = true }
      } else { firstHit = time }
    }
  }
}
