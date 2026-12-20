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
  private let lock = NSLock()
  private let queue = DispatchQueue(label: "dev.apexdeck.live-capture")
  private var revs = LiveRevisions(startedAt: ProcessInfo.processInfo.systemUptime)
  private var stream: SCStream?
  /// The stream's own window filter, reused for one-shot region captures (the pre-click text re-check).
  private var filter: SCContentFilter?
  private var latest: CVPixelBuffer?
  private var frame: CGRect = .zero
  private var scale: CGFloat = 1
  private var stopped = false
  private let ciContext = CIContext(options: [.cacheIntermediates: false])
  /// Recent small greyscale frames on the one-shot thumbnail grid (bounded: `Envelope.maxFrames`).
  private var envelope = ChangeEvidence.Envelope()
  /// Counts material repaints of the bound window. The Host discards a planner answer that was
  /// decided on an older picture, so this is only ever read through the notice below.
  private var frameRevision: UInt64 = 0
  /// Which binding this capture is. A new capture restarts `frameRevision` at zero, so the Host
  /// would ignore every low revision of a new window after a high one (review of 805f34df). A
  /// notice therefore carries its generation, and a new binding's capture starts one on.
  private let generation: UInt64
  private var lastThumbnail: [UInt8]?
  /// Called on the capture queue with each new revision. Coalesced: one call per frame that moved.
  var onFrameChange: (@Sendable (UInt64, UInt64) -> Void)?

  init(windowID: CGWindowID, generation: UInt64 = 0) {
    self.windowID = windowID
    self.generation = generation
  }

  var revisions: LiveRevisions.Snapshot {
    lock.lock(); defer { lock.unlock() }
    return revs.snapshot(at: ProcessInfo.processInfo.systemUptime)
  }

  func noteScene(_ reason: LiveRevisions.SceneReason) {
    lock.lock(); defer { lock.unlock() }
    revs.noteScene(reason)
  }

  /// The caller owns the AX/CG view of the window; tell us when it moves or hides.
  func noteWindow(frame newFrame: CGRect, visible: Bool) {
    lock.lock(); defer { lock.unlock() }
    frame = newFrame
    revs.setVisible(visible)
  }

  /// Always reports `capture_unavailable` on any failure so AX-only observation still works.
  func start(_ done: @escaping (Result<Void, Refusal>) -> Void) {
    guard CGPreflightScreenCaptureAccess() else { return done(.failure(Refusal("capture_unavailable"))) }
    SCShareableContent.getExcludingDesktopWindows(true, onScreenWindowsOnly: true) { [self] content, error in
      guard error == nil, let window = content?.windows.first(where: { $0.windowID == windowID }),
        window.frame.width >= 1, window.frame.height >= 1 else {
        return done(.failure(Refusal("capture_unavailable")))
      }
      let pixelScale = max(1, min(3, NSScreen.main?.backingScaleFactor ?? 2))
      let config = SCStreamConfiguration()
      config.width = max(1, min(4096, Int(window.frame.width * pixelScale)))
      config.height = max(1, min(4096, Int(window.frame.height * pixelScale)))
      config.showsCursor = false
      config.capturesAudio = false
      config.queueDepth = 3
      config.minimumFrameInterval = CMTime(value: 1, timescale: 10)
      if #available(macOS 14.2, *) { config.includeChildWindows = true }
      if #available(macOS 14.0, *) { config.ignoreShadowsSingleWindow = true }
      let filter = SCContentFilter(desktopIndependentWindow: window)
      let stream = SCStream(filter: filter, configuration: config, delegate: self)
      lock.lock()
      if stopped { lock.unlock(); return done(.failure(Refusal("capture_unavailable"))) }
      frame = window.frame; scale = pixelScale; self.stream = stream; self.filter = filter
      lock.unlock()
      do {
        try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
      } catch { return done(.failure(Refusal("capture_unavailable"))) }
      stream.startCapture { error in
        done(error == nil ? .success(()) : .failure(Refusal("capture_unavailable")))
      }
    }
  }

  func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer, of type: SCStreamOutputType) {
    guard type == .screen, buffer.isValid,
      let attachments = (CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false)
        as? [[SCStreamFrameInfo: Any]])?.first,
      let raw = attachments[.status] as? Int, let status = SCFrameStatus(rawValue: raw) else { return }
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
        // Invalidate both the cached sample and any decision still based on it.
        latest = nil
        lastThumbnail = nil
        envelope = ChangeEvidence.Envelope()
        frameRevision &+= 1
        notice = frameRevision
        break
      }
      if let previous = revs.snapshot(at: now).lastCompleteFrameAt, displayed <= previous { break }
      if let small { envelope.add(small, at: displayed) }
      else { envelope = ChangeEvidence.Envelope() }
      let dirty = attachments[.dirtyRects] as? [Any]
      let changed = dirty == nil || !(dirty?.isEmpty ?? true)
      revs.noteFrame(at: displayed, changed: changed)
      latest = pixels  // supersedes (and releases) the previous buffer
      if let s = attachments[.scaleFactor] as? Double, s >= 1 { scale = CGFloat(s) }
      // Only a frame that actually moved counts: a static window repaints without changing, and
      // a notice per repaint would restart the planner for nothing. An unknown dirty rect is a
      // change, because guessing "no" would hide real movement.
      if changed, small == nil || small != lastThumbnail {
        lastThumbnail = small
        frameRevision &+= 1
        notice = frameRevision
      }
    case .idle:
      revs.noteIdleReport(at: now)
    default:
      break  // blank/suspended/started/stopped carry no usable picture
    }
    lock.unlock()
    // Off the lock: the notice only enqueues a write. Coalescing happens on the Host side, which
    // keeps the newest revision, so a burst can't outrun it. The generation goes with it: a new
    // binding's revisions start at one again.
    if let notice { onFrameChange?(generation, notice) }
  }

  func stream(_ stream: SCStream, didStopWithError error: Error) {
    lock.lock(); defer { lock.unlock() }
    latest = nil  // a dead stream must not leave a picture that looks current
    envelope = ChangeEvidence.Envelope()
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
    guard !stopped, let frame = envelope.frames.last, frame.time > time else { return nil }
    return frame
  }

  /// An independent copy; nil when there is no usable frame (never started, failed, hidden).
  func freeze() -> FrozenSample? { freezeWithPixels()?.sample }

  /// `freeze`, plus the full-resolution buffer of the same frame (for text recognition; held briefly).
  func freezeWithPixels() -> (sample: FrozenSample, pixels: CVPixelBuffer)? {
    lock.lock()
    let snap = revs.snapshot(at: ProcessInfo.processInfo.systemUptime)
    let buffer = latest, window = frame, factor = scale
    lock.unlock()
    guard snap.state == .live || snap.state == .idle, let buffer else { return nil }
    let ci = CIImage(cvPixelBuffer: buffer)
    guard let full = ciContext.createCGImage(ci, from: ci.extent),
      let copy = LiveRevisions.downscaledCopy(full) else { return nil }
    return (FrozenSample(image: copy, windowFrame: window, scale: factor, sample: snap.sample, scene: snap.scene), buffer)
  }

  /// Pixel size of a capture of `size` points. Rounded, not truncated: `LiveGeometry` rounds the same product, so a
  /// truncated image came out a pixel short of its content and failed `bad_geometry` for many window sizes.
  static func pixelSize(_ size: CGSize, scale: CGFloat) -> (width: Int, height: Int) {
    (max(1, Int((size.width * scale).rounded())), max(1, Int((size.height * scale).rounded())))
  }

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
    stream = nil; latest = nil; filter = nil
    envelope = ChangeEvidence.Envelope()
    lastThumbnail = nil
    lock.unlock()
    s?.stopCapture { _ in }
  }
}
#endif
