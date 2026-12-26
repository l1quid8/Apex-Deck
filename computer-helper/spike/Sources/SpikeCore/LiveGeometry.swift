import CoreGraphics
import Foundation

public struct IntSize: Equatable { public let width: Int; public let height: Int
  public init(_ width: Int, _ height: Int) { self.width = width; self.height = height } }
public struct IntRect: Equatable { public let x: Int; public let y: Int; public let w: Int; public let h: Int
  public init(_ x: Int, _ y: Int, _ w: Int, _ h: Int) { self.x = x; self.y = y; self.w = w; self.h = h } }

/// Global screen points (top-left origin, may be negative on multi-display) ⇄ the pixels of
/// the image the model sees. One value per frozen sample; `generation` ties it to the window
/// state it was built from so a moved/resized window can never reuse it (`stale_geometry`).
///
/// Pixel space: the window is scaled by `scale` (backing 1×/2× times any downscale), an optional
/// `crop` (in that full-window pixel space) selects a sub-rect, and the content is placed at
/// `padding` inside an image of `imageSize` (letterbox). Padding pixels map to nothing.
public struct LiveGeometry: Equatable {
  public let windowFrame: CGRect
  public let scale: Double
  public let crop: IntRect?
  public let imageSize: IntSize
  public let padding: (x: Int, y: Int)
  public let generation: UInt64

  public static func == (a: LiveGeometry, b: LiveGeometry) -> Bool {
    a.windowFrame == b.windowFrame && a.scale == b.scale && a.crop == b.crop
      && a.imageSize == b.imageSize && a.padding == b.padding && a.generation == b.generation
  }

  /// Fails closed on any shape that cannot describe a real image.
  public init(windowFrame: CGRect, scale: Double, crop: IntRect? = nil, imageSize: IntSize,
              padding: (x: Int, y: Int) = (0, 0), generation: UInt64) throws {
    guard scale.isFinite, scale > 0, windowFrame.width > 0, windowFrame.height > 0,
      windowFrame.origin.x.isFinite, windowFrame.origin.y.isFinite,
      imageSize.width >= 1, imageSize.height >= 1, padding.x >= 0, padding.y >= 0
    else { throw Refusal("bad_geometry") }
    self.windowFrame = windowFrame; self.scale = scale; self.crop = crop
    self.imageSize = imageSize; self.padding = padding; self.generation = generation
    if let c = crop, c.x < 0 || c.y < 0 || c.w < 1 || c.h < 1 { throw Refusal("bad_geometry") }
    let content = contentSize
    guard content.width >= 1, content.height >= 1,
      padding.x + content.width <= imageSize.width, padding.y + content.height <= imageSize.height
    else { throw Refusal("bad_geometry") }
  }

  /// Size of the mapped region (the crop, or the whole scaled window) in image pixels.
  public var contentSize: IntSize {
    if let c = crop { return IntSize(c.w, c.h) }
    return IntSize(Int((windowFrame.width * scale).rounded()), Int((windowFrame.height * scale).rounded()))
  }
  private var cropOrigin: (x: Double, y: Double) { (Double(crop?.x ?? 0), Double(crop?.y ?? 0)) }

  /// Image pixel for a global point. Throws `stale_geometry`, `outside_image` or `in_padding`.
  public func imagePoint(_ p: CGPoint, currentGeneration: UInt64) throws -> (x: Int, y: Int) {
    guard currentGeneration == generation else { throw Refusal("stale_geometry") }
    guard p.x.isFinite, p.y.isFinite, windowFrame.contains(p) else { throw Refusal("outside_image") }
    let fx = (Double(p.x - windowFrame.minX) * scale - cropOrigin.x)
    let fy = (Double(p.y - windowFrame.minY) * scale - cropOrigin.y)
    let content = contentSize
    guard fx >= 0, fy >= 0, fx < Double(content.width), fy < Double(content.height) else {
      throw Refusal("outside_image")
    }
    let ix = Int(fx.rounded(.down)) + padding.x, iy = Int(fy.rounded(.down)) + padding.y
    guard ix >= 0, iy >= 0, ix < imageSize.width, iy < imageSize.height else { throw Refusal("outside_image") }
    return (ix, iy)
  }

