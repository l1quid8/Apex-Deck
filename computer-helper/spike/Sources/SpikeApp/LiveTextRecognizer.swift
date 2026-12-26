#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import CoreGraphics
import CoreVideo
import Foundation
import Vision

/// One recognized line. `box` is Vision's normalized rect (0...1, origin bottom-left) of the WHOLE image,
/// even when a `region` was given.
struct RecognizedLine: Equatable {
  let text: String
  let box: CGRect
  let confidence: Float
}

enum RecognizeError: Error, Equatable { case timedOut, failed }

/// The words of the last picture read, for the next look at that same picture: the check right before an act comes a
/// second or two after the look it was chosen from. Any repaint, a moved or resized window, another capture or
/// `lifetime` ends them. A click on one is still checked against a picture taken then (`recheck`).
struct LiveWordsSeen<Stamp: Equatable> {
  static var lifetime: Double { 10 }
  private var last: (stamp: Stamp, frame: CGRect, at: Double, lines: [RecognizedLine])?

  /// `stamp` is from before the picture was taken, so a repaint during the reading already ends them.
  mutating func keep(_ lines: [RecognizedLine], stamp: Stamp?, frame: CGRect, at now: Double) {
    last = stamp.map { ($0, frame, now, lines) }
  }
  func lines(stamp: Stamp?, frame: CGRect, at now: Double) -> [RecognizedLine]? {
    guard let last, let stamp, last.stamp == stamp, last.frame == frame, (0...Self.lifetime).contains(now - last.at) else { return nil }
    return last.lines
  }
}

enum LiveTextRecognizer {
  /// Minimum text height as a fraction of image height. 0.008 = ~9 px on a 1080 px tall image,
  /// ~17 px on 2160. UI text (13 pt at 2x = 26 px glyph, cap height ~19 px) is well above it, while
  /// it skips sub-pixel noise and hairline artifacts that only cost time.
  static let minimumTextHeight: Float = 0.008

  private static let queue = DispatchQueue(label: "dev.apexdeck.driver.text", qos: .userInitiated, attributes: .concurrent)

