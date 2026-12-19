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

  init(windowID: CGWindowID) { self.windowID = windowID }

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
    let now = ProcessInfo.processInfo.systemUptime
    // The downscale for the change envelope runs before the lock is taken: the lock only ever
    // guards short bookkeeping, never image work. Nothing here retains the full frame.
    var small: [UInt8]?
    if status == .complete, let pixels = CMSampleBufferGetImageBuffer(buffer) {
      lock.lock(); let skip = stopped; lock.unlock()
      if skip { return }
      small = thumbnail(of: pixels)
    }
    lock.lock(); defer { lock.unlock() }
    guard !stopped else { return }
    switch status {
    case .complete:
      guard let pixels = CMSampleBufferGetImageBuffer(buffer) else { return }
      if let small { envelope.add(small, at: now) }
      let dirty = attachments[.dirtyRects] as? [Any]
      revs.noteFrame(at: now, changed: dirty == nil || !(dirty?.isEmpty ?? true))
      latest = pixels  // supersedes (and releases) the previous buffer
      if let s = attachments[.scaleFactor] as? Double, s >= 1 { scale = CGFloat(s) }
    case .idle:
      revs.noteIdleReport(at: now)
    default:
      break  // blank/suspended/started/stopped carry no usable picture
    }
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

  /// A fresh one-shot capture of `rect` (points, relative to the top-left of a window of `windowSize`), taken
  /// now rather than read from the stream, at the stream's pixel scale. Nil when stopped, failed or over `timeout`.
  @available(macOS 14.0, *)
  func captureRegion(_ rect: CGRect, windowSize: CGSize, timeout: Double, maxEdge: CGFloat? = nil) -> CGImage? {
    lock.lock(); let filter = self.filter, factor = scale, done = stopped; lock.unlock()
    guard !done, let filter, rect.width >= 1, rect.height >= 1 else { return nil }
    // `sourceRect` is in the filter's own space, where `contentRect` lives (screen points, measured
    // 2026-12-18: (199, 28, 642, 750) for a 640 x 748 window at (200, 29)), not relative to the window.
    // The content can carry a border around the window, so the window's corner sits half the difference in.
    let content = filter.contentRect
    let corner = CGPoint(x: content.minX + max(0, content.width - windowSize.width) / 2,
                         y: content.minY + max(0, content.height - windowSize.height) / 2)
    let config = SCStreamConfiguration()
    config.sourceRect = rect.offsetBy(dx: corner.x, dy: corner.y)
    let scale = maxEdge.map { min(factor, $0 / max(rect.width, rect.height)) } ?? factor
    config.width = max(1, Int(rect.width * scale)); config.height = max(1, Int(rect.height * scale))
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
    guard finished.wait(timeout: .now() + timeout) == .success else { return nil }
    return box.get()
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
    lock.unlock()
    s?.stopCapture { _ in }
  }
}
#endif
