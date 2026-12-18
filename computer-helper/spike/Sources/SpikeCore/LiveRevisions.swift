import CoreGraphics
import Foundation

/// An independent, downscaled copy of the latest complete frame. Lives in SpikeCore
/// because CoreGraphics is enough; nothing here touches AppKit or ScreenCaptureKit.
public struct FrozenSample {
  public let image: CGImage
  public let windowFrame: CGRect
  public let scale: CGFloat
  public let sample: UInt64
  public let scene: UInt64
  public init(image: CGImage, windowFrame: CGRect, scale: CGFloat, sample: UInt64, scene: UInt64) {
    self.image = image; self.windowFrame = windowFrame; self.scale = scale
    self.sample = sample; self.scene = scene
  }
}

/// Pure bookkeeping for the live capture: which frame is current (`sample`), whether
/// the scene changed under it (`scene`), and whether the picture is trustworthy.
/// Time is always passed in so tests need no clock. A timestamp only moves when a
/// new *complete* frame arrives; an idle report never refreshes it.
public struct LiveRevisions {
  public enum SceneReason: String { case identity, geometry, permission, focus, axStructure }
  public enum State: String { case starting, live, idle, failed, hidden }
  public struct Snapshot: Equatable {
    public let sample: UInt64
    public let scene: UInt64
    public let state: State
    public let lastCompleteFrameAt: TimeInterval?
  }

  /// No complete frame for longer than this while the window is visible ⇒ failed.
  public static let failureAfter: TimeInterval = 2
  /// Consecutive unchanged complete frames before the picture counts as idle.
  public static let idleAfterIdenticalFrames = 3

  private var sample: UInt64 = 0
  private var scene: UInt64 = 0
  private var started: TimeInterval
  private var lastComplete: TimeInterval?
  private var lastIdleNote: TimeInterval?
  private var identicalRun = 0
  private var visible = true

  public init(startedAt: TimeInterval) { started = startedAt }

  /// One complete frame. `changed` is false when the capture reports no dirty area.
  public mutating func noteFrame(at now: TimeInterval, changed: Bool) {
    sample &+= 1
    lastComplete = now
    identicalRun = changed ? 0 : identicalRun + 1
  }

  /// The capture says nothing changed and sent no buffer. Keeps `idle` honest,
  /// but is not a frame: `lastCompleteFrameAt` and `sample` do not move.
  public mutating func noteIdleReport(at now: TimeInterval) { lastIdleNote = now }

  public mutating func noteScene(_ reason: SceneReason) {
    scene &+= 1
    // A scene change makes earlier "identical" evidence meaningless.
    identicalRun = 0
  }

  /// Minimized or off-screen. A hidden window is neither idle nor failed.
  public mutating func setVisible(_ value: Bool) { visible = value }

  public func snapshot(at now: TimeInterval) -> Snapshot {
    Snapshot(sample: sample, scene: scene, state: state(at: now), lastCompleteFrameAt: lastComplete)
  }

  private func state(at now: TimeInterval) -> State {
    if !visible { return .hidden }
    guard let last = lastComplete else {
      if let idle = lastIdleNote, now - idle <= Self.failureAfter { return .idle }
      return now - started > Self.failureAfter ? .failed : .starting
    }
    if now - last <= Self.failureAfter {
      return identicalRun >= Self.idleAfterIdenticalFrames ? .idle : .live
    }
    // The stream stopped sending frames. Only an explicit recent idle report excuses that.
    if let idle = lastIdleNote, idle >= last, now - idle <= Self.failureAfter { return .idle }
    return .failed
  }

  /// Largest size with long edge ≤ `maxEdge`, never upscaled, at least 1×1. Nil for bad input.
  public static func fit(width: Int, height: Int, maxEdge: Int = 1280) -> (width: Int, height: Int)? {
    guard width > 0, height > 0, maxEdge > 0 else { return nil }
    let longEdge = max(width, height)
    guard longEdge > maxEdge else { return (width, height) }
    let factor = Double(maxEdge) / Double(longEdge)
    return (max(1, Int((Double(width) * factor).rounded(.down))), max(1, Int((Double(height) * factor).rounded(.down))))
  }

  /// Redraws into a fresh bitmap so the result shares no memory with the capture buffer.
  public static func downscaledCopy(_ image: CGImage, maxEdge: Int = 1280) -> CGImage? {
    guard let size = fit(width: image.width, height: image.height, maxEdge: maxEdge),
      let context = CGContext(data: nil, width: size.width, height: size.height, bitsPerComponent: 8,
        bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
        bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return nil }
    context.interpolationQuality = .high
    context.draw(image, in: CGRect(x: 0, y: 0, width: size.width, height: size.height))
    return context.makeImage()
  }
}
