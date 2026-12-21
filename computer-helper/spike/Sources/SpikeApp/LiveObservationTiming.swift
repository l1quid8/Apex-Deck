#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation

/// Diagnostic ages at the end of projection. Never used for input approval.
/// Only the local OCR stream supplies a WindowServer display timestamp.
struct LiveObservationTiming {
  struct Frame: Equatable {
    let generation, continuity, sample: UInt64
    let displayed: TimeInterval
  }
  enum Input {
    case window(request: TimeInterval, completion: TimeInterval)
    case ocr(Frame)
  }

  private var previous: (view: UInt64, frame: Frame)?
  private var last: (view: UInt64, fields: [String: Any])?

  func fields(for view: UInt64) -> [String: Any]? { last?.view == view ? last?.fields : nil }

  mutating func record(_ input: Input?, view: UInt64, hasImage: Bool, withheld: Bool,
    projectedOCR: Bool = false, now: TimeInterval) {
    let prior = previous
    previous = nil
    last = nil
    guard !withheld, view > 0, let input else { return }
    func age(_ instant: TimeInterval) -> Int? {
      let elapsed = now - instant
      guard instant.isFinite, instant >= 0, elapsed.isFinite, (0...600).contains(elapsed) else { return nil }
      return Int(elapsed * 1_000)
    }
    switch input {
    case .window(let request, let completion):
      guard hasImage, request <= completion, let started = age(request), let finished = age(completion) else { return }
      last = (view, ["source":"one_shot", "view":view, "request_age_ms":started, "completion_age_ms":finished])
    case .ocr(let frame):
      guard projectedOCR, !hasImage, frame.sample > 0, let displayed = age(frame.displayed) else { return }
      let reused = prior?.view == view - 1 && prior?.frame == frame
      previous = (view, frame)
      last = (view, ["source":"stream_ocr", "view":view, "display_age_ms":displayed, "reused":reused])
    }
  }
}
#endif
