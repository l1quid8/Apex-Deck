#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import CoreImage
import CoreMedia
import ScreenCaptureKit
import SpikeCore

/// Single-window SCStream for the bound Live target. Keeps exactly one "latest complete
/// frame" slot; a newer frame releases the older buffer at once. No display capture,
/// no audio, no cursor, no files. Bookkeeping lives in `LiveRevisions` (pure, tested).
final class LiveCapture: NSObject, SCStreamOutput, SCStreamDelegate {
  private let windowID: CGWindowID
  private let expectedOwner: pid_t?
  private let documentOnly: Bool
  private let control = DispatchQueue(label:"dev.apexdeck.live-capture.control")
  private let lock = NSLock()
  private let queue = DispatchQueue(label: "dev.apexdeck.live-capture")
  private var revs = LiveRevisions(startedAt: ProcessInfo.processInfo.systemUptime)
  private var stream: SCStream?
  /// The stream's own window filter, reused for one-shot region captures (the pre-click text re-check).
  private var filter: SCContentFilter?
  private var latest: CVPixelBuffer?
  private var frame: CGRect = .zero
  private var scale: CGFloat = max(1, min(3, NSScreen.main?.backingScaleFactor ?? 2))
  private var stopped = false
  private var watchdog: DispatchSourceTimer?
  private var geometry: StreamGeometry?
  private var invalidatedAt = 0.0
  private let ciContext = CIContext(options: [.cacheIntermediates: false])
  /// Recent small greyscale frames on the one-shot thumbnail grid (bounded: `Envelope.maxFrames`).
  private var envelope = ChangeEvidence.Envelope()
  /// Counts material repaints of the bound window. The Host discards a planner answer that was
  /// decided on an older picture, so this is only ever read through the notice below.
  private var frameRevision: UInt64 = 0
  private var continuityRevision: UInt64 = 0
  /// Which binding this capture is. A new capture restarts `frameRevision` at zero, so the Host
  /// would ignore every low revision of a new window after a high one (review of 805f34df). A
  /// notice therefore carries its generation, and a new binding's capture starts one on.
  private let generation: UInt64
  private var decisionFrames = DecisionFrames()
  /// Called on the capture queue with each new revision. Coalesced: one call per frame that moved.
  var onFrameChange: (@Sendable (UInt64, UInt64) -> Void)?

  init(windowID: CGWindowID, generation: UInt64 = 0, expectedOwner: pid_t? = nil, documentOnly: Bool = false) {
    self.windowID = windowID
    self.generation = generation
    self.expectedOwner = expectedOwner
    self.documentOnly = documentOnly
  }

  /// Identical thumbnails can represent different positions or scales, even after a resize.
  private struct StreamGeometry: Equatable {
    let width, height: Int
    let scale, contentScale: Double?
    var rects: [SCStreamFrameInfo: CGRect] = [:]

    init?(_ pixels: CVPixelBuffer, _ info: [SCStreamFrameInfo: Any]) {
      width = CVPixelBufferGetWidth(pixels)
      height = CVPixelBufferGetHeight(pixels)
      scale = (info[.scaleFactor] as? NSNumber)?.doubleValue
      contentScale = (info[.contentScale] as? NSNumber)?.doubleValue
      guard info[.scaleFactor] == nil || scale.map({ (1...4).contains($0) }) == true,
        info[.contentScale] == nil || contentScale.map({ $0.isFinite && $0 > 0 }) == true else { return nil }
      var keys: [SCStreamFrameInfo] = [.contentRect]
      if #available(macOS 13.1, *) { keys.append(.screenRect) }
      if #available(macOS 14.0, *) { keys.append(.boundingRect) }
      for key in keys {
        guard let raw = info[key] else { continue }
        guard let rect = raw as? CGRect ?? (raw as? NSDictionary).flatMap({ CGRect(dictionaryRepresentation: $0) }),
          rect.origin.x.isFinite, rect.origin.y.isFinite, rect.width.isFinite, rect.height.isFinite else { return nil }
        rects[key] = rect
      }
    }
  }

