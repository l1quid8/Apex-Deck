#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import ApplicationServices
import Security

/// A condition only narrows a named replacement. The input still goes
/// through the same frontmost, editable AX element and dispatch gates.
enum LiveFieldState: String {
  case empty = "replace_empty"
  case draft = "replace_draft"
  case searchVisible = "replace_with_search"

  var supportsFocusTransfer: Bool { self == .draft || self == .empty }

  func canFocus(from kind: String?) -> Bool {
    supportsFocusTransfer && kind == rawValue
  }

  func permits(value: String, selection: NSRange) -> Bool {
    guard selection.length == 0, LiveFocusedEdit.validSelection(selection,in:value) else { return false }
    switch self {
    case .empty, .searchVisible: return value.isEmpty
    case .draft:
      return value.unicodeScalars.contains { scalar in
        !scalar.properties.isWhitespace && !scalar.properties.isDefaultIgnorableCodePoint &&
          !CharacterSet.controlCharacters.contains(scalar) && !CharacterSet.nonBaseCharacters.contains(scalar)
      }
    }
  }
}

/// Local only. Neither a DOM ID from arbitrary web content nor a room
/// title authenticates a draft. The signed shell rotates this ID on
/// recipient changes, independently of AX handle reuse and focus.
struct LiveFieldBinding: Equatable {
  let state: LiveFieldState
  private let identity: UUID

  init?(state: LiveFieldState, identifier: String?, occurrences: Int, trusted: Bool, origin: URL?) {
    guard trusted, origin?.absoluteString == "app://deck/", occurrences == 1,
      let identifier, let token = UUID(uuidString:identifier),
      token.uuidString.lowercased() == identifier, token.uuid.6 >> 4 == 4, token.uuid.8 >> 6 == 2 else { return nil }
    self.state = state
    self.identity = token
  }

  static func message(_ text: String) -> Bool {
    let body = text.trimmingCharacters(in:.whitespacesAndNewlines)
    return !body.isEmpty && !body.hasPrefix("/") && text.rangeOfCharacter(from:.newlines) == nil
  }

  func matches(_ identifier: String?) -> Bool {
    guard let identifier else { return false }
    return identity.uuidString.lowercased().utf8.elementsEqual(identifier.utf8)
  }

  /// The running UI can be the installed copy or the protected copy.
  /// Pin the signed executable of this helper's containing bundle.
  private static let container: AppIdentity? = {
    let url = Bundle.main.bundleURL.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    guard url.pathExtension == "app", let id = Bundle(url:url)?.bundleIdentifier else { return nil }
    return try? AppIdentity.capture(url,bundle:id)
  }()

  static func signedOwner(_ app: NSRunningApplication) -> Bool {
    guard let expected = container, let url = app.bundleURL, app.bundleIdentifier == expected.bundle,
      app.launchDate != nil, !app.isTerminated, let local = try? AppIdentity.capture(url,bundle:expected.bundle),
      local.signature == expected.signature, local.executable != nil else { return false }
    do { try local.validate(app); return true } catch { return false }
  }

  static func read(_ state: LiveFieldState, window: WindowTarget, field: AXUIElement,
    tree: LiveEditScene<AXUIElement>.Tree, trusted: Bool) -> Self? {
    let pages = tree.filter { $0.role == "AXWebArea" }
    guard trusted, pages.count == 1, let page = pages.first, let frame = rect(field),
      pid(page.handle) == window.app.processIdentifier, (attr(page.handle,"AXLoaded") as? Bool) == true,
      let bounds = rect(page.handle), bounds.contains(frame), let origin = attr(page.handle,kAXURLAttribute) as? URL,
      !tree.contains(where: { ["AXSheet","AXPopover","AXMenu","AXDialog","AXDrawer"].contains($0.role) }),
      let index = tree.firstIndex(where: { CFEqual($0.handle,field) }), index > 0,
      let identifier = tree[index].attributes.identifier,
      let parent = tree[..<index].last(where: { $0.depth <= page.depth }), CFEqual(parent.handle,page.handle),
      tree[index].depth > page.depth else { return nil }
    let count = tree.filter { $0.attributes.identifier == identifier }.count
    return Self(state:state,identifier:identifier,occurrences:count,trusted:trusted,origin:origin)
  }

  func holds(field: AXUIElement, tree: LiveEditScene<AXUIElement>.Tree) -> Bool {
    matchesRoute(field:field,tree:tree,focused:true)
  }

  /// Only for the original button-to-editor handoff. All selection,
  /// input and final effect checks still require a focused field.
  func beforeFocus(field: AXUIElement, tree: LiveEditScene<AXUIElement>.Tree) -> Bool {
    state.supportsFocusTransfer && matchesRoute(field:field,tree:tree,focused:false)
  }

  private func matchesRoute(field: AXUIElement, tree: LiveEditScene<AXUIElement>.Tree, focused: Bool) -> Bool {
    var marked: CFTypeRef?
    switch AXUIElementCopyAttributeValue(field,"AXMarkedTextRange" as CFString,&marked) {
    case .noValue,.attributeUnsupported: break
    default: return false
    }
    var expanded: CFTypeRef?
    switch AXUIElementCopyAttributeValue(field,kAXExpandedAttribute as CFString,&expanded) {
    case .noValue,.attributeUnsupported: break
    case .success where (expanded as? Bool) == false: break
    default: return false
    }
    guard let page = tree.first(where: { $0.role == "AXWebArea" })?.handle,
      (attr(page,"AXLoaded") as? Bool) == true, (attr(page,kAXURLAttribute) as? URL)?.absoluteString == "app://deck/",
      (attr(field,kAXFocusedAttribute) as? Bool) == focused else { return false }
    // A reused field and a still-live old document are insufficient.
    // Rewalk the field's current AX ancestors before the batched read.
    let owner = pid(field)
    var current = field
    for _ in 0..<64 {
      guard let parent = element(current,kAXParentAttribute), owner > 0, pid(parent) == owner,
        let role = string(parent,kAXRoleAttribute) else { return false }
      if role == "AXWebArea" { return CFEqual(parent,page) && matches(string(field,"AXDOMIdentifier")) }
      if ["AXWindow","AXSheet","AXDialog","AXMenu","AXPopover"].contains(role) { return false }
      current = parent
    }
    return false
  }
}
#endif
