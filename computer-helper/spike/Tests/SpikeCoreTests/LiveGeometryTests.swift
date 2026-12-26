import XCTest
@testable import SpikeCore

final class LiveGeometryTests: XCTestCase {
  func geo(_ frame: CGRect, scale: Double = 2, crop: IntRect? = nil, size: IntSize? = nil,
           pad: (x: Int, y: Int) = (0, 0), gen: UInt64 = 1) throws -> LiveGeometry {
    let s = size ?? IntSize(Int((frame.width * scale).rounded()), Int((frame.height * scale).rounded()))
    return try LiveGeometry(windowFrame: frame, scale: scale, crop: crop, imageSize: s, padding: pad, generation: gen)
  }

  func testRoundTripWithinOnePixelAtBothScales() throws {
    for scale in [1.0, 2.0, 0.5] {
      let g = try geo(CGRect(x: 100, y: 50, width: 400, height: 300), scale: scale)
      for p in [CGPoint(x: 100, y: 50), CGPoint(x: 333.3, y: 201.7), CGPoint(x: 499.9, y: 349.9)] {
        let i = try g.imagePoint(p, currentGeneration: 1)
        let back = try g.globalPoint(imageX: i.x, imageY: i.y, currentGeneration: 1)
        XCTAssertLessThanOrEqual(abs(back.x - p.x) * scale, 1)
        XCTAssertLessThanOrEqual(abs(back.y - p.y) * scale, 1)
        let i2 = try g.imagePoint(back, currentGeneration: 1)
        XCTAssertEqual(i.x, i2.x); XCTAssertEqual(i.y, i2.y)
      }
    }
  }

  func testNegativeOriginSecondDisplay() throws {
    let g = try geo(CGRect(x: -1500, y: -200, width: 300, height: 200))
    let i = try g.imagePoint(CGPoint(x: -1400, y: -100), currentGeneration: 1)
    XCTAssertEqual(i.x, 200); XCTAssertEqual(i.y, 200)
  }

  func testRejectsOutsideImageAndWindowEdge() throws {
    let g = try geo(CGRect(x: 0, y: 0, width: 100, height: 100))
    XCTAssertThrowsError(try g.imagePoint(CGPoint(x: -1, y: 5), currentGeneration: 1)) { XCTAssertEqual(($0 as? Refusal)?.code, "outside_image") }
    XCTAssertThrowsError(try g.imagePoint(CGPoint(x: 100, y: 5), currentGeneration: 1)) { XCTAssertEqual(($0 as? Refusal)?.code, "outside_image") }
    XCTAssertThrowsError(try g.imagePoint(CGPoint(x: CGFloat.nan, y: 5), currentGeneration: 1))
    XCTAssertThrowsError(try g.globalPoint(imageX: 200, imageY: 0, currentGeneration: 1))
  }

  func testStaleGeneration() throws {
    let g = try geo(CGRect(x: 0, y: 0, width: 100, height: 100), gen: 4)
    XCTAssertThrowsError(try g.imagePoint(CGPoint(x: 5, y: 5), currentGeneration: 5)) { XCTAssertEqual(($0 as? Refusal)?.code, "stale_geometry") }
    XCTAssertThrowsError(try g.imageRect(CGRect(x: 0, y: 0, width: 5, height: 5), currentGeneration: 3)) { XCTAssertEqual(($0 as? Refusal)?.code, "stale_geometry") }
    XCTAssertNoThrow(try g.imagePoint(CGPoint(x: 5, y: 5), currentGeneration: 4))
  }

  func testLetterboxPaddingRejected() throws {
    // 100x50 pt window at 2x = 200x100 content, placed at (0,30) in a 200x160 image.
    let g = try geo(CGRect(x: 10, y: 10, width: 100, height: 50), size: IntSize(200, 160), pad: (0, 30))
    let i = try g.imagePoint(CGPoint(x: 10, y: 10), currentGeneration: 1)
    XCTAssertEqual(i.y, 30)
    XCTAssertThrowsError(try g.globalPoint(imageX: 5, imageY: 5, currentGeneration: 1)) { XCTAssertEqual(($0 as? Refusal)?.code, "in_padding") }
    XCTAssertThrowsError(try g.globalPoint(imageX: 5, imageY: 150, currentGeneration: 1)) { XCTAssertEqual(($0 as? Refusal)?.code, "in_padding") }
  }