  /// Planner invalidation only. The action evidence envelope always receives the raw samples.
  struct DecisionFrames {
    private var anchor: [UInt8]?
    private var lastIgnored: [UInt8]?
    /// The last few revisions and when each gave way, newest last: macOS fades a cursor in and out over several.
    private var before: [(frame: [UInt8], at: Double)] = []
    /// A few cells that changed and changed right back, the darkest and the lightest each has been, and when they last
    /// changed: a text cursor. Anything between those is not news, because a cursor fades and rarely shows the same shade
    /// twice. Going past them is, once; anything else that moves, or a pause in the blinking, ends it.
    private var blink: (shown: [Int: ClosedRange<UInt8>], at: Double)?
    /// A cursor covers a few of the thumbnail's 6,144 cells and blinks about once a second.
    private static let blinkCells = 12, blinkPause = 1.5

    mutating func advance(_ frame: [UInt8]?, at now: Double = .infinity) -> Bool {
      guard let frame, !frame.isEmpty else {
        self = DecisionFrames()
        return true
      }
      if let blink, let anchor, anchor.count == frame.count {
        var still = frame, blinked = false
        var unseen = [Int]()
        for (i, shades) in blink.shown where still[i] != anchor[i] {
          let past = max(Int(shades.lowerBound) - Int(frame[i]), Int(frame[i]) - Int(shades.upperBound))
          if past > ChangeEvidence.moveThreshold { unseen.append(i) }
          still[i] = anchor[i]; blinked = true
        }
        if now - blink.at > Self.blinkPause { self.blink = nil }
        else if blinked, !Self.moved(anchor, still) {
          self.blink?.at = now
          if unseen.isEmpty { return false }
          for i in unseen { self.blink?.shown[i] = Self.widened(blink.shown[i], by: frame[i]) }
          self.anchor = frame; lastIgnored = nil
          return true
        }
      }
      // Compare with the last revision to catch gradual drift. Also catch a sudden
      // jump between opposite sides of the anchor, even if each was close to it.
      if let anchor, !Self.moved(anchor, frame), lastIgnored.map({ !Self.moved($0, frame) }) ?? true {
        lastIgnored = frame
        return false
      }
      blink = nil
      before.removeAll { now - $0.at > Self.blinkPause || $0.frame.count != frame.count }
      if let anchor, anchor.count == frame.count, now.isFinite {
        before = before.suffix(7) + [(anchor, now)]
        if let back = before.firstIndex(where: { !Self.moved($0.frame, frame) }) {
          let cells = Set(frame.indices.filter { i in before[back...].contains { $0.frame[i] != frame[i] } })
          if cells.count <= Self.blinkCells {
            blink = (Dictionary(uniqueKeysWithValues: cells.map { i in
              (i, before[back...].reduce(frame[i]...frame[i]) { Self.widened($0, by: $1.frame[i]) }) }), now)
          }
        }
      }
      anchor = frame
      lastIgnored = nil
      return true
    }

    private static func widened(_ shades: ClosedRange<UInt8>?, by shade: UInt8) -> ClosedRange<UInt8> {
      guard let shades else { return shade...shade }
      return min(shades.lowerBound, shade)...max(shades.upperBound, shade)
    }

    private static func moved(_ a: [UInt8], _ b: [UInt8]) -> Bool {
      guard a.count == b.count else { return true }
      if a == b { return false }
      // A single high-contrast pixel can be a small control. Lower contrasts
      // count over 0.3% (>4 levels) or 3% (>2 levels) of this thumbnail.
      var moderate = 0, faint = 0
      for i in a.indices {
        let delta = abs(Int(a[i]) - Int(b[i]))
        if delta > ChangeEvidence.moveThreshold { return true }
        if delta > 4 { moderate += 1 }
        if delta > 2 { faint += 1 }
      }
      return moderate * 1000 > a.count * ChangeEvidence.areaPermille || faint * 100 > a.count * 3
    }
  }

  var revisions: LiveRevisions.Snapshot {
    lock.lock(); defer { lock.unlock() }
    return revs.snapshot(at: ProcessInfo.processInfo.systemUptime)
  }

  /// A material repaint need not change native AX state. A lost, expired
  /// or resized stream always retires the previous native observation.
  struct ReadStamp: Equatable {
    let stream: UUID
    let generation, revision, continuity: UInt64
    func sameStream(as next: Self?) -> Bool {
      guard let next else { return false }
      return stream == next.stream && generation == next.generation && continuity == next.continuity
        && revision <= next.revision
    }
  }
  private let streamID = UUID()
  var currentStamp: ReadStamp? {
    lock.lock(); defer { lock.unlock() }
    guard !stopped, latest != nil else { return nil }
    switch revs.snapshot(at: ProcessInfo.processInfo.systemUptime).state {
    case .live, .idle: return ReadStamp(stream:streamID,generation:generation,
      revision:frameRevision,continuity:continuityRevision)
    default: return nil
    }
  }

