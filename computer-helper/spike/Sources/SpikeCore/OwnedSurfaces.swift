import Foundation

/// Surfaces a window shows that another process owns. macOS runs Open and Save panels,
/// system dialogs and app-extension popovers in XPC services of their own, so their
/// controls carry a different process ID than the window that put them up. Everything
/// else with a foreign process ID is a different app and is not part of this window.
extension Policy {
  public static func ownedSurface(_ role: String, _ subrole: String) -> Bool {
    if ownedSurfaceRoles.contains(role) { return true }
    return ownedSurfaceSubroles.contains(subrole)
  }
  /// Role names AppKit uses for a sheet, dialog or popover.
  public static let ownedSurfaceRoles: Set<String> = ["AXSheet", "AXDialog", "AXPopover"]
  /// The subroles macOS gives the same surfaces, including system dialogs.
  public static let ownedSurfaceSubroles: Set<String> = [
    "AXDialog", "AXSystemDialog", "AXSheet", "AXPopover", "AXSystemAlert",
  ]

  /// `safeAncestry` for a window whose sheet, dialog or popover may live in another process.
  /// The chain may change process exactly once, and only when the step it changes at is one of
  /// those owned surfaces: a button inside an out-of-process Open panel is safe, a control of
  /// some other app reached through the window is not. Every node is still checked for a
  /// protected role, and an unfinished walk stays unsafe.
  public static func safeOwnedAncestry<E, P: Equatable>(
    _ start: E, process: (E) -> P, read: (E) -> (role: String, subrole: String, parent: E?)?
  ) -> Bool {
    var expected = process(start)
    var crossed = false
    var childRole = ""
    var childSubrole = ""
    var cursor: E? = start
    for _ in 0..<maxAncestry {
      guard let e = cursor else { return false }
      guard let node = read(e) else { return false }
      if protectedRole(node.role, node.subrole) { return false }
      let owner = process(e)
      if owner != expected {
        guard !crossed, ownedSurface(childRole, childSubrole) else { return false }
        crossed = true
        expected = owner
      }
      if node.role == "AXApplication" { return true }
      childRole = node.role
      childSubrole = node.subrole
      cursor = node.parent
    }
    return false
  }
}
