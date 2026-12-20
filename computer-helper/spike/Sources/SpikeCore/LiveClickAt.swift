import CoreGraphics
import Foundation

/// Pure checks for "click anywhere" (docs/apexdriver/click-anywhere.md): a pixel of the screenshot the model was
/// shown becomes a point on the bound window, and nothing is pressed unless the pixels still look the same and the
/// bound window is the first thing on screen at that point. Nothing here touches the OS.
public enum LiveClickAt {
  /// The synthetic ref a pixel act is resolved under.
  public static func pseudoRef(_ at: [Int]) -> String { "@\(at.first ?? 0),\(at.count > 1 ? at[1] : 0)" }

  /// Image pixel -> global point. `view` is the geometry generation. The point must be inside the window and clear
  /// of every Island rect.
  public static func map(_ at: [Int], geometry: LiveGeometry?, view: UInt64, window: CGRect, exempt: [CGRect]) throws -> CGPoint {
    guard at.count == 2, let geometry else { throw Refusal("bad_geometry") }
    let p = try geometry.globalPoint(imageX: at[0], imageY: at[1], currentGeneration: view)
    guard window.insetBy(dx: -LiveVerifier.frameTolerance, dy: -LiveVerifier.frameTolerance).contains(p) else {
      throw Refusal("outside_window")
    }
    for r in exempt where r.contains(p) { throw Refusal("island_area") }
    return p
  }

  /// What the accessibility tree says is under the point.
  public struct Hit: Equatable {
    public var inBoundWindow: Bool
    public var role: String, subrole: String
    public var secure: Bool
    public init(inBoundWindow: Bool, role: String, subrole: String, secure: Bool) {
      self.inBoundWindow = inBoundWindow; self.role = role; self.subrole = subrole; self.secure = secure
    }
  }

  /// The element under the point must belong to the bound window and be neither protected nor secure.
  public static func admit(_ hit: Hit) throws {
    guard hit.inBoundWindow else { throw Refusal("occluded") }
    guard !Policy.protectedRole(hit.role, hit.subrole), !hit.secure else { throw Refusal("protected_field") }
  }

  // MARK: pixel ownership by window z-order

  public struct WindowRow: Equatable {
    public var number: Int
    public var pid: Int32
    public var layer: Int
    public var alpha: Double
    public var frame: CGRect
    /// Our own click-through cursor overlay: looked past.
    public var isOverlay: Bool
    /// A system surface that takes no mouse events and only shows up in the list because it covers the screen:
    /// the Dock's full-display window (layer 20, always front-most; measured 2026-12-19). Looked past.
    public var passesThrough: Bool
    public init(number: Int, pid: Int32, layer: Int, alpha: Double, frame: CGRect, isOverlay: Bool = false, passesThrough: Bool = false) {
      self.number = number; self.pid = pid; self.layer = layer; self.alpha = alpha; self.frame = frame
      self.isOverlay = isOverlay; self.passesThrough = passesThrough
    }
  }

  /// `rows` are front to back. The first visible window holding `point`, skipping our overlay.
  public static func frontWindow(at point: CGPoint, rows: [WindowRow]) -> WindowRow? {
    rows.first { $0.layer >= 0 && $0.alpha > 0 && !$0.isOverlay && !$0.passesThrough && $0.frame.contains(point) }
  }

  /// The first window at `point` must be the bound window: another app's window, a banner, a menu or a picture in
  /// picture over the spot refuses.
  public static func requireOwner(_ point: CGPoint, windowID: Int, rows: [WindowRow]) throws {
    guard let front = frontWindow(at: point, rows: rows), front.number == windowID else { throw Refusal("window_covered") }
  }

  // MARK: pixel re-check

  /// Mean absolute grey difference (0...255) over an 8x8 downsample above which the spot "changed". Re-captured
  /// identical content differs by under ~3 (caret blink, resampling); a hover highlight over a whole patch is
  /// ~10 to 15; a different thumbnail, icon or page region is typically 30+. 20 refuses real swaps and tolerates
  /// the noise. A same-brightness swap of tiny text can slip under it: the press itself still goes through the
  /// z-order, hit-test and editable-focus checks.
  public static let threshold = 20.0
  public static let patchPoints: CGFloat = 32
  public static let retryDelay = 0.15

  public static func grey8x8(_ image: CGImage) -> [UInt8]? {
    guard image.width >= 1, image.height >= 1, let ctx = CGContext(data: nil, width: 8, height: 8, bitsPerComponent: 8,
      bytesPerRow: 8, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue),
      let data = ctx.data else { return nil }
    ctx.interpolationQuality = .high
    ctx.draw(image, in: CGRect(x: 0, y: 0, width: 8, height: 8))
    return Array(UnsafeBufferPointer(start: data.assumingMemoryBound(to: UInt8.self), count: 64))
  }

  public static func meanDifference(_ a: CGImage, _ b: CGImage) -> Double? {
    guard let x = grey8x8(a), let y = grey8x8(b), x.count == y.count, !x.isEmpty else { return nil }
    var total = 0
    for i in 0..<x.count { total += abs(Int(x[i]) - Int(y[i])) }
    return Double(total) / Double(x.count)
  }

  /// The patch around `point`, as an image rect and as the global rect that exactly covers it.
  public static func patch(around point: CGPoint, geometry: LiveGeometry, view: UInt64) throws -> (image: IntRect, global: CGRect) {
    let half = patchPoints / 2
    let want = CGRect(x: point.x - half, y: point.y - half, width: patchPoints, height: patchPoints)
    guard let ir = try geometry.imageRect(want, currentGeneration: view) else { throw Refusal("outside_image") }
    return (ir, try geometry.globalRect(ir, currentGeneration: view))
  }

  /// Compares the patch of the frozen screenshot with a capture taken now (`capture` gets the global rect). One retry
  /// after `retryDelay`. `content_changed` when both reads differ; `capture_unavailable` when no capture arrives.
  public static func recheck(frozen: CGImage, geometry: LiveGeometry, point: CGPoint, view: UInt64,
    capture: (CGRect) -> CGImage?, pause: (Double) -> Void) throws {
    guard frozen.width == geometry.imageSize.width, frozen.height == geometry.imageSize.height else { throw Refusal("bad_geometry") }
    let spot = try patch(around: point, geometry: geometry, view: view)
    guard let before = frozen.cropping(to: CGRect(x: spot.image.x, y: spot.image.y, width: spot.image.w, height: spot.image.h))
    else { throw Refusal("outside_image") }
    var sawImage = false
    for attempt in 0..<2 {
      if attempt == 1 { pause(retryDelay) }
      guard let now = capture(spot.global), let diff = meanDifference(before, now) else { continue }
      sawImage = true
      if diff <= threshold { return }
    }
    throw Refusal(sawImage ? "content_changed" : "capture_unavailable")
  }
}