  /// Centre of an image pixel in global points. Throws for padding or out-of-image pixels.
  public func globalPoint(imageX: Int, imageY: Int, currentGeneration: UInt64) throws -> CGPoint {
    guard currentGeneration == generation else { throw Refusal("stale_geometry") }
    guard imageX >= 0, imageY >= 0, imageX < imageSize.width, imageY < imageSize.height else {
      throw Refusal("outside_image")
    }
    let content = contentSize
    let cx = imageX - padding.x, cy = imageY - padding.y
    guard cx >= 0, cy >= 0, cx < content.width, cy < content.height else { throw Refusal("in_padding") }
    return CGPoint(x: windowFrame.minX + (Double(cx) + 0.5 + cropOrigin.x) / scale,
                   y: windowFrame.minY + (Double(cy) + 0.5 + cropOrigin.y) / scale)
  }

  /// Image rect for a global rect, clipped to the visible content; nil when nothing is visible.
  public func imageRect(_ r: CGRect, currentGeneration: UInt64) throws -> IntRect? {
    guard currentGeneration == generation else { throw Refusal("stale_geometry") }
    guard r.origin.x.isFinite, r.origin.y.isFinite, r.width.isFinite, r.height.isFinite,
      r.width >= 0, r.height >= 0 else { return nil }
    let content = contentSize
    let x0 = max(0, (Double(r.minX - windowFrame.minX) * scale - cropOrigin.x).rounded(.down))
    let y0 = max(0, (Double(r.minY - windowFrame.minY) * scale - cropOrigin.y).rounded(.down))
    let x1 = min(Double(content.width), (Double(r.maxX - windowFrame.minX) * scale - cropOrigin.x).rounded(.up))
    let y1 = min(Double(content.height), (Double(r.maxY - windowFrame.minY) * scale - cropOrigin.y).rounded(.up))
    guard x1 - x0 >= 1, y1 - y0 >= 1 else { return nil }
    return IntRect(Int(x0) + padding.x, Int(y0) + padding.y, Int(x1 - x0), Int(y1 - y0))
  }

  /// Global rect for an image rect (inverse of `imageRect`, within a pixel).
  public func globalRect(_ r: IntRect, currentGeneration: UInt64) throws -> CGRect {
    guard currentGeneration == generation else { throw Refusal("stale_geometry") }
    let content = contentSize
    let cx = r.x - padding.x, cy = r.y - padding.y
    guard r.w >= 1, r.h >= 1, cx >= 0, cy >= 0, cx + r.w <= content.width, cy + r.h <= content.height else {
      throw Refusal("outside_image")
    }
    return CGRect(x: windowFrame.minX + (Double(cx) + cropOrigin.x) / scale,
                  y: windowFrame.minY + (Double(cy) + cropOrigin.y) / scale,
                  width: Double(r.w) / scale, height: Double(r.h) / scale)
  }

  /// Virtual (no image) geometry, long edge capped so `frame` stays valid even when the model gets no picture.
  /// `density`: pixels per point of the picture this window would have. With it a look without a picture puts every
  /// control exactly where one with a picture does, so the two can be compared.
  public static func virtual(windowFrame: CGRect, generation: UInt64, longEdge: Double = 1280, density: Double = 1) throws -> LiveGeometry {
    let (w, h) = (Double(windowFrame.width), Double(windowFrame.height)), long = max(w, h)
    let s = long * density > longEdge && long > 0 ? longEdge / long : density
    let size = IntSize(max(1, Int((w * s).rounded())), max(1, Int((h * s).rounded())))
    let fit = density == 1 || w <= 0 || h <= 0 ? s : min(Double(size.width) / w, Double(size.height) / h)
    return try LiveGeometry(windowFrame: windowFrame, scale: fit, imageSize: size, generation: generation)
  }
}