  /// Result slot shared with the worker block. Only ever touched under the lock; the worker keeps it
  /// alive, so a late completion after a timeout writes to live memory and is simply ignored.
  private final class Slot: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Result<[RecognizedLine], RecognizeError>?
    func set(_ v: Result<[RecognizedLine], RecognizeError>) { lock.lock(); value = v; lock.unlock() }
    func get() -> Result<[RecognizedLine], RecognizeError>? { lock.lock(); defer { lock.unlock() }; return value }
  }

  static func recognize(_ buffer: CVPixelBuffer, region: CGRect? = nil, budget: Double, minConfidence: Float = 0.5)
    -> Result<[RecognizedLine], RecognizeError>
  {
    run(region: region, budget: budget, minConfidence: minConfidence) { VNImageRequestHandler(cvPixelBuffer: buffer, options: [:]) }
  }

  static func recognize(_ image: CGImage, region: CGRect? = nil, budget: Double, minConfidence: Float = 0.5)
    -> Result<[RecognizedLine], RecognizeError>
  {
    run(region: region, budget: budget, minConfidence: minConfidence) { VNImageRequestHandler(cgImage: image, options: [:]) }
  }

  /// One reading, started now. The answer waits for it, within the budget counted from here, and keeps only the lines
  /// that need no confirming.
  static func start(_ image: CGImage, budget: Double, minConfidence: Float = 0.5) -> () -> Result<[RecognizedLine], RecognizeError> {
    let finish = begin(region: nil, deadline: .now() + max(budget, 0), correct: false) { VNImageRequestHandler(cgImage: image, options: [:]) }
    return { finish().map { $0.filter { $0.confidence >= minConfidence } } }
  }

  private static func run(
    region: CGRect?, budget: Double, minConfidence: Float,
    makeHandler: @escaping () -> VNImageRequestHandler
  ) -> Result<[RecognizedLine], RecognizeError> {
    read(budget: budget, minConfidence: minConfidence) { correct, deadline in
      scan(region: region, deadline: deadline, correct: correct, makeHandler: makeHandler)
    }
  }

  static func read(budget: Double, minConfidence: Float,
    scan: (Bool, DispatchTime) -> Result<[RecognizedLine], RecognizeError>
  ) -> Result<[RecognizedLine], RecognizeError> {
    let deadline = DispatchTime.now() + max(budget, 0)
    let first = scan(false, deadline)
    guard case .success(let raw) = first, !raw.allSatisfy({ $0.confidence >= minConfidence }) else { return first }

    // A second reading is optional and shares the same frame and time budget. Do not lose
    // any confident verbatim readings if confirmation is slow or unavailable.
    let second = scan(true, deadline)
    return .success(confirmed(raw, by: (try? second.get()) ?? [], minConfidence: minConfidence))
  }

  /// Never publish a correction. Require a unique, high-confidence match for the original
  /// text in the same place, allowing only minor differences in Vision's bounding boxes.
  static func confirmed(_ raw: [RecognizedLine], by evidence: [RecognizedLine], minConfidence: Float) -> [RecognizedLine] {
    func samePlace(_ a: CGRect, _ b: CGRect) -> Bool {
      let overlap = a.intersection(b)
      guard !overlap.isEmpty else { return false }
      let shared = overlap.width * overlap.height
      return shared >= 0.85 * (a.width * a.height + b.width * b.height - shared)
    }
    return raw.compactMap { line in
      if line.confidence >= minConfidence { return line }
      guard !evidence.isEmpty, !line.box.isEmpty else { return nil }
      var match: RecognizedLine?
      for candidate in evidence where samePlace(candidate.box, line.box) {
        guard match == nil, candidate.confidence >= minConfidence,
              candidate.text.utf8.elementsEqual(line.text.utf8) else { return nil }
        match = candidate
      }
      guard let match, raw.lazy.filter({ samePlace($0.box, match.box) }).prefix(2).count == 1 else { return nil }
      return RecognizedLine(text: line.text, box: line.box, confidence: match.confidence)
    }
  }

  private static func scan(
    region: CGRect?, deadline: DispatchTime, correct: Bool,
    makeHandler: @escaping () -> VNImageRequestHandler
  ) -> Result<[RecognizedLine], RecognizeError> {
    begin(region: region, deadline: deadline, correct: correct, makeHandler: makeHandler)()
  }

  private static func begin(
    region: CGRect?, deadline: DispatchTime, correct: Bool,
    makeHandler: @escaping () -> VNImageRequestHandler
  ) -> () -> Result<[RecognizedLine], RecognizeError> {
    guard DispatchTime.now() < deadline else { return { .failure(.timedOut) } }
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.usesLanguageCorrection = correct
    request.automaticallyDetectsLanguage = true
    request.minimumTextHeight = minimumTextHeight
    var roi: CGRect?
    if let region {
      let clipped = region.intersection(CGRect(x: 0, y: 0, width: 1, height: 1))
      if clipped.isNull || clipped.width <= 0 || clipped.height <= 0 { return { .success([]) } }
      request.regionOfInterest = clipped
      roi = clipped
    }
    let slot = Slot()
    let done = DispatchSemaphore(value: 0)
    queue.async {
      let handler = makeHandler()
      do {
        try handler.perform([request])
        let lines: [RecognizedLine] = (request.results ?? []).compactMap { obs in
          guard let top = obs.topCandidates(1).first else { return nil }
          return RecognizedLine(text: top.string, box: wholeImageBox(obs.boundingBox, roi: roi), confidence: top.confidence)
        }
        slot.set(.success(lines))
      } catch {
        slot.set(.failure(.failed))
      }
      done.signal()
    }
    return {
      if done.wait(timeout: deadline) == .timedOut {
        request.cancel()
        return .failure(.timedOut)
      }
      done.signal()
      return slot.get() ?? .failure(.failed)
    }
  }

  /// Vision returns boundingBox relative to the region of interest (verified by test); map back to the whole image.
  /// The first recognition in a process loads Vision's models (once measured at over 10 s). A session
  /// starts this off its own queue so its first observation is not the one that pays for it.
  static func warmUp() {
    warm.sync {
      guard !warmed else { return }
      warmed = true
      DispatchQueue.global(qos: .utility).async {
        guard let context = CGContext(data: nil, width: 64, height: 16, bitsPerComponent: 8, bytesPerRow: 0,
          space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue), let image = context.makeImage()
        else { return }
        _ = recognize(image, budget: 30)
      }
    }
  }
  private static let warm = DispatchQueue(label: "dev.apexdeck.driver.text-warm")
  private static var warmed = false

  static func wholeImageBox(_ b: CGRect, roi: CGRect?) -> CGRect {
    guard let roi else { return b }
    return CGRect(x: roi.minX + b.minX * roi.width, y: roi.minY + b.minY * roi.height,
                  width: b.width * roi.width, height: b.height * roi.height)
  }
}
#endif
