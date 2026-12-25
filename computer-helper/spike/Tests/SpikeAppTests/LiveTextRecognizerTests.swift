#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import CoreGraphics
import CoreText
import CoreVideo
import Vision
import XCTest
@testable import SpikeApp

private let titles = [
  "Lofi hip hop radio - beats to relax/study to",
  "Miles Davis - Kind of Blue (Full Album)",
  "AC/DC - Back In Black",
  "Café Crème • Live in Paris",
  "東京 ナイト ドライブ",
  "How to Build a Treehouse Step by Step",
  "Top 10 Goals of the Season 2024",
  "Relaxing Piano Music for Sleeping",
  "Python Tutorial for Beginners",
  "Daily Vlog: A Day in Tokyo",
  "Interstellar Official Trailer",
  "Weekly News Roundup - December 18",
]

/// Line i (0 = top) has its baseline at y = 90 + i*85 (top-down px at 1080p) scaled by `scale`.
private func lineCenterNormY(_ i: Int) -> CGFloat { 1 - (CGFloat(90 + i * 85) - 8) / 1080 }

private func render(scale: CGFloat = 1, dark: Bool = false) -> CGImage {
  let w = Int(1920 * scale), h = Int(1080 * scale)
  let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                      space: CGColorSpaceCreateDeviceRGB(),
                      bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
  let bg: CGColor = dark ? CGColor(red: 0x18/255, green: 0x18/255, blue: 0x18/255, alpha: 1) : CGColor(gray: 1, alpha: 1)
  let fg: CGColor = dark ? CGColor(gray: 0.95, alpha: 1) : CGColor(gray: 0, alpha: 1)
  ctx.setFillColor(bg); ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
  ctx.scaleBy(x: scale, y: scale)
  let font = CTFontCreateWithName("Helvetica Neue" as CFString, 28, nil)
  for (i, t) in titles.enumerated() {
    let attrs: [NSAttributedString.Key: Any] = [
      NSAttributedString.Key(kCTFontAttributeName as String): font,
      NSAttributedString.Key(kCTForegroundColorAttributeName as String): fg,
    ]
    let line = CTLineCreateWithAttributedString(NSAttributedString(string: t, attributes: attrs))
    ctx.textPosition = CGPoint(x: 100, y: 1080 - CGFloat(90 + i * 85))
    CTLineDraw(line, ctx)
  }
  return ctx.makeImage()!
}

