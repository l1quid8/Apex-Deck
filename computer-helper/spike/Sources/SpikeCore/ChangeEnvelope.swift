import Foundation

extension ChangeEvidence {
  /// One greyscale thumbnail and the (monotonic) clock reading at which it was captured.
  public struct Frame: Equatable {
    public let time: Double
    public let pixels: [UInt8]
    public init(time: Double, pixels: [UInt8]) { self.time = time; self.pixels = pixels }
  }

  /// A per-pixel range over the recent stream frames. A blinking caret, spinner or clock only ever
  /// moves a pixel between values it already had, so "outside its own min/max" is not blink.
  /// Two one-shot thumbnails 0.12 s apart (`ambientMask`) can both land in the same blink phase;
  /// a 1.5 s range over stream frames covers whole blink periods, so it cannot.
  ///
  /// Pure value type: folds same-size thumbnails, keeps at most `maxFrames` of them, nothing else.
  public struct Envelope: Equatable {
    /// Frames older than this (relative to the reference time) leave the range ...
    public static let window = 1.5
    /// ... except the newest frame, which stays however old: a stream only delivers a complete frame
    /// when the window repaints, so a static window may hold one old frame and it is still current.
    public static let maxFrames = 16
    /// When more than this share of pixels moves by itself (video, animation, a busy page) the
    /// range is too wide to tell a change from the noise: the check answers "couldn't check".
    public static let maxMovingShare = 0.20

    public private(set) var frames: [Frame] = []
    public init() {}

    public var isEmpty: Bool { frames.isEmpty }
    public var frameCount: Int { frames.count }
    /// Pixels per thumbnail (0 when empty). Thumbnails share one grid, so equal count means equal size.
    public var pixelCount: Int { frames.last?.pixels.count ?? 0 }
    public var newestTime: Double? { frames.last?.time }

    /// Folds one thumbnail. A different size starts over (the window was resized or replaced);
    /// a frame older than the newest one is ignored; at most `maxFrames` are kept.
    public mutating func add(_ pixels: [UInt8], at time: Double) {
      guard !pixels.isEmpty, time.isFinite else { return }
      if let last = frames.last {
        if last.pixels.count != pixels.count { frames.removeAll(keepingCapacity: true) }
        else if time < last.time { return }
      }
      frames.append(Frame(time: time, pixels: pixels))
      // Nothing older than the window can matter to a later reference time either.
      frames.removeAll { $0.time < time - Self.window }
      if frames.count > Self.maxFrames { frames.removeFirst(frames.count - Self.maxFrames) }
    }

    /// Frames captured strictly after `time`, oldest first.
    public func frames(after time: Double) -> [Frame] { frames.filter { $0.time > time } }

    /// The range as of `now` (default: the newest frame's time): frames within `window` of it,
    /// plus the newest frame. nil when empty.
    public func reference(now: Double? = nil) -> Reference? {
      guard let newest = frames.last else { return nil }
      let at = now ?? newest.time
      var low = newest.pixels, high = newest.pixels
      for frame in frames.dropLast() where frame.time >= at - Self.window {
        for i in 0..<low.count {
          let v = frame.pixels[i]
          if v < low[i] { low[i] = v }
          if v > high[i] { high[i] = v }
        }
      }
      return Reference(low: low, high: high)
    }

    /// Share of pixels whose range exceeds `moveThreshold`.
    public func movingShare(now: Double? = nil) -> Double { reference(now: now)?.movingShare ?? 0 }

    /// Whether `after` moved outside the range by more than 0.3 % of the pixels. A different size is
    /// a change (as in `pixelsDiffer`); an empty envelope has nothing to compare against, so it is not.
    public func differs(_ after: [UInt8], now: Double? = nil) -> Bool { reference(now: now)?.differs(after) ?? false }

    /// The frozen min/max arrays at one moment; cheap to ask repeatedly.
    public struct Reference: Equatable {
      public let low: [UInt8]
      public let high: [UInt8]
      public var movingShare: Double {
        guard !low.isEmpty else { return 0 }
        var moving = 0
        for i in 0..<low.count where Int(high[i]) - Int(low[i]) > ChangeEvidence.moveThreshold { moving += 1 }
        return Double(moving) / Double(low.count)
      }
      /// Too much moves on its own to judge a change.
      public var tooBusy: Bool { movingShare > Envelope.maxMovingShare }
      public var pixelCount: Int { low.count }
      public func differs(_ after: [UInt8]) -> Bool {
        guard after.count == low.count, !after.isEmpty else { return true }
        var moved = 0
        for i in 0..<after.count {
          let v = Int(after[i])
          if v < Int(low[i]) - ChangeEvidence.moveThreshold || v > Int(high[i]) + ChangeEvidence.moveThreshold { moved += 1 }
        }
        return moved * 1000 > after.count * ChangeEvidence.areaPermille
      }
    }
  }
}
