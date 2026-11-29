import AppKit
import SpikeCore

/**
 Hooks for CursorOverlay. Callers pass Quartz/AX points (top-left origin);
 CursorOverlay.quartzToCocoa() converts. Input shows the overlay at the real
 event point before posting, labels never echo typed content, hideAfterAction
 runs on success and cleanupOnStop on Stop, end-turn or failure.
 Visual only: ignoresMouseEvents, no injection, no new permissions.
*/

enum CursorOverlayIntegration {
  /// A background target can sit under the person's windows, and drawing there
  /// would mark their work. Only the top window at that point may show it.
  static func targetOnTop(_ point: CGPoint, pid: Int32) -> Bool {
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    let top = windows.first { entry in
      guard entry[kCGWindowLayer as String] as? Int == 0, (entry[kCGWindowAlpha as String] as? Double ?? 0) > 0,
        let bounds = entry[kCGWindowBounds as String] as? [String: Any],
        let frame = CGRect(dictionaryRepresentation: bounds as CFDictionary) else { return false }
      return frame.contains(point)
    }
    return top?[kCGWindowOwnerPID as String] as? Int32 == pid
  }

  static func show(at point: CGPoint, pid: Int32, label: String? = nil, action: OverlayAction = .point) {
    guard CursorOverlaySettings.isEnabled, targetOnTop(point, pid: pid) else { return }
    CursorOverlay.shared.show(at: point, label: label, action: action)
  }

  static func hideAfterAction() {
    CursorOverlay.shared.linger()
  }

  static func cleanupOnStop() {
    CursorOverlay.shared.cleanup()
  }
}
