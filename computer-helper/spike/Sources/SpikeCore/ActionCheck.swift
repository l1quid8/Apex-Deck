import Foundation

/// What the target looked like just before or just after an action. Cheap to take:
/// a few accessibility reads and, when Screen Recording allows, a tiny greyscale thumbnail.
public struct ActionView: Equatable {
  public var frontPID: Int32?
  public var frontName: String
  public var windowID: UInt32?
  public var windowTitle: String
  public var windowCount: Int
  /// Hash of the focused element, consistent with CFEqual.
  public var focusedElement: Int?
  public var focusedRole: String
  public var focusedValue: Int?
  public var selection: [Int]?
  /// Greyscale thumbnail of the target window, or nil if it could not be captured.
  public var pixels: [UInt8]?
  public init(frontPID: Int32? = nil, frontName: String = "", windowID: UInt32? = nil, windowTitle: String = "",
    windowCount: Int = 0, focusedElement: Int? = nil, focusedRole: String = "", focusedValue: Int? = nil,
    selection: [Int]? = nil, pixels: [UInt8]? = nil) {
    self.frontPID = frontPID; self.frontName = frontName; self.windowID = windowID; self.windowTitle = windowTitle
    self.windowCount = windowCount; self.focusedElement = focusedElement; self.focusedRole = focusedRole
    self.focusedValue = focusedValue; self.selection = selection; self.pixels = pixels
  }
}

/// Decides whether an action did anything, so a reply never claims a success it can't see.
public enum ActionCheck {
  public static let textRoles: Set<String> = ["AXTextField", "AXTextArea", "AXComboBox", "AXSearchField"]
  /// A blinking caret or antialiasing jitter is not a change; a scrolled page or new text is.
  public static func pixelsDiffer(_ a: [UInt8], _ b: [UInt8]) -> Bool {
    guard a.count == b.count, !a.isEmpty else { return true }
    let moved = zip(a, b).reduce(0) { $0 + (abs(Int($1.0) - Int($1.1)) > 12 ? 1 : 0) }
    return moved * 1000 > a.count * 3  // more than 0.3% of the thumbnail
  }
  /// true: something changed. false: nothing did. nil: the accessibility view matched and
  /// there was no thumbnail to compare, so this can't tell.
  public static func changed(_ before: ActionView, _ after: ActionView) -> Bool? {
    if before.windowID != after.windowID || before.windowTitle != after.windowTitle
      || before.windowCount != after.windowCount || before.focusedElement != after.focusedElement
      || before.focusedRole != after.focusedRole || before.focusedValue != after.focusedValue
      || before.selection != after.selection { return true }
    guard let a = before.pixels, let b = after.pixels else { return nil }
    return pixelsDiffer(a, b)
  }
  /// Lines to add to an action's reply. Empty when the action visibly worked in the target.
  public static func note(action: String, target: String, targetPID: Int32, before: ActionView, after: ActionView) -> String {
    var lines = [String]()
    if let front = after.frontPID, front != targetPID {
      let name = after.frontName.isEmpty ? "another app" : after.frontName
      lines.append("front_app_changed: \(name) is now in front, not \(target). The input may have gone to \(name), or \(target) opened something that runs as a separate app.")
    }
    switch changed(before, after) {
    case .some(false):
      var line = "no_visible_change: \(target)'s window looked the same afterwards, so this \(action) may not have reached anything."
      if action == "typing", !textRoles.contains(before.focusedRole) { line += " No text field had focus; click one first." }
      lines.append(line)
    case .none:
      lines.append("change_not_checked: no screenshot was possible (Screen Recording off?) and the window's text didn't change.")
    case .some(true): break
    }
    return lines.map { "\n" + $0 }.joined()
  }
}
