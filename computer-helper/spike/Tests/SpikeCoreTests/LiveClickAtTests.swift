import CoreGraphics
import XCTest
@testable import SpikeCore

final class LiveClickAtTests: XCTestCase {
  private func geometry(window: CGRect, image: IntSize, view: UInt64 = 5) throws -> LiveGeometry {
    let s = min(Double(image.width) / window.width, Double(image.height) / window.height)
    return try LiveGeometry(windowFrame: window, scale: s, imageSize: image, generation: view)
  }

  // MARK: mapping
  func testMapsAPixelThroughTheGeometryEvenWhenTheImageIsDownscaled() throws {
    let window = CGRect(x: 100, y: 50, width: 2000, height: 1000)          // image is 1280 wide: scale 0.64
    let g = try geometry(window: window, image: IntSize(1280, 640))
    let p = try LiveClickAt.map([640, 320], geometry: g, view: 5, window: window, exempt: [])
    XCTAssertEqual(p.x, 100 + 640.5 / 0.64, accuracy: 0.01)
    XCTAssertEqual(p.y, 50 + 320.5 / 0.64, accuracy: 0.01)
  }

  func testRefusesPixelsOutsideTheImageAndStaleGeometry() throws {
    let window = CGRect(x: 0, y: 0, width: 400, height: 300)
    let g = try geometry(window: window, image: IntSize(800, 600))
    XCTAssertThrowsError(try LiveClickAt.map([800, 0], geometry: g, view: 5, window: window, exempt: []))
    XCTAssertThrowsError(try LiveClickAt.map([-1, 0], geometry: g, view: 5, window: window, exempt: []))
    XCTAssertThrowsError(try LiveClickAt.map([1, 1, 1], geometry: g, view: 5, window: window, exempt: []))
    XCTAssertThrowsError(try LiveClickAt.map([1, 1], geometry: g, view: 6, window: window, exempt: [])) {
      XCTAssertEqual(($0 as? Refusal)?.code, "stale_geometry")
    }
    XCTAssertThrowsError(try LiveClickAt.map([1, 1], geometry: nil, view: 5, window: window, exempt: []))
  }

  func testRefusesAPointOutsideTheMovedWindow() throws {
    let g = try geometry(window: CGRect(x: 0, y: 0, width: 400, height: 300), image: IntSize(800, 600))
    XCTAssertThrowsError(try LiveClickAt.map([700, 500], geometry: g, view: 5, window: CGRect(x: 0, y: 0, width: 300, height: 200),
      exempt: [])) { XCTAssertEqual(($0 as? Refusal)?.code, "outside_window") }
  }

  func testRefusesAnIslandRect() throws {
    let window = CGRect(x: 0, y: 0, width: 400, height: 300)
    let g = try geometry(window: window, image: IntSize(800, 600))
    XCTAssertThrowsError(try LiveClickAt.map([200, 100], geometry: g, view: 5, window: window,
      exempt: [CGRect(x: 90, y: 40, width: 40, height: 20)])) { XCTAssertEqual(($0 as? Refusal)?.code, "island_area") }
    XCTAssertNoThrow(try LiveClickAt.map([200, 100], geometry: g, view: 5, window: window,
      exempt: [CGRect(x: 300, y: 200, width: 40, height: 20)]))
  }

  func testGeometryHoldsForOddWindowSizesWhenTheImageIsRounded() throws {
    var checked = 0
    for w in stride(from: 301.0, through: 977.0, by: 37.3) {
      for h in stride(from: 211.0, through: 903.0, by: 41.7) {
        let scale: CGFloat = 2
        let image = IntSize(Int((w * scale).rounded()), Int((h * scale).rounded()))
        let s = min(Double(image.width) / w, Double(image.height) / h)
        XCTAssertNoThrow(try LiveGeometry(windowFrame: CGRect(x: 0, y: 0, width: w, height: h), scale: s, imageSize: image,
          generation: 1), "\(w)x\(h)")
        checked += 1
      }
    }
    XCTAssertGreaterThan(checked, 200)
  }

  // MARK: element under the point
  func testSecureProtectedOrForeignElementsRefuse() {
    func code(_ hit: LiveClickAt.Hit) -> String? { do { try LiveClickAt.admit(hit); return nil } catch { return (error as? Refusal)?.code } }
    XCTAssertNil(code(.init(inBoundWindow: true, role: "AXButton", subrole: "", secure: false)))
    XCTAssertEqual(code(.init(inBoundWindow: false, role: "AXButton", subrole: "", secure: false)), "occluded")
    XCTAssertEqual(code(.init(inBoundWindow: true, role: "AXTextField", subrole: "AXSecureTextField", secure: true)), "protected_field")
    XCTAssertEqual(code(.init(inBoundWindow: true, role: "AXTextField", subrole: "", secure: true)), "protected_field")
    XCTAssertEqual(code(.init(inBoundWindow: true, role: "AXSecureTextField", subrole: "", secure: false)), "protected_field")
  }

