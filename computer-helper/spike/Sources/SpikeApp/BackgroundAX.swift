import AppKit
import ApplicationServices
import SpikeCore

/// Window selection for apps that aren't in front. A bot never restores or raises a
/// window, because restoring one puts it above the person's own work.

struct WindowInfo {
  let element: AXUIElement
  let windowNumber: UInt32?
  let title: String?
  let minimized: Bool
  let focused: Bool
  let frame: CGRect?
  let layer: Int?
}

enum BackgroundSupport {
  static func isMinimized(_ window: AXUIElement) -> Bool {
    if let v = attr(window, kAXMinimizedAttribute as String) as? Bool { return v }
    return false
  }

  static func allWindows(root: AXUIElement, read: (AXUIElement, String) -> CFTypeRef? = attr) -> [AXUIElement] {
    var windows = read(root, kAXWindowsAttribute as String) as? [AXUIElement] ?? []
    if windows.isEmpty {
      var count: CFIndex = 0
      if AXUIElementGetAttributeValueCount(root, kAXWindowsAttribute as CFString, &count) == .success, count > 0 {
        var values: CFArray?
        if AXUIElementCopyAttributeValues(root, kAXWindowsAttribute as CFString, 0, min(count, 50), &values) == .success,
           let list = values as? [AXUIElement] {
          windows = list
        }
      }
    }
    // Brave can return an empty/incomplete AXWindows while its live focused or
    // main window remains readable. Re-query those references on every call;
    // validate still requires the exact captured element, owner and safe ancestry.
    for key in [kAXFocusedWindowAttribute, kAXMainWindowAttribute] {
      guard let raw = read(root, key), CFGetTypeID(raw) == AXUIElementGetTypeID() else { continue }
      let window = raw as! AXUIElement
      if !windows.contains(where: { same($0, window) }) { windows.append(window) }
    }
    return windows
  }

  static func windowInfos(root: AXUIElement, focusedWindow: AXUIElement?) -> [WindowInfo] {
    let windows = allWindows(root: root)
    return windows.map { w in
      let num = windowNumber(w).map { UInt32($0) }
      let title = string(w, kAXTitleAttribute) as String?
      let minimized = isMinimized(w)
      let focused = same(w, focusedWindow)
      let fr = rect(w)
      let layer = num.flatMap { windowLayer(CGWindowID($0)) }
      return WindowInfo(element: w, windowNumber: num, title: title, minimized: minimized, focused: focused, frame: fr, layer: layer)
    }
  }

  static func bestWindow(infos: [WindowInfo]) -> WindowInfo? {
    // Prefer focused non-minimized, then non-minimized, then focused minimized, then any
    if let f = infos.first(where: { $0.focused && !$0.minimized }) { return f }
    if let nm = infos.first(where: { !$0.minimized }) { return nm }
    if let f = infos.first(where: { $0.focused }) { return f }
    return infos.first
  }

  /// The engine only lists normal windows, so a floating one can't be read and must not
  /// blind the bot to the rest of the app. An unknown layer keeps its turn.
  static func readableWindow(infos: [WindowInfo]) -> WindowInfo? {
    bestWindow(infos: infos.filter { ($0.layer ?? 0) == 0 }) ?? bestWindow(infos: infos)
  }
}

func windowLayer(_ number: CGWindowID) -> Int? {
  let info = CGWindowListCopyWindowInfo(.optionIncludingWindow, number) as? [[String: Any]]
  return info?.first?[kCGWindowLayer as String] as? Int
}

/// Bounds and layers need no Screen Recording permission. Only normal windows count,
/// because the menu bar and transparent overlays sit above everything. A translucent
/// window looks opaque here, so this can say covered where macOS would not.
func windowFullyCovered(_ number: CGWindowID) -> Bool {
  func frame(_ info: [String: Any]) -> CGRect? {
    (info[kCGWindowBounds as String] as? NSDictionary).flatMap { CGRect(dictionaryRepresentation: $0) }
  }
  let all = CGWindowListCopyWindowInfo(.optionAll, kCGNullWindowID) as? [[String: Any]] ?? []
  guard let own = all.first(where: { $0[kCGWindowNumber as String] as? Int == Int(number) }),
    let bounds = frame(own) else { return false }
  // Off screen includes another Space, which macOS reports as occluded too.
  guard own[kCGWindowIsOnscreen as String] as? Bool == true else { return true }
  let above = CGWindowListCopyWindowInfo(.optionOnScreenAboveWindow, number) as? [[String: Any]] ?? []
  return Policy.fullyCovered(bounds, by: above.compactMap { info in
    guard info[kCGWindowLayer as String] as? Int == 0, (info[kCGWindowAlpha as String] as? Double ?? 1) >= 1 else { return nil }
    return frame(info)
  })
}

