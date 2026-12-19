import AppKit
import ScreenCaptureKit
import ImageIO
import SpikeCore

struct ScreenshotScope {
  let snapshot: String
  let windowID: UInt32
  let frame: CGRect
  let width: Int
  let height: Int
  func point(x: Double, y: Double) throws -> CGPoint {
    guard x.isFinite, y.isFinite, x >= 0, y >= 0, x < Double(width), y < Double(height),
      width > 0, height > 0 else { throw Refusal("image_point_out_of_bounds") }
    return CGPoint(x: frame.minX + x * frame.width / Double(width),
      y: frame.minY + y * frame.height / Double(height))
  }
}

// Callback results stay in memory. Late completion after Stop/timeout is dropped;
// no fallback API, capture stream, file output, or permission request is used.
private final class CaptureResult<T> {
  private let lock = NSLock()
  private var value: Result<T, Error>?
  func complete(_ result: Result<T, Error>) {
    lock.lock(); defer { lock.unlock() }
    value = result
  }
  func take() -> Result<T, Error>? {
    lock.lock(); defer { lock.unlock() }
    return value
  }
}

@available(macOS 14.2, *)
final class WindowScreenshot {
  let latch: Latch
  init(latch: Latch) { self.latch = latch }

  private func wait<T>(_ id: String, deadline: Double,
                       start: (@escaping (Result<T, Error>) -> Void) -> Void) throws -> T {
    try latch.check(id)
    let result = CaptureResult<T>()
    start { result.complete($0) }
    while true {
      try latch.check(id)
      guard ProcessInfo.processInfo.systemUptime < deadline else { throw Refusal("screenshot_deadline") }
      if let value = result.take() { return try value.get() }
      Thread.sleep(forTimeInterval: 0.01)
    }
  }

  /// A small greyscale thumbnail of one on-screen window of the app, for telling whether
  /// an action changed anything. Nil when it can't be taken; never prompts for permission.
  func thumbnail(id: String, app: NSRunningApplication, windowID: UInt32) -> [UInt8]? {
    thumbnailSource(id: id, app: app, windowID: windowID)?()
  }

  /// Reuse the single-window filter only within a short burst. The original
  /// one-second deadline and Stop latch apply to the entire sequence.
  func thumbnailSource(id: String, app: NSRunningApplication, windowID: UInt32) -> (() -> [UInt8]?)? {
    guard CGPreflightScreenCaptureAccess(), !app.isHidden else { return nil }
    let deadline = ProcessInfo.processInfo.systemUptime + 1
    let pid = app.processIdentifier
    guard let available: SCShareableContent = try? wait(id, deadline: deadline, start: { done in
      SCShareableContent.getExcludingDesktopWindows(true, onScreenWindowsOnly: true) { value, error in
        if let value = value, error == nil { done(.success(value)) } else { done(.failure(Refusal("unavailable"))) }
      }
    }) else { return nil }
    // The exact window the action observed; another window of the same app must not stand in.
    guard let selected = ActionCheck.thumbnailWindow(available.windows, windowID: windowID, pid: pid,
      id: { $0.windowID }, owner: { $0.owningApplication?.processID }),
      selected.frame.width >= 8, selected.frame.height >= 8 else { return nil }
    let (width, height) = ThumbnailGrid.size(windowWidth: selected.frame.width, windowHeight: selected.frame.height)
    let filter = SCContentFilter(desktopIndependentWindow: selected)
    let configuration = SCStreamConfiguration()
    configuration.width = width; configuration.height = height
    configuration.showsCursor = false
    configuration.capturesAudio = false
    configuration.ignoreShadowsSingleWindow = true
    return { [self] in
      guard ProcessInfo.processInfo.systemUptime < deadline, !app.isHidden, !app.isTerminated,
        CGPreflightScreenCaptureAccess() else { return nil }
      guard let image: CGImage = try? wait(id, deadline: deadline, start: { done in
        SCScreenshotManager.captureImage(contentFilter: filter, configuration: configuration) { image, error in
          if let image = image, error == nil { done(.success(image)) } else { done(.failure(Refusal("unavailable"))) }
        }
      }) else { return nil }
      return ThumbnailGrid.greyscale(image, width: width, height: height)
    }
  }