private func pixelBuffer(from image: CGImage) -> CVPixelBuffer {
  var pb: CVPixelBuffer?
  CVPixelBufferCreate(nil, image.width, image.height, kCVPixelFormatType_32BGRA, nil, &pb)
  let buf = pb!
  CVPixelBufferLockBaseAddress(buf, [])
  let ctx = CGContext(data: CVPixelBufferGetBaseAddress(buf), width: image.width, height: image.height, bitsPerComponent: 8,
                      bytesPerRow: CVPixelBufferGetBytesPerRow(buf), space: CGColorSpaceCreateDeviceRGB(),
                      bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
  ctx.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
  CVPixelBufferUnlockBaseAddress(buf, [])
  return buf
}

func editDistance(_ a: String, _ b: String) -> Int {
  let a = Array(a), b = Array(b)
  var d = Array(0...b.count)
  for i in 1...max(a.count, 1) where !a.isEmpty {
    var prev = d[0]; d[0] = i
    for j in 1...max(b.count, 1) where !b.isEmpty {
      let tmp = d[j]
      d[j] = min(d[j] + 1, d[j-1] + 1, prev + (a[i-1] == b[j-1] ? 0 : 1))
      prev = tmp
    }
  }
  return d[b.count]
}

func unwrap(_ r: Result<[RecognizedLine], RecognizeError>, file: StaticString = #filePath, line: UInt = #line) -> [RecognizedLine] {
  switch r {
  case .success(let l): return l
  case .failure(let e): XCTFail("recognize failed: \(e)", file: file, line: line); return []
  }
}

final class LiveTextRecognizerTests: XCTestCase {
  func testWordsStandOnlyForTheSamePicture() {
    let frame = CGRect(x: 10, y: 20, width: 800, height: 600)
    let line = RecognizedLine(text: "Report", box: CGRect(x: 0.1, y: 0.1, width: 0.2, height: 0.05), confidence: 1)
    var words = LiveWordsSeen<Int>()
    XCTAssertNil(words.lines(stamp: 1, frame: frame, at: 0), "nothing read yet")
    words.keep([line], stamp: 1, frame: frame, at: 100)
    XCTAssertEqual(words.lines(stamp: 1, frame: frame, at: 102), [line])
    XCTAssertNil(words.lines(stamp: 2, frame: frame, at: 102), "it repainted")
    XCTAssertNil(words.lines(stamp: nil, frame: frame, at: 102), "the capture was lost")
    XCTAssertNil(words.lines(stamp: 1, frame: frame.offsetBy(dx: 1, dy: 0), at: 102), "the window moved")
    XCTAssertNil(words.lines(stamp: 1, frame: frame, at: 111), "too long ago")
    words.keep([line], stamp: nil, frame: frame, at: 103)
    XCTAssertNil(words.lines(stamp: 1, frame: frame, at: 104), "a picture nothing vouches for is never remembered")
  }

  func testOnlyAnUnchangedReadingAtTheSameLocationCanConfirmWeakText() {
    let box = CGRect(x: 0.1, y: 0.6, width: 0.2, height: 0.1)
    let weak = RecognizedLine(text: "Q7-19", box: box, confidence: 0.3)
    let strong = RecognizedLine(text: "Original", box: box.offsetBy(dx: 0, dy: -0.3), confidence: 0.7)
    let match = RecognizedLine(text: weak.text, box: box.offsetBy(dx: 0.001, dy: 0), confidence: 0.9)
    func result(_ evidence: [RecognizedLine]) -> [RecognizedLine] {
      LiveTextRecognizer.confirmed([weak, strong], by: evidence, minConfidence: 0.5)
    }
    XCTAssertEqual(result([match]), [RecognizedLine(text: weak.text, box: box, confidence: 0.9), strong])
    XCTAssertEqual(result([]), [strong])
    XCTAssertEqual(result([weak]), [strong])
    XCTAssertEqual(result([RecognizedLine(text: "Q7-I9", box: box, confidence: 1)]), [strong])
    XCTAssertEqual(result([RecognizedLine(text: "Q7- 19", box: box, confidence: 1)]), [strong])
    XCTAssertEqual(result([RecognizedLine(text: weak.text, box: box.offsetBy(dx: 0, dy: 0.045), confidence: 1)]), [strong])
    XCTAssertEqual(result([match, match]), [strong])
    XCTAssertEqual(result([match, RecognizedLine(text: "Other", box: box, confidence: 1)]), [strong])
    XCTAssertEqual(result([RecognizedLine(text: "Replacement", box: strong.box, confidence: 1)]), [strong])
    XCTAssertEqual(LiveTextRecognizer.confirmed([weak, weak], by: [match], minConfidence: 0.5), [])
  }

  func testConfirmationSharesTheDeadlineAndCannotDiscardStrongReadings() {
    let box = CGRect(x: 0.2, y: 0.2, width: 0.3, height: 0.1)
    let strong = RecognizedLine(text: "Primary", box: box, confidence: 0.6)
    let weak = RecognizedLine(text: "Secondary", box: box.offsetBy(dx: 0, dy: 0.3), confidence: 0.4)
    var deadlines: [DispatchTime] = []
    let result = LiveTextRecognizer.read(budget: 0.7, minConfidence: 0.5) { correct, deadline in
      deadlines.append(deadline)
      return correct ? .failure(.timedOut) : .success([strong, weak])
    }
    XCTAssertEqual(result, .success([strong]))
    XCTAssertEqual(deadlines.count, 2)
    XCTAssertEqual(deadlines.first, deadlines.last)
    let confident = LiveTextRecognizer.read(budget: 0.7, minConfidence: 0.5) { correct, _ in
      XCTAssertFalse(correct)
      return .success([strong])
    }
    XCTAssertEqual(confident, .success([strong]))
  }

  override class func setUp() {
    // First Vision call loads models (observed 10-20 s cold once). Warm up with a generous budget.
    let t = Date(); _ = LiveTextRecognizer.recognize(render(), budget: 120)
    print("COLD first call: \(Int(Date().timeIntervalSince(t) * 1000)) ms")
  }
  func checkAll(_ lines: [RecognizedLine], label: String) {
    for (i, t) in titles.enumerated() {
      let best = lines.min { editDistance($0.text, t) < editDistance($1.text, t) }
      let strip: (String) -> String = { $0.filter { !$0.isWhitespace } }
      let dist = best.map { editDistance(i == 4 ? strip($0.text) : $0.text, i == 4 ? strip(t) : t) } ?? 99
      let cjk = i == 4
      if dist != 0 { print("[\(label)] line \(i) '\(t)' -> got '\(best?.text ?? "nil")' dist \(dist)") }
      XCTAssertLessThanOrEqual(dist, cjk ? 1 : 0, "\(label) line \(i)")
      if let b = best?.box {
        XCTAssertEqual(b.midY, lineCenterNormY(i), accuracy: 0.02, "\(label) line \(i) y")
        XCTAssertGreaterThan(b.minX, 0.04); XCTAssertLessThan(b.minX, 0.07)
      }
    }
  }

  func testWholeImageLightAndDark() {
    for dark in [false, true] {
      let lines = unwrap(LiveTextRecognizer.recognize(render(dark: dark), budget: 10))
      print("[\(dark ? "dark" : "light")] \(lines.count) lines")
      checkAll(lines, label: dark ? "dark" : "light")
    }
  }

  func testRegionBoxIsWholeImage() {
    let img = render()
    let whole = unwrap(LiveTextRecognizer.recognize(img, budget: 10))
    let target = titles[2]
    guard let ref = whole.first(where: { $0.text == target }) else { return XCTFail("no ref") }
    // margin clips part of neighbours (line pitch is 85/1080 = 0.079; margin 0.05 vertical)
    let region = CGRect(x: 0.03, y: ref.box.minY - 0.05, width: 0.5, height: ref.box.height + 0.1)
    let r = unwrap(LiveTextRecognizer.recognize(img, region: region, budget: 10))
    guard let got = r.first(where: { $0.text == target }) else { return XCTFail("title not found in ROI: \(r.map(\.text))") }
    print("ROI lines: \(r.map(\.text))")
    print("whole box \(ref.box)\nROI box (remapped) \(got.box)")
    for (a, b) in [(got.box.minX, ref.box.minX), (got.box.minY, ref.box.minY), (got.box.width, ref.box.width), (got.box.height, ref.box.height)] {
      XCTAssertEqual(a, b, accuracy: 0.01)
    }
    // Raw Vision behaviour, no remap:
    let req = VNRecognizeTextRequest(); req.recognitionLevel = .accurate; req.regionOfInterest = region
    try? VNImageRequestHandler(cgImage: img, options: [:]).perform([req])
    let raw = req.results?.first { $0.topCandidates(1).first?.string == target }?.boundingBox
    print("RAW Vision box with ROI \(region): \(String(describing: raw))")
    if let raw { XCTAssertNotEqual(raw.minY, ref.box.minY, accuracy: 0.01, "raw is ROI-relative") }
  }

  func testPixelBufferMatchesCGImage() {
    let img = render()
    let a = unwrap(LiveTextRecognizer.recognize(img, budget: 10)).map(\.text).sorted()
    let b = unwrap(LiveTextRecognizer.recognize(pixelBuffer(from: img), budget: 10)).map(\.text).sorted()
    XCTAssertEqual(a, b)
    XCTAssertGreaterThanOrEqual(b.count, 12)
  }

  func testTimeout() {
    let img = render(scale: 2)
    _ = LiveTextRecognizer.recognize(img, budget: 10) // warm up models
    let t0 = Date()
    let r = LiveTextRecognizer.recognize(img, budget: 0.001)
    let dt = Date().timeIntervalSince(t0)
    print("timeout call wall \(Int(dt * 1000)) ms")
    XCTAssertEqual(r, .failure(.timedOut))
    XCTAssertLessThan(dt, 0.2)
    let again = unwrap(LiveTextRecognizer.recognize(render(), budget: 10))
    XCTAssertGreaterThanOrEqual(again.count, 12)
  }

  func testTiming() {
    func median(_ f: () -> Void) -> Double {
      var xs: [Double] = []
      for _ in 0..<3 { let t = Date(); f(); xs.append(Date().timeIntervalSince(t) * 1000) }
      return xs.sorted()[1]
    }
    let i1 = render(), i2 = render(scale: 2)
    _ = LiveTextRecognizer.recognize(i1, budget: 10) // warm-up (not counted)
    let w1 = median { _ = LiveTextRecognizer.recognize(i1, budget: 10) }
    let w2 = median { _ = LiveTextRecognizer.recognize(i2, budget: 10) }
    let region = CGRect(x: 0.03, y: lineCenterNormY(2) - 0.04, width: 0.5, height: 0.08)
    let roi = median { _ = LiveTextRecognizer.recognize(i1, region: region, budget: 10) }
    print("TIMING median ms: whole1080=\(Int(w1)) whole2160=\(Int(w2)) roi1line=\(Int(roi))")
    XCTAssertLessThan(w2, 3000); XCTAssertLessThan(roi, 500)
  }
}
#endif
