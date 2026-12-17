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
  private var latest: CVPixelBuffer?
  private var frame: CGRect = .zero
  private var scale: CGFloat = 1
  private var stopped = false
  private let ciContext = CIContext(options: [.cacheIntermediates: false])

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
      frame = window.frame; scale = pixelScale; self.stream = stream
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
    lock.lock(); defer { lock.unlock() }
    guard !stopped else { return }
    switch status {
    case .complete:
      guard let pixels = CMSampleBufferGetImageBuffer(buffer) else { return }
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
  }

  /// An independent copy; nil when there is no usable frame (never started, failed, hidden).
  func freeze() -> FrozenSample? {
    lock.lock()
    let snap = revs.snapshot(at: ProcessInfo.processInfo.systemUptime)
    let buffer = latest, window = frame, factor = scale
    lock.unlock()
    guard snap.state == .live || snap.state == .idle, let buffer else { return nil }
    let ci = CIImage(cvPixelBuffer: buffer)
    guard let full = ciContext.createCGImage(ci, from: ci.extent),
      let copy = LiveRevisions.downscaledCopy(full) else { return nil }
    return FrozenSample(image: copy, windowFrame: window, scale: factor, sample: snap.sample, scene: snap.scene)
  }

  /// Safe to call repeatedly and from any thread.
  func stop() {
    lock.lock()
    stopped = true
    let s = stream
    stream = nil; latest = nil
    lock.unlock()
    s?.stopCapture { _ in }
  }
}
#endif