  var continuity: UInt64? { currentStamp?.continuity }

  private func clearEvidenceLocked() {
    continuityRevision &+= 1
    latest = nil
    geometry = nil
    decisionFrames = DecisionFrames()
    envelope = ChangeEvidence.Envelope()
  }

  /// A queued pre-loss sample cannot repopulate a new scene. The capture generation
  /// and monotonically increasing revision survive until the target is rebound.
  private func invalidateLocked() -> UInt64 {
    clearEvidenceLocked()
    invalidatedAt = ProcessInfo.processInfo.systemUptime
    frameRevision &+= 1
    return frameRevision
  }

  func noteScene(_ reason: LiveRevisions.SceneReason) {
    lock.lock()
    revs.noteScene(reason)
    let notice = !stopped && reason == .geometry && latest != nil ? invalidateLocked() : nil
    lock.unlock()
    if let notice { onFrameChange?(generation, notice) }
  }

  /// The caller owns the AX/CG view of the window; tell us when it moves or hides.
  func noteWindow(frame newFrame: CGRect, visible: Bool) {
    lock.lock()
    let wasVisible = revs.snapshot(at: ProcessInfo.processInfo.systemUptime).state != .hidden
    let changed = wasVisible != visible || (frame != .zero && frame != newFrame)
    frame = newFrame
    revs.setVisible(visible)
    let notice = !stopped && changed && latest != nil ? invalidateLocked() : nil
    lock.unlock()
    if let notice { onFrameChange?(generation, notice) }
  }

  /// Explicit idle reports keep a static picture current. Silence past the existing
  /// failure deadline retires it once, even if the delegate never receives an error.
  func checkSilence(at now: Double) {
    lock.lock()
    guard !stopped, latest != nil else { lock.unlock(); return }
    let notice = revs.snapshot(at: now).state == .failed ? invalidateLocked() : nil
    // An early timer firing must not lose the deadline.
    if notice == nil { watchdog?.schedule(deadline: .now() + 0.05) }
    lock.unlock()
    if let notice { onFrameChange?(generation, notice) }
  }

  /// Start and stop issuance share a serial queue. A platform callback
  /// may still report success after stop, so retire that stream again.
  static func issueStart(current: @escaping () -> Bool, start: (@escaping (Bool) -> Void) -> Void,
    retire: @escaping () -> Void, done: @escaping (Bool) -> Void) {
    guard current() else { done(false); return }
    start { success in
      let accepted = success && current()
      if success && !accepted { retire() }
      done(accepted)
    }
  }

  /// Always reports `capture_unavailable` on any failure so AX-only observation still works.
  func start(_ done: @escaping (Result<Void, Refusal>) -> Void) {
    guard CGPreflightScreenCaptureAccess() else { return done(.failure(Refusal("capture_unavailable"))) }
    SCShareableContent.getExcludingDesktopWindows(true, onScreenWindowsOnly: true) { [self] content, error in
      guard error == nil, let window = content?.windows.first(where: { $0.windowID == windowID }),
        expectedOwner == nil || window.owningApplication?.processID == expectedOwner,
        window.frame.width >= 1, window.frame.height >= 1 else {
        return done(.failure(Refusal("capture_unavailable")))
      }
      let pixelScale = max(1, min(3, NSScreen.main?.backingScaleFactor ?? 2))
      let config = SCStreamConfiguration()
      let size = Self.streamSize(window.frame.size, scale: pixelScale)
      config.width = size.width; config.height = size.height
      config.showsCursor = false
      config.capturesAudio = false
      config.queueDepth = 3
      config.minimumFrameInterval = CMTime(value: 1, timescale: 10)
      if #available(macOS 14.2, *) { config.includeChildWindows = !documentOnly }
      if #available(macOS 14.0, *) { config.ignoreShadowsSingleWindow = true }
      let filter = SCContentFilter(desktopIndependentWindow: window)
      let stream = SCStream(filter: filter, configuration: config, delegate: self)
      lock.lock()
      if stopped || self.stream != nil { lock.unlock(); return done(.failure(Refusal("capture_unavailable"))) }
      frame = window.frame; scale = pixelScale; self.stream = stream; self.filter = filter
      let timer = DispatchSource.makeTimerSource(queue: queue)
      timer.setEventHandler { [weak self] in self?.checkSilence(at: ProcessInfo.processInfo.systemUptime) }
      timer.activate()
      watchdog = timer
      lock.unlock()
      do {
        try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
      } catch { stop(); return done(.failure(Refusal("capture_unavailable"))) }
      control.async { [self] in
        Self.issueStart(current:{ [self] in
          lock.withLock { !stopped && self.stream === stream }
        },start:{ finish in
          stream.startCapture { error in finish(error == nil) }
        },retire:{ stream.stopCapture { _ in } },done:{ [self] accepted in
          if !accepted { stop() }
          done(accepted ? .success(()) : .failure(Refusal("capture_unavailable")))
        })
      }
    }
  }