  // MARK: z-order
  func testAnotherWindowOnTopOfThePointRefuses() throws {
    let bound = LiveClickAt.WindowRow(number: 10, pid: 1, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 0, width: 400, height: 300))
    let banner = LiveClickAt.WindowRow(number: 99, pid: 2, layer: 25, alpha: 1, frame: CGRect(x: 300, y: 0, width: 100, height: 60))
    let p = CGPoint(x: 350, y: 20), q = CGPoint(x: 50, y: 200)
    XCTAssertThrowsError(try LiveClickAt.requireOwner(p, windowID: 10, rows: [banner, bound])) {
      XCTAssertEqual(($0 as? Refusal)?.code, "window_covered")
    }
    XCTAssertNoThrow(try LiveClickAt.requireOwner(q, windowID: 10, rows: [banner, bound]))
    XCTAssertNoThrow(try LiveClickAt.requireOwner(p, windowID: 10, rows: [bound]))
    // Another normal window in front, even a transparent-looking one with alpha, covers; alpha 0 and below-desktop do not.
    let other = LiveClickAt.WindowRow(number: 11, pid: 3, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 0, width: 400, height: 300))
    XCTAssertThrowsError(try LiveClickAt.requireOwner(q, windowID: 10, rows: [other, bound]))
    var ghost = other; ghost.alpha = 0
    XCTAssertNoThrow(try LiveClickAt.requireOwner(q, windowID: 10, rows: [ghost, bound]))
    XCTAssertThrowsError(try LiveClickAt.requireOwner(q, windowID: 10, rows: []))
  }

  func testOurOwnCursorOverlayIsLookedPast() throws {
    let bound = LiveClickAt.WindowRow(number: 10, pid: 1, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 0, width: 400, height: 300))
    let overlay = LiveClickAt.WindowRow(number: 50, pid: 9, layer: 25, alpha: 1, frame: CGRect(x: 0, y: 0, width: 1920, height: 1080),
      isOverlay: true)
    XCTAssertNoThrow(try LiveClickAt.requireOwner(CGPoint(x: 10, y: 10), windowID: 10, rows: [overlay, bound]))
    var prompt = overlay; prompt.isOverlay = false
    XCTAssertThrowsError(try LiveClickAt.requireOwner(CGPoint(x: 10, y: 10), windowID: 10, rows: [prompt, bound]))
  }

  func testTheDocksFullScreenPassThroughWindowIsLookedPast() throws {
    let bound = LiveClickAt.WindowRow(number: 10, pid: 1, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 0, width: 400, height: 300))
    var dock = LiveClickAt.WindowRow(number: 17, pid: 797, layer: 20, alpha: 1, frame: CGRect(x: 0, y: 0, width: 1512, height: 982))
    XCTAssertThrowsError(try LiveClickAt.requireOwner(CGPoint(x: 50, y: 50), windowID: 10, rows: [dock, bound]))
    dock.passesThrough = true
    XCTAssertNoThrow(try LiveClickAt.requireOwner(CGPoint(x: 50, y: 50), windowID: 10, rows: [dock, bound]))
  }

  // MARK: pixel re-check
  private func image(_ w: Int, _ h: Int, grey: (Int, Int) -> UInt8) throws -> CGImage {
    var bytes = [UInt8](repeating: 0, count: w * h)
    for y in 0..<h { for x in 0..<w { bytes[y * w + x] = grey(x, y) } }
    let provider = try XCTUnwrap(CGDataProvider(data: Data(bytes) as CFData))
    return try XCTUnwrap(CGImage(width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 8, bytesPerRow: w,
      space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGBitmapInfo(rawValue: 0), provider: provider, decode: nil,
      shouldInterpolate: false, intent: .defaultIntent))
  }

  private func fixture() throws -> (frozen: CGImage, g: LiveGeometry, point: CGPoint) {
    let frozen = try image(200, 100) { x, y in UInt8((x / 4 + y / 4) % 2 == 0 ? 40 : 200) }   // a checkerboard
    let g = try LiveGeometry(windowFrame: CGRect(x: 10, y: 20, width: 100, height: 50), scale: 2, imageSize: IntSize(200, 100), generation: 5)
    return (frozen, g, try g.globalPoint(imageX: 100, imageY: 50, currentGeneration: 5))
  }

  func testAnUnchangedPatchPassesAndAChangedOneRefusesAfterOneRetry() throws {
    let (frozen, g, point) = try fixture()
    var asked = [CGRect](), pauses = [Double]()
    // The same pixels, taken from the frozen image at the rect it was asked for.
    func same(_ r: CGRect) -> CGImage? {
      asked.append(r)
      let local = CGRect(x: (r.minX - 10) * 2, y: (r.minY - 20) * 2, width: r.width * 2, height: r.height * 2)
      return frozen.cropping(to: local)
    }
    try LiveClickAt.recheck(frozen: frozen, geometry: g, point: point, view: 5, capture: same, pause: { pauses.append($0) })
    XCTAssertEqual(asked.count, 1); XCTAssertTrue(pauses.isEmpty)
    XCTAssertEqual(asked[0].width, 32, accuracy: 0.6)

    let changed = try image(64, 64) { _, _ in 250 }
    asked = []
    XCTAssertThrowsError(try LiveClickAt.recheck(frozen: frozen, geometry: g, point: point, view: 5,
      capture: { asked.append($0); return changed }, pause: { pauses.append($0) })) {
      XCTAssertEqual(($0 as? Refusal)?.code, "content_changed")
    }
    XCTAssertEqual(asked.count, 2); XCTAssertEqual(pauses, [LiveClickAt.retryDelay])
  }

  func testAFlickerThatSettlesPassesOnTheRetry() throws {
    let (frozen, g, point) = try fixture()
    let flash = try image(64, 64) { _, _ in 255 }
    var calls = 0
    try LiveClickAt.recheck(frozen: frozen, geometry: g, point: point, view: 5, capture: { r in
      calls += 1
      if calls == 1 { return flash }
      return frozen.cropping(to: CGRect(x: (r.minX - 10) * 2, y: (r.minY - 20) * 2, width: r.width * 2, height: r.height * 2))
    }, pause: { _ in })
    XCTAssertEqual(calls, 2)
  }

  func testNoCaptureIsUnavailableNotChanged() throws {
    let (frozen, g, point) = try fixture()
    XCTAssertThrowsError(try LiveClickAt.recheck(frozen: frozen, geometry: g, point: point, view: 5, capture: { _ in nil },
      pause: { _ in })) { XCTAssertEqual(($0 as? Refusal)?.code, "capture_unavailable") }
  }

  func testSmallNoiseIsUnderTheThresholdAndABrightSwapIsOver() throws {
    let a = try image(64, 64) { x, y in UInt8(100 + (x * 7 + y * 3) % 5) }
    let noisy = try image(64, 64) { x, y in UInt8(100 + (x * 3 + y * 7) % 5 + 2) }
    XCTAssertLessThan(try XCTUnwrap(LiveClickAt.meanDifference(a, noisy)), LiveClickAt.threshold)
    let hover = try image(64, 64) { x, y in UInt8(100 + (x * 7 + y * 3) % 5 + 12) }
    XCTAssertLessThan(try XCTUnwrap(LiveClickAt.meanDifference(a, hover)), LiveClickAt.threshold)
    let swapped = try image(64, 64) { x, _ in x < 32 ? 30 : 220 }
    XCTAssertGreaterThan(try XCTUnwrap(LiveClickAt.meanDifference(a, swapped)), LiveClickAt.threshold)
  }

  func testPseudoRefNamesThePixel() { XCTAssertEqual(LiveClickAt.pseudoRef([12, 34]), "@12,34") }

  // MARK: policy carries the pixel
  func testPolicyCarriesThePixelForEveryPixelVerb() throws {
    let session = String(repeating: "ab", count: 32)
    let b = LiveBinding(owner: .driverSession(session: session), planningGeneration: 7, intentRevision: 3, view: 21,
      actionID: String(format: "%032x", 1))
    let st = LiveHelperState(session: session, generation: 7, intent: 3, latestView: 21, fenceOpen: true, takeover: false)
    func admit(_ json: String, value: String? = nil) throws -> LiveDecision {
      LivePolicy.check(level: .supervised, binding: b, state: st, proposal: try LiveProposal.decode(Data(json.utf8)), value: value,
        ledger: LiveActionLedger())
    }
    XCTAssertEqual(try admit(#"{"verb":"click","view":21,"at":[5,6]}"#), .allow(.clickAt([5, 6])))
    XCTAssertEqual(try admit(#"{"verb":"scroll","view":21,"at":[5,6],"direction":"up","steps":2}"#),
      .allow(.scrollAt([5, 6], direction: "up", steps: 2)))
    XCTAssertEqual(try admit(#"{"verb":"type_text","view":21,"at":[5,6],"value":"v1"}"#, value: "hi"), .allow(.typeTextAt([5, 6], text: "hi")))
    XCTAssertEqual(try admit(#"{"verb":"type_text","view":21,"at":[5,6],"value":"v1"}"#), .refuse("needs_value"))
    XCTAssertEqual(try admit(#"{"verb":"click","view":21,"at":[5,6]}"#, value: "x"), .refuse("unexpected_value"))
  }
}