  /// One window lookup and one capture. No accessibility reads happen here.
  func capture(id: String, target: WindowTarget, snapshot: String) throws -> ([String: Any], ScreenshotScope) {
    try ScreenshotPolicy.guarded(latch: latch, id: id) {
      guard AXIsProcessTrustedWithOptions(
        [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: false] as CFDictionary)
      else {
        throw Refusal("Accessibility is off. In System Settings → Privacy & Security → Accessibility, enable the exact Unified Computer Use.app; relaunch it if macOS requires.")
      }
      // Preflight is deliberately nonprompting and precedes all SCK requests.
      guard CGPreflightScreenCaptureAccess() else {
        throw Refusal("Screen Recording is off. In System Settings → Privacy & Security → Screen & System Audio Recording (Screen Recording on older macOS), enable the exact Unified Computer Use.app; relaunch it if macOS requires. No permission prompt was requested.")
      }
      // Nothing tells us which apps keep a minimized window's frame current. Chromium doesn't.
      if BackgroundSupport.isMinimized(target.window) || target.app.isHidden {
        throw Refusal("minimized_or_hidden_window")
      }
      let deadline = ProcessInfo.processInfo.systemUptime + 5
      let pid = target.app.processIdentifier
      let available: SCShareableContent = try wait(id, deadline: deadline) { done in
        SCShareableContent.getExcludingDesktopWindows(true, onScreenWindowsOnly: true) { value, error in
          if let value = value, error == nil { done(.success(value)) }
          else { done(.failure(Refusal("shareable_window_metadata_unavailable"))) }
        }
      }
      guard let selected = available.windows.first(where: {
        $0.windowID == target.windowID && $0.owningApplication?.processID == pid
      }), let size = ScreenshotPolicy.dimensions(width: target.frame.width, height: target.frame.height)
      else { throw Refusal("window_identity_unavailable") }
      let filter = SCContentFilter(desktopIndependentWindow: selected)
      filter.includeMenuBar = false
      let configuration = SCStreamConfiguration()
      configuration.width = size[0]; configuration.height = size[1]
      configuration.showsCursor = false
      configuration.capturesAudio = false
      // A sheet, popover or dropdown belongs to this window and is drawn over it; a capture
      // that leaves it out shows a window the person never sees. The filter still captures
      // exactly this window, so nothing else on screen is composited in.
      configuration.includeChildWindows = true
      configuration.ignoreShadowsSingleWindow = true
      let image: CGImage = try wait(id, deadline: deadline) { done in
        SCScreenshotManager.captureImage(contentFilter: filter, configuration: configuration) { image, error in
          if let image = image, error == nil { done(.success(image)) }
          else { done(.failure(Refusal("selected_window_capture_failed"))) }
        }
      }
      try latch.check(id)
      let jpeg = try ScreenshotPolicy.encode(image)
      guard let source = CGImageSourceCreateWithData(jpeg as CFData, nil),
        let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [String: Any],
        let width = properties[kCGImagePropertyPixelWidth as String] as? Int,
        let height = properties[kCGImagePropertyPixelHeight as String] as? Int else { throw Refusal("image_geometry_unavailable") }
      let window = ScreenshotWindow(id: target.windowID, pid: pid, bundle: target.app.bundleIdentifier ?? "",
        title: target.title, frame: target.frame, safe: true)
      let scope = ScreenshotScope(snapshot: snapshot, windowID: target.windowID, frame: target.frame, width: width, height: height)
      let text = "snapshot: \(snapshot)\napp: \(window.bundle)\nwindow: \"\(target.title)\""
      return (try ScreenshotPolicy.reply(text: text, snapshot: snapshot, window: window, jpeg: jpeg), scope)
    }
  }
}
