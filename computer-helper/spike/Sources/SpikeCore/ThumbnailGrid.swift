import Foundation
import CoreGraphics

/// The one thumbnail format both the one-shot capture (`WindowScreenshot.thumbnail`) and the live
/// stream (`LiveCapture`) produce, so their pixels sit on the same grid with the same grey conversion.
public enum ThumbnailGrid {
  public static let width = 96
  /// Height follows the window's aspect, clamped to 8...192.
  public static func size(windowWidth: Double, windowHeight: Double) -> (width: Int, height: Int) {
    guard windowWidth.isFinite, windowHeight.isFinite, windowWidth > 0, windowHeight > 0 else { return (width, 8) }
    let h = Int((Double(width) * windowHeight / windowWidth).rounded())
    return (width, max(8, min(192, h)))
  }
  /// Draws `image` into a `width` x `height` 8-bit greyscale buffer. nil if no context could be made.
  public static func greyscale(_ image: CGImage, width: Int, height: Int) -> [UInt8]? {
    guard width > 0, height > 0 else { return nil }
    var pixels = [UInt8](repeating: 0, count: width * height)
    let drawn = pixels.withUnsafeMutableBytes { buffer -> Bool in
      guard let context = CGContext(data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8,
        bytesPerRow: width, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue) else { return false }
      context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
      return true
    }
    return drawn ? pixels : nil
  }
}