  func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer, of type: SCStreamOutputType) {
    guard type == .screen else { return }
    guard buffer.isValid,
      let attachments = (CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false)
        as? [[SCStreamFrameInfo: Any]])?.first,
      let raw = attachments[.status] as? Int, let status = SCFrameStatus(rawValue: raw) else {
        return receive(.blank, attachments: [:], pixels: nil)
      }
    receive(status, attachments: attachments, pixels: CMSampleBufferGetImageBuffer(buffer))
  }

  func receive(_ status: SCFrameStatus, attachments: [SCStreamFrameInfo: Any], pixels: CVPixelBuffer?) {
    let now = ProcessInfo.processInfo.systemUptime
    // A queued callback can arrive after input for a picture displayed before it. ScreenCaptureKit
    // reports the WindowServer display instant in mach absolute ticks, on the system uptime clock.
    let displayed = (attachments[.displayTime] as? UInt64).flatMap { ticks -> Double? in
      guard ticks > 0, ticks <= mach_absolute_time() else { return nil }
      return CMClockMakeHostTimeFromSystemUnits(ticks).seconds
    }
    // The downscale for the change envelope runs before the lock is taken: the lock only ever
    // guards short bookkeeping, never image work. Nothing here retains the full frame.
    var small: [UInt8]?
    if status == .complete, displayed != nil, let pixels {
      lock.lock(); let skip = stopped; lock.unlock()
      if skip { return }
      small = thumbnail(of: pixels)
    }
    lock.lock()
    guard !stopped else { lock.unlock(); return }
    var notice: UInt64?
    switch status {
    case .complete:
      guard let pixels, let displayed else {
        notice = invalidateLocked()
        break
      }
      let snap = revs.snapshot(at: now)
      guard snap.state != .hidden, displayed > invalidatedAt, displayed > (snap.lastCompleteFrameAt ?? 0) else { break }
      guard now - displayed <= LiveRevisions.failureAfter, let small, let sample = StreamGeometry(pixels, attachments) else {
        notice = invalidateLocked()
        break
      }
      if let geometry, geometry != sample {
        clearEvidenceLocked()
        revs.noteScene(.geometry)
      } else if snap.state == .failed {
        // A fresh frame that beats a delayed watchdog still starts a new baseline.
        clearEvidenceLocked()
      }
      geometry = sample
      envelope.add(small, at: displayed)
      let dirty = attachments[.dirtyRects] as? [Any]
      let changed = dirty == nil || !(dirty?.isEmpty ?? true)
      revs.noteFrame(at: displayed, changed: changed)
      latest = pixels  // supersedes (and releases) the previous buffer
      let remaining = displayed + LiveRevisions.failureAfter - ProcessInfo.processInfo.systemUptime
      watchdog?.schedule(deadline: .now() + max(0, remaining))
      if let s = sample.scale { scale = CGFloat(s) }
      // Dirty rectangles are hints. Even a clean report cannot conceal a new geometry.
      if decisionFrames.advance(small, at: displayed) {
        frameRevision &+= 1
        notice = frameRevision
      }
    case .idle:
      if latest != nil, revs.snapshot(at: now).state == .failed { notice = invalidateLocked() }
      revs.noteIdleReport(at: now)
      if latest != nil { watchdog?.schedule(deadline: .now() + LiveRevisions.failureAfter) }
    case .started where latest == nil:
      break
    case .stopped:
      stopped = true
      stream = nil; filter = nil
      watchdog?.cancel(); watchdog = nil
      notice = invalidateLocked()
    default:
      notice = invalidateLocked()  // blank, suspended, restarted or unknown
    }
    lock.unlock()
    // Off the lock: the notice only enqueues a write. Coalescing happens on the Host side, which
    // keeps the newest revision, so a burst can't outrun it. The generation goes with it: a new
    // binding's revisions start at one again.
    if let notice { onFrameChange?(generation, notice) }
  }

  func stream(_ stream: SCStream, didStopWithError error: Error) {
    receive(.stopped, attachments: [:], pixels: nil)
  }

  /// One stream frame on `ThumbnailGrid` (96 wide, aspect-derived height) and the shared grey
  /// conversion, so it is comparable with `WindowScreenshot.thumbnail`. Scales on the GPU path of
  /// Core Image first so only a tiny image is ever read back.
  private func thumbnail(of buffer: CVPixelBuffer) -> [UInt8]? {
    let full = CIImage(cvPixelBuffer: buffer)
    guard full.extent.width >= 1, full.extent.height >= 1 else { return nil }
    let size = ThumbnailGrid.size(windowWidth: full.extent.width, windowHeight: full.extent.height)
    let origin = full.transformed(by: CGAffineTransform(translationX: -full.extent.minX, y: -full.extent.minY))
    let scaleY = CGFloat(size.height) / origin.extent.height
    let scaleX = CGFloat(size.width) / origin.extent.width
    let scaled = origin.applyingFilter("CILanczosScaleTransform",
      parameters: [kCIInputScaleKey: scaleY, kCIInputAspectRatioKey: scaleX / scaleY])
    guard let image = ciContext.createCGImage(scaled, from: CGRect(x: 0, y: 0, width: size.width, height: size.height))
    else { return nil }
    return ThumbnailGrid.greyscale(image, width: size.width, height: size.height)
  }

  /// A copy of the recent small frames, or nil when the stream is not delivering (never started,
  /// failed, hidden, stopped) or has produced nothing yet. O(1): the arrays are shared, not copied.
  func envelopeSnapshot() -> ChangeEvidence.Envelope? {
    lock.lock(); defer { lock.unlock() }
    let snap = revs.snapshot(at: ProcessInfo.processInfo.systemUptime)
    guard !stopped, snap.state == .live || snap.state == .idle, !envelope.isEmpty else { return nil }
    return envelope
  }

  /// The newest small frame captured after `time` (same clock as `systemUptime`), if any.
  func latestFrame(after time: Double) -> ChangeEvidence.Frame? {
    lock.lock(); defer { lock.unlock() }
    let snap = revs.snapshot(at: ProcessInfo.processInfo.systemUptime)
    guard !stopped, snap.state == .live || snap.state == .idle,
      let frame = envelope.frames.last, frame.time > time else { return nil }
    return frame
  }

  /// An independent copy; nil when there is no usable frame (never started, failed, hidden).
  func freeze() -> FrozenSample? { freezeWithPixels()?.sample }

  /// `freeze`, plus the full-resolution buffer of the same frame (for text recognition; held briefly).
  func freezeWithPixels() -> (sample: FrozenSample, pixels: CVPixelBuffer, timing: LiveObservationTiming.Frame?)? {
    lock.lock()
    let snap = revs.snapshot(at: ProcessInfo.processInfo.systemUptime)
    let buffer = latest, window = frame, factor = scale
    // Stamp the exact frozen buffer under the same lock. A newer frame can
    // arrive during the downscale or OCR and must not refresh its age.
    let timing = snap.lastCompleteFrameAt.map {
      LiveObservationTiming.Frame(generation:generation, continuity:continuityRevision, sample:snap.sample, displayed:$0)
    }
    lock.unlock()
    guard snap.state == .live || snap.state == .idle, let buffer else { return nil }
    let ci = CIImage(cvPixelBuffer: buffer)
    guard let full = ciContext.createCGImage(ci, from: ci.extent),
      let copy = LiveRevisions.downscaledCopy(full) else { return nil }
    return (FrozenSample(image: copy, windowFrame: window, scale: factor, sample: snap.sample, scene: snap.scene), buffer, timing)
  }

  /// Pixel size of a capture of `size` points. Rounded, not truncated: `LiveGeometry` rounds the same product, so a
  /// truncated image came out a pixel short of its content and failed `bad_geometry` for many window sizes.
  static func pixelSize(_ size: CGSize, scale: CGFloat) -> (width: Int, height: Int) {
    (max(1, Int((size.width * scale).rounded())), max(1, Int((size.height * scale).rounded())))
  }

  /// Pixel size of the stream for a window of `size` points. Neither side goes over 4,096, and both shrink alike: words
  /// are read off a frame only while it has the window's shape.
  static func streamSize(_ size: CGSize, scale: CGFloat) -> (width: Int, height: Int) {
    pixelSize(size, scale: min(scale, 4096 / max(size.width, size.height)))
  }

  /// Pixels to a point in this window's pictures.
  var density: CGFloat { lock.lock(); defer { lock.unlock() }; return scale }

  /// A fresh one-shot capture of `rect` (points, relative to the top-left of a window of `windowSize`), taken
  /// now rather than read from the stream, at the stream's pixel scale. Nil when stopped, failed or over `timeout`.
  @available(macOS 14.0, *)
  func captureRegion(_ rect: CGRect, windowSize: CGSize, timeout: Double, maxEdge: CGFloat? = nil) -> CGImage? {
    lock.lock(); let filter = self.filter, factor = scale, done = stopped; lock.unlock()
    guard !done, let filter, rect.width >= 1, rect.height >= 1 else { return nil }
    // No `sourceRect`: what space it is measured in has read differently on this Mac on two days (screen points on
    // 2026-12-18, window-relative on 2026-12-19, same macOS 27.2.1 build). Capture the whole window and crop it here,
    // so the crop never depends on that. The content can carry a border, so the window's corner sits half the
    // difference in.
    let content = filter.contentRect
    let corner = CGPoint(x: max(0, content.width - windowSize.width) / 2,
                         y: max(0, content.height - windowSize.height) / 2)
    let scale = maxEdge.map { min(factor, $0 / max(windowSize.width, windowSize.height)) } ?? factor
    let whole = Self.pixelSize(content.size, scale: scale)
    let config = SCStreamConfiguration()
    config.width = whole.width; config.height = whole.height
    if #available(macOS 14.2, *) { config.includeChildWindows = false }
    config.showsCursor = false
    config.capturesAudio = false
    config.ignoreShadowsSingleWindow = true
    let box = ImageBox()
    let finished = DispatchSemaphore(value: 0)
    SCScreenshotManager.captureImage(contentFilter: filter, configuration: config) { image, error in
      if error == nil { box.set(image) }
      finished.signal()
    }
    guard finished.wait(timeout: .now() + timeout) == .success, let image = box.get() else { return nil }
    return Self.crop(image, rect: rect.offsetBy(dx: corner.x, dy: corner.y), scale: scale)
  }

  /// `rect` (points from the content's top-left) cut out of a whole-content `image` taken at `scale` pixels per point.
  /// Nil when the cut would leave the image.
  static func crop(_ image: CGImage, rect: CGRect, scale: CGFloat) -> CGImage? {
    let size = pixelSize(rect.size, scale: scale)
    let origin = CGPoint(x: (rect.minX * scale).rounded(), y: (rect.minY * scale).rounded())
    let cut = CGRect(x: origin.x, y: origin.y, width: CGFloat(size.width), height: CGFloat(size.height))
    let bounds = CGRect(x: 0, y: 0, width: image.width, height: image.height)
    // A rounding pixel past the edge is trimmed; anything more means the window changed size.
    let clipped = cut.intersection(bounds)
    guard !clipped.isNull, clipped.width >= cut.width - 1, clipped.height >= cut.height - 1 else { return nil }
    return image.cropping(to: clipped)
  }

  private final class ImageBox: @unchecked Sendable {
    private let lock = NSLock()
    private var image: CGImage?
    func set(_ value: CGImage?) { lock.lock(); image = value; lock.unlock() }
    func get() -> CGImage? { lock.lock(); defer { lock.unlock() }; return image }
  }

  /// Safe to call repeatedly and from any thread.
  func stop() {
    lock.lock()
    stopped = true
    let s = stream
    stream = nil; filter = nil
    watchdog?.cancel(); watchdog = nil
    clearEvidenceLocked()
    lock.unlock()
    if let s { control.async { s.stopCapture { _ in } } }
  }
}
#endif