  func testCropOffsetsAndRejectsOutsideCrop() throws {
    let g = try geo(CGRect(x: 0, y: 0, width: 200, height: 100), scale: 1, crop: IntRect(50, 20, 100, 60), size: IntSize(100, 60))
    let i = try g.imagePoint(CGPoint(x: 60, y: 30), currentGeneration: 1)
    XCTAssertEqual(i.x, 10); XCTAssertEqual(i.y, 10)
    XCTAssertThrowsError(try g.imagePoint(CGPoint(x: 10, y: 30), currentGeneration: 1))
    let back = try g.globalPoint(imageX: 10, imageY: 10, currentGeneration: 1)
    XCTAssertEqual(back.x, 60.5, accuracy: 0.01)
  }

  func testRectClipsAndRoundTrips() throws {
    let g = try geo(CGRect(x: 0, y: 0, width: 100, height: 100))
    XCTAssertEqual(try g.imageRect(CGRect(x: 10, y: 20, width: 30, height: 10), currentGeneration: 1), IntRect(20, 40, 60, 20))
    XCTAssertEqual(try g.imageRect(CGRect(x: -10, y: -10, width: 30, height: 30), currentGeneration: 1), IntRect(0, 0, 40, 40))
    XCTAssertNil(try g.imageRect(CGRect(x: 200, y: 0, width: 10, height: 10), currentGeneration: 1))
    XCTAssertNil(try g.imageRect(CGRect(x: 10, y: 10, width: 0, height: 5), currentGeneration: 1))
    let back = try g.globalRect(IntRect(20, 40, 60, 20), currentGeneration: 1)
    XCTAssertEqual(back, CGRect(x: 10, y: 20, width: 30, height: 10))
    XCTAssertThrowsError(try g.globalRect(IntRect(190, 0, 50, 5), currentGeneration: 1))
  }

  func testBadShapesRefused() {
    XCTAssertThrowsError(try LiveGeometry(windowFrame: CGRect(x: 0, y: 0, width: 0, height: 5), scale: 1, imageSize: IntSize(1, 1), generation: 1))
    XCTAssertThrowsError(try LiveGeometry(windowFrame: CGRect(x: 0, y: 0, width: 5, height: 5), scale: 0, imageSize: IntSize(1, 1), generation: 1))
    XCTAssertThrowsError(try LiveGeometry(windowFrame: CGRect(x: 0, y: 0, width: 100, height: 100), scale: 1, imageSize: IntSize(50, 50), generation: 1))
  }

  func testVirtualCapsLongEdge() throws {
    let g = try LiveGeometry.virtual(windowFrame: CGRect(x: 0, y: 0, width: 2560, height: 1280), generation: 1)
    XCTAssertEqual(g.imageSize, IntSize(1280, 640))
    let small = try LiveGeometry.virtual(windowFrame: CGRect(x: 0, y: 0, width: 400, height: 300), generation: 1)
    XCTAssertEqual(small.imageSize, IntSize(400, 300))
  }

  /// Live on 2026-12-22: a look with a picture and one without put the same file in two places, so no click went.
  func testAWindowHasOneScaleWithAndWithoutAPicture() throws {
    for (w, h) in [(920.0, 436.0), (740, 760), (301, 219), (1512, 944), (2560, 1291)] {
      let window = CGRect(x: 296, y: 140, width: w, height: h), scale = min(2, 1280 / max(w, h))
      let (pw, ph) = (Int((w * scale).rounded()), Int((h * scale).rounded()))
      let pictured = try LiveGeometry(windowFrame: window, scale: min(Double(pw) / w, Double(ph) / h),
        imageSize: IntSize(pw, ph), generation: 1)
      let plain = try LiveGeometry.virtual(windowFrame: window, generation: 1, density: 2)
      XCTAssertEqual(plain, pictured, "\(w)×\(h)")
    }
  }
}
