#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// Kept inside one observed document. A web hit test can initially return
/// a viewport group. That group, including one with AXPress, can never be
/// the recipient of an edit. Only an exact field hit permits dispatch.
struct LiveWebField {
  enum Hit { case field, ancestor, blocked }

  static func confirm(read: () -> Hit, check: () throws -> Void, pause: () -> Void,
    validate: () throws -> Void) throws {
    try check()
    switch read() {
    case .blocked: throw Refusal("occluded")
    case .ancestor:
      try check()
      pause()
      try check()
      guard read() == .field else { throw Refusal("occluded") }
    case .field: break
    }
    try check()
    try validate()
    try check()
    guard read() == .field else { throw Refusal("occluded") }
    try check()
  }

  /// Reach exactly the original top-level web area through layout groups.
  /// A nested web area, control, cycle or failed read invalidates the path.
  static func path<E: Equatable>(from field: E, to area: E, parent: (E) -> E?, group: (E) -> Bool) -> [E]? {
    var node = field, path = [E]()
    for _ in 0..<32 {
      guard let next = parent(node), next != field, !path.contains(next) else { return nil }
      if next == area { return path }
      guard group(next) else { return nil }
      path.append(next)
      node = next
    }
    return nil
  }

  typealias Document = LiveWebView.Document
  let field: AXUIElement
  let responder: AXUIElement
  let groups: [AXUIElement]
  let frame: CGRect
  let selection: NSRange

  private static func groups(_ field: AXUIElement, _ doc: Document) -> [AXUIElement]? {
    path(from:field,to:doc.area,parent:{ element($0,kAXParentAttribute) }, group:{ node in
      string(node,kAXRoleAttribute) == "AXGroup" && !Policy.protectedRole("AXGroup",string(node,kAXSubroleAttribute) ?? "")
    })
  }

  /// Distinct named fields in one form may each be addressed. Neither a
  /// duplicate handle nor two indistinguishable projected labels can bind.
  static func candidates<H: Hashable>(_ nodes: [LiveNode<H>], in bounds: CGRect) -> [LiveNode<H>] {
    let visible = nodes.filter {
      ActionCheck.textRoles.contains($0.role) && $0.recognized == nil
        && $0.frame.map { !$0.isEmpty && bounds.intersects($0) } == true
    }
    func name(_ node: LiveNode<H>) -> String {
      LiveText.clean(node.label).lowercased().split(whereSeparator: { $0.isWhitespace }).joined(separator:" ")
    }
    let labels = Dictionary(grouping:visible,by:name)
    let handles = Dictionary(grouping:visible,by:{ $0.handle })
    return visible.filter {
      $0.enabledRead == true && $0.value != nil && !Policy.protectedRole($0.role,$0.subrole)
        && !name($0).isEmpty && labels[name($0)]?.count == 1 && handles[$0.handle]?.count == 1
        && $0.frame.map { bounds.contains($0) } == true
    }
  }

  init?(document: Document, target: LiveNode<AXUIElement>, responder: AXUIElement?) {
    guard let responder, let frame = target.frame,
      target.focused == CFEqual(target.handle,responder),
      let text = target.value, let path = Self.groups(target.handle,document),
      let range = selectedRange(target.handle) else { return nil }
    let selection = NSRange(location:range.location,length:range.length)
    guard LiveFocusedEdit.validSelection(selection,in:text) else { return nil }
    self.field = target.handle
    self.responder = responder
    self.groups = path
    self.frame = frame
    self.selection = selection
  }

  func holds(_ document: Document, beforeFocus: Bool) -> Bool {
    guard LiveWebView.address(document.area)?.absoluteString.utf8.elementsEqual(document.page.address.utf8) == true,
      attr(document.area,"AXLoaded") as? Bool == true,
      rect(field) == frame, Self.groups(field,document) == groups else { return false }
    guard beforeFocus else { return true }
    guard let range = selectedRange(field) else { return false }
    return selection == NSRange(location:range.location,length:range.length)
  }
}
#endif
