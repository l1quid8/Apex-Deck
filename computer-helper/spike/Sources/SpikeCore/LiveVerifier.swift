import CoreGraphics
import Foundation

/// An AX read of the bound window at one moment (before or after the capture).
public struct LiveAXRead<H> {
  public var windowID: UInt32
  public var frame: CGRect
  /// Projected elements in projection order: native handle + role.
  public var elements: [(handle: H, role: String)]
  /// Sheets/modals/child windows attached to the window at this moment.
  public var childSurfaces: Int
  public init(windowID: UInt32, frame: CGRect, elements: [(handle: H, role: String)], childSurfaces: Int) {
    self.windowID = windowID; self.frame = frame; self.elements = elements; self.childSurfaces = childSurfaces
  }
}

/// What a fresh read of one element says right before an effect.
public struct LiveElementRead<H> {
  public var handle: H?
  public var role: String
  public var enabled: Bool
  public var frame: CGRect?
  public var windowFrame: CGRect
  /// `LiveEntry.signature` computed from the live element.
  public var signature: String
  public init(handle: H?, role: String, enabled: Bool, frame: CGRect?, windowFrame: CGRect, signature: String = "") {
    self.handle = handle; self.role = role; self.enabled = enabled; self.frame = frame; self.windowFrame = windowFrame
    self.signature = signature
  }
}

public struct LiveResolved<H> {
  public let handle: H
  /// Where a click would land (global points).
  public let point: CGPoint
}

public enum LiveVerifier {
  public static let frameTolerance: CGFloat = 1

  static func near(_ a: CGRect, _ b: CGRect, _ t: CGFloat = frameTolerance) -> Bool {
    abs(a.minX - b.minX) <= t && abs(a.minY - b.minY) <= t
      && abs(a.width - b.width) <= t && abs(a.height - b.height) <= t
  }

  /// Changes known even if the second walk stopped before reaching every element.
  /// A matching window alone never authorizes pixels.
  public static func windowChange<H>(before: LiveAXRead<H>, sampleWindowFrame: CGRect,
                                    after: LiveAXRead<H>) -> LiveWithheld? {
    if after.childSurfaces > before.childSurfaces { return .modalInserted }
    guard before.windowID == after.windowID else { return .incoherent }
    guard near(before.frame, after.frame), near(before.frame, sampleWindowFrame) else { return .incoherent }
    return nil
  }

  /// Is the observation internally consistent? nil = coherent. A new sheet/modal/child window
  /// wins over generic incoherence so the person hears the better reason.
  public static func coherence<H>(before: LiveAXRead<H>, sampleWindowFrame: CGRect, after: LiveAXRead<H>,
                                  same: (H, H) -> Bool) -> LiveWithheld? {
    if let reason = windowChange(before: before, sampleWindowFrame: sampleWindowFrame, after: after) { return reason }
    guard before.elements.count == after.elements.count else { return .incoherent }
    for (b, a) in zip(before.elements, after.elements) {
      guard b.role == a.role, same(b.handle, a.handle) else { return .incoherent }
    }
    return nil
  }

  /// Immediately before posting input: the ref must still be the same element, in the same
  /// place, enabled, inside its window and clear of the Island. Refusal ⇒ the caller answers `stale`/`refused`.
  public static func revalidate<H>(_ entry: LiveEntry<H>, live: LiveElementRead<H>?, exempt: [CGRect],
                                   same: (H, H) -> Bool) -> Result<LiveResolved<H>, Refusal> {
    guard let live, let h = live.handle, let f = live.frame else { return .failure(Refusal("target_gone")) }
    guard same(entry.handle, h) else { return .failure(Refusal("element_changed")) }
    guard live.role == entry.role else { return .failure(Refusal("role_changed")) }
    guard live.enabled else { return .failure(Refusal("disabled")) }
    guard live.signature == entry.signature else { return .failure(Refusal("content_changed")) }
    guard near(f, entry.frame) else { return .failure(Refusal("moved")) }
    let w = live.windowFrame.insetBy(dx: -frameTolerance, dy: -frameTolerance)
    if let rec = entry.recognized {
      // A word read off the frame: the click lands on the word, which must still be inside the window, on its
      // backing element and clear of the Island. The backing element may be a container larger than the window.
      guard w.contains(rec.box) else { return .failure(Refusal("outside_window")) }
      guard f.insetBy(dx: -frameTolerance, dy: -frameTolerance).contains(rec.point) else { return .failure(Refusal("moved")) }
      for r in exempt where r.intersects(rec.box) || r.contains(rec.point) { return .failure(Refusal("island_area")) }
      return .success(LiveResolved(handle: h, point: rec.point))
    }
    guard w.contains(f) else { return .failure(Refusal("outside_window")) }
    let centre = CGPoint(x: f.midX, y: f.midY)
    for r in exempt where r.intersects(f) || r.contains(centre) { return .failure(Refusal("island_area")) }
    return .success(LiveResolved(handle: h, point: centre))
  }
}
