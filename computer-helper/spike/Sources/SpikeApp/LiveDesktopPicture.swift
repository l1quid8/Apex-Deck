#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import ImageIO
import ScreenCaptureKit

/// The planner's picture of one display (`driver/desktop`). Built only by INCLUDING listed, allowed windows,
/// never by excluding from the display, so anything not named here (menu bar extras, notifications, refused
/// apps) cannot appear. Any doubt means no picture.
enum LiveDesktopPicture {
  static let maxWidth = 1280
  static let maxBytes = 1_500_000
  static let qualities: [Double] = [0.75, 0.6, 0.45, 0.3, 0.2]

  struct Candidate: Equatable {
    let windowID: UInt32
    let bundle: String?
    let pid: Int32?
    let layer: Int
    let onScreen: Bool
    let frame: CGRect
  }

  /// The listed windows that may be drawn. A minimized, gone, off-display or non-normal-layer window is left
  /// out. A listed window whose owner is unknown or refused means the list cannot be trusted: nil.
  static func choose(_ listed: [UInt32], from available: [Candidate], display: CGRect, ownPID: Int32) -> [UInt32]? {
    let wanted = Set(listed)
    var chosen = [UInt32]()
    for window in available where wanted.contains(window.windowID) {
      guard let pid = window.pid, LiveTargetChoice.allowed(window.bundle),
        !LiveTargetChoice.isOwnSurface(window.bundle, pid: pid, ownPID: ownPID) else { return nil }
      guard window.onScreen, window.layer == 0, window.frame.width >= 1, window.frame.height >= 1,
        window.frame.intersects(display) else { continue }
      chosen.append(window.windowID)
    }
    return chosen.isEmpty ? nil : chosen
  }

  /// At most `maxWidth` wide, same aspect, never enlarged.
  static func size(width: Int, height: Int) -> (width: Int, height: Int)? {
    guard width >= 1, height >= 1 else { return nil }
    guard width > maxWidth else { return (width, height) }
    return (maxWidth, max(1, Int((Double(height) * Double(maxWidth) / Double(width)).rounded())))
  }

  /// The best quality that fits under `limit`; nil when none does.
  static func encode(_ image: CGImage, limit: Int = maxBytes) -> Data? {
    for quality in qualities {
      let bytes = NSMutableData()
      guard let destination = CGImageDestinationCreateWithData(bytes, "public.jpeg" as CFString, 1, nil) else { return nil }
      CGImageDestinationAddImage(destination, image, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
      guard CGImageDestinationFinalize(destination) else { return nil }
      if bytes.length <= limit { return bytes as Data }
    }
    return nil
  }

  /// Blocks the caller for at most `seconds`. ScreenCaptureKit answers on its own queue, never the main
  /// actor, so waiting cannot deadlock it. A result arriving after the deadline is never read.
  static func jpeg(display: CGDirectDisplayID, windows: [UInt32], within seconds: Double = 1.5) -> Data? {
    // Preflight only: asking would put a permission prompt in front of the person.
    guard !windows.isEmpty, CGPreflightScreenCaptureAccess(), #available(macOS 14.0, *) else { return nil }
    let deadline = DispatchTime.now() + seconds
    let ownPID = ProcessInfo.processInfo.processIdentifier
    let box = Box()
    let finished = DispatchSemaphore(value: 0)
    SCShareableContent.getExcludingDesktopWindows(true, onScreenWindowsOnly: true) { content, error in
      guard error == nil, DispatchTime.now() < deadline, let content,
        let screen = content.displays.first(where: { $0.displayID == display }),
        let size = size(width: screen.width, height: screen.height),
        let chosen = choose(windows, from: content.windows.map {
          Candidate(windowID: $0.windowID, bundle: $0.owningApplication?.bundleIdentifier,
            pid: $0.owningApplication?.processID, layer: $0.windowLayer, onScreen: $0.isOnScreen, frame: $0.frame)
        }, display: screen.frame, ownPID: ownPID) else { finished.signal(); return }
      let filter = SCContentFilter(display: screen, including: content.windows.filter { chosen.contains($0.windowID) })
      let config = SCStreamConfiguration()
      config.width = size.width; config.height = size.height
      config.showsCursor = false
      config.capturesAudio = false
      if #available(macOS 14.2, *) {
        config.includeChildWindows = false
        filter.includeMenuBar = false
      }
      SCScreenshotManager.captureImage(contentFilter: filter, configuration: config) { image, error in
        if error == nil, let image { box.set(encode(image)) }
        finished.signal()
      }
    }
    guard finished.wait(timeout: deadline) == .success else { return nil }
    return box.get()
  }

  private final class Box: @unchecked Sendable {
    private let lock = NSLock()
    private var data: Data?
    func set(_ value: Data?) { lock.lock(); data = value; lock.unlock() }
    func get() -> Data? { lock.lock(); defer { lock.unlock() }; return data }
  }
}
#endif
