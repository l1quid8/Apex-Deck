#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import CoreGraphics
import XCTest
@testable import SpikeApp

final class LiveDesktopPictureTests: XCTestCase {
  private let display = CGRect(x: 0, y: 0, width: 1920, height: 1080)

  private func window(_ id: UInt32, bundle: String? = "com.example.editor", pid: Int32? = 10, layer: Int = 0,
    onScreen: Bool = true, x: CGFloat = 100) -> LiveDesktopPicture.Candidate {
    .init(windowID: id, bundle: bundle, pid: pid, layer: layer, onScreen: onScreen,
      frame: CGRect(x: x, y: 100, width: 400, height: 300))
  }

  private func choose(_ listed: [UInt32], _ available: [LiveDesktopPicture.Candidate]) -> [UInt32]? {
    LiveDesktopPicture.choose(listed, from: available, display: display, ownPID: 1)
  }

  func testOnlyListedVisibleWindowsOnThisDisplayAreDrawn() {
    XCTAssertEqual(choose([1, 2, 3, 4, 9], [window(1), window(2, onScreen: false), window(3, layer: 25),
      window(4, x: 5000), window(5)]), [1])
  }

  func testNothingToDrawIsNil() {
    XCTAssertNil(choose([], [window(1)]))
    XCTAssertNil(choose([2], [window(1)]))
    XCTAssertNil(choose([1], [window(1, onScreen: false)]))
  }

  func testUnverifiedOrRefusedOwnerDropsThePicture() {
    for bad in [window(2, bundle: nil), window(2, pid: nil), window(2, pid: 1),
      window(2, bundle: "dev.apexdeck.driver"), window(2, bundle: "com.apple.keychainaccess")] {
      XCTAssertNil(choose([1, 2], [window(1), bad]))
    }
  }

  func testSizeKeepsAspectAndNeverEnlarges() {
    XCTAssertEqual(LiveDesktopPicture.size(width: 2560, height: 1440).map { [$0.width, $0.height] }, [1280, 720])
    XCTAssertEqual(LiveDesktopPicture.size(width: 1024, height: 768).map { [$0.width, $0.height] }, [1024, 768])
    XCTAssertNil(LiveDesktopPicture.size(width: 0, height: 768))
  }

  func testEncodeRespectsTheByteLimit() throws {
    let context = try XCTUnwrap(CGContext(data: nil, width: 64, height: 64, bitsPerComponent: 8, bytesPerRow: 0,
      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
    let image = try XCTUnwrap(context.makeImage())
    XCTAssertNotNil(LiveDesktopPicture.encode(image))
    XCTAssertNil(LiveDesktopPicture.encode(image, limit: 10))
  }
}
#endif