func insidePage(_ control: AXUIElement) -> Bool {
  Policy.insidePage(control) { current in
    string(current, kAXRoleAttribute).map { ($0, element(current, kAXParentAttribute)) }
  }
}

// MARK: - Accessibility extensions for background

/// Which window a reading or capture is about. An agent names one with the two spellings it
/// already has: list_windows prints "w-N", and a screenshot prints N.
enum WindowChoice: Equatable {
  /// No window named: the app's own best window, as before.
  case best
  case named(CGWindowID)

  var id: CGWindowID? {
    if case .named(let id) = self { return id }
    return nil
  }

  /// Never guesses. A boolean, a fraction, an empty string or any other shape is refused
  /// rather than quietly reading some other window.
  static func parse(_ value: Any?) throws -> WindowChoice {
    switch value {
    case nil, is NSNull: return .best
    case let text as String:
      let digits = text.hasPrefix("w-") ? String(text.dropFirst(2)) : text
      guard !digits.isEmpty, digits.count <= 10, digits.allSatisfy({ $0.isASCII && $0.isNumber }),
        let number = UInt32(digits), number > 0 else { throw Refusal("invalid_window_id") }
      return .named(number)
    case let number as NSNumber:
      // A JSON boolean arrives as a number too; only a whole, positive window number counts.
      guard CFGetTypeID(number) != CFBooleanGetTypeID() else { throw Refusal("invalid_window_id") }
      let value = number.doubleValue
      guard value.isFinite, value >= 1, value <= Double(UInt32.max), value == value.rounded() else {
        throw Refusal("invalid_window_id")
      }
      return .named(CGWindowID(value))
    default: throw Refusal("invalid_window_id")
    }
  }
}

extension Accessibility {
  /// The named window of the granted app, or the window `window()` would pick when none is
  /// named. A window that closed, or a number belonging to another app, is refused: no other
  /// window of the same app stands in for it.
  func window(id: CGWindowID?) throws -> WindowTarget {
    guard let id = id else { return try window() }
    guard trusted() else { throw Refusal("accessibility_not_trusted") }
    // Only the format is checked here; the self-app rule is enforced by the caller.
    guard Policy.target(targetBundle, fullAccess: true) else { throw Refusal(Accessibility.noAppChosen) }
    let app = try running(targetBundle)
    try verifyIdentity?(app)
    let root = AXUIElementCreateApplication(app.processIdentifier)
    Thread.current.threadDictionary["axDeadline"] = ProcessInfo.processInfo.systemUptime + 1.0
    defer { Thread.current.threadDictionary.removeObject(forKey: "axDeadline") }
    guard let window = BackgroundSupport.allWindows(root: root).first(where: { windowNumber($0) == id }),
      let frame = rect(window)
    else { throw Refusal("window_not_found") }
    return WindowTarget(app: app, launch: app.launchDate, window: window, windowID: id, frame: frame,
      title: string(window, kAXTitleAttribute) ?? "")
  }

  /// List all windows for current target bundle with minimized state.
  func listWindowInfos() throws -> [WindowInfo] {
    guard trusted() else { throw Refusal("accessibility_not_trusted") }
    guard Policy.target(targetBundle) else { throw Refusal(Accessibility.noAppChosen) }
    let app = try running(targetBundle)
    try verifyIdentity?(app)
    let root = AXUIElementCreateApplication(app.processIdentifier)
    let focused = element(root, kAXFocusedWindowAttribute)
    Thread.current.threadDictionary["axDeadline"] = ProcessInfo.processInfo.systemUptime + 1.0
    defer { Thread.current.threadDictionary.removeObject(forKey: "axDeadline") }
    return BackgroundSupport.windowInfos(root: root, focusedWindow: focused)
  }
}
