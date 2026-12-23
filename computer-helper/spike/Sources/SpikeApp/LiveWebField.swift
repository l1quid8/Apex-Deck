#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// A page button may keep focus briefly after an approved edit asks
/// the browser to focus the field. It has no action or input authority.
struct LiveWebOrigin<H: Equatable>: Equatable {
  let handle: H
  let groups: [H]
  let frame: CGRect
  let exact: LiveExact
  let actions: [String]

  init?(_ nodes: [LiveNode<H>], focused: H, bounds: CGRect, groups: [H]?, noneditable: Bool) {
    let candidates = nodes.filter { $0.focused || $0.handle == focused }
    guard noneditable, let groups, candidates.count == 1, let node = candidates.first,
      node.handle == focused, node.focused, node.recognized == nil,
      node.enabledRead == true, node.enabled, node.role == "AXButton",
      !Policy.protectedRole(node.role,node.subrole), node.actions.contains("AXPress"),
      let frame = node.frame, !frame.isEmpty, !frame.isInfinite, bounds.contains(frame)
    else { return nil }
    self.handle = focused
    self.frame = frame
    self.groups = groups
    self.actions = node.actions
    self.exact = LiveExact(role:node.role,subrole:node.subrole,label:node.label,value:node.value,
      enabled:node.enabledRead,title:node.titleRead,description:node.descriptionRead,
      subroleReadable:node.subroleReadable)
  }
}

/// Kept inside one observed document. A web hit test can initially return
/// a viewport group. That group, including one with AXPress, can never be
/// the recipient of an edit. Only an exact field hit permits dispatch.
struct LiveWebField {
  enum Hit { case field, ancestor, blocked }

  struct Layout: Equatable {
    let frame: CGRect
    let selection: NSRange
  }

  /// A focus border can consume one point on the right. Some fields also move
  /// an initial caret to the end. Only bind this transition once, after our
  /// successful AX focus write and immediately before selecting the full value.
  static func pinReplacement(_ original: Layout, approved: [UInt16], transferred: Bool,
    read: () -> Layout?, direct: (CGRect) -> Bool, check: () throws -> Void,
    pause: () -> Void, deadline: Double = .infinity,
    now: () -> Double = { ProcessInfo.processInfo.systemUptime }) throws -> Layout {
    let text = String(decoding:approved,as:UTF16.self)
    guard text.utf16.elementsEqual(approved), LiveFocusedEdit.validSelection(original.selection,in:text)
    else { throw Refusal("field_changed") }
    func open() throws {
      try check()
      guard now() < deadline else { throw Refusal("field_focus_changed") }
    }
    func sample() throws -> Layout {
      try open()
      guard let now = read(), LiveFocusedEdit.validSelection(now.selection,in:text) else { throw Refusal("field_changed") }
      let a = original.frame, b = now.frame
      guard !a.isEmpty, !b.isEmpty, !a.isInfinite, !b.isInfinite,
        a.width > 0, b.width > 0, a.height > 0, b.height > 0, a.origin == b.origin, a.height == b.height,
        a.width == b.width || (transferred && b.width < a.width && a.width-b.width <= 1),
        now.selection == original.selection || (transferred && original.selection == NSRange(location:0,length:0)
          && now.selection == NSRange(location:approved.count,length:0)) else { throw Refusal("field_changed") }
      try open()
      guard direct(a) else { throw Refusal("occluded") }
      try open()
      guard a == b || direct(b) else { throw Refusal("occluded") }
      try open()
      return now
    }
    let current = try sample()
    pause()
    guard try sample() == current, read() == current else { throw Refusal("field_changed") }
    try open()
    return current
  }

  static func selectedAll(_ original: [UInt16], selected: String?) -> Bool {
    // For an empty field, the exact empty value and (0,0) range already
    // prove that no text can be selected. AX can omit AXSelectedText.
    guard let selected else { return original.isEmpty }
    return selected.utf16.elementsEqual(original)
  }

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
  private let origin: LiveWebOrigin<AXUIElement>?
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

  static func noneditable(_ element: AXUIElement) -> Bool {
    let deadline = Thread.current.threadDictionary["axDeadline"] as? Double
    return [kAXSelectedTextAttribute,kAXSelectedTextRangeAttribute,kAXValueAttribute].allSatisfy { key in
      if let deadline {
        let remaining = deadline - ProcessInfo.processInfo.systemUptime
        guard remaining >= 0.001,AXUIElementSetMessagingTimeout(element,Float(min(remaining,0.1))) == .success,
          ProcessInfo.processInfo.systemUptime < deadline else { return false }
      }
      var flag: DarwinBoolean = false
      return AXUIElementIsAttributeSettable(element,key as CFString,&flag) == .success && !flag.boolValue
        && (deadline.map { ProcessInfo.processInfo.systemUptime < $0 } ?? true)
    }
  }

  /// Never wait on browser chrome, an iframe, a different control, or a
  /// button first discovered after the focus request.
  func allowsWait(in document: Document) -> Bool {
    CFEqual(responder,document.area) || origin != nil
  }

  private func sameOrigin(_ document: Document) -> Bool {
    guard let origin else { return CFEqual(responder,document.area) }
    guard CFEqual(origin.handle,responder), pid(responder) == pid(document.area),
      rect(responder) == origin.frame, actions(responder) == origin.actions,
      Self.groups(responder,document) == origin.groups, Self.noneditable(responder) else { return false }
    let current = LiveHelperBackend.liveRead(responder)
    return current.readable && !current.secure && LiveHelperBackend.exactHolds(origin.exact,current.exact)
  }

  init?(document: Document, target: LiveNode<AXUIElement>, responder: AXUIElement?, nodes: [LiveNode<AXUIElement>]) {
    guard let responder, let frame = target.frame,
      target.focused == CFEqual(target.handle,responder),
      let text = target.value, let path = Self.groups(target.handle,document),
      let range = selectedRange(target.handle) else { return nil }
    let selection = NSRange(location:range.location,length:range.length)
    guard LiveFocusedEdit.validSelection(selection,in:text) else { return nil }
    self.field = target.handle
    self.responder = responder
    if !CFEqual(responder,document.area), !CFEqual(responder,target.handle),
      nodes.contains(where:{ $0.focused && $0.role == "AXButton" && CFEqual($0.handle,responder) }) {
      origin = LiveWebOrigin(nodes,focused:responder,bounds:document.bounds,
        groups:Self.groups(responder,document),noneditable:Self.noneditable(responder))
    } else { origin = nil }
    self.groups = path
    self.frame = frame
    self.selection = selection
  }

  /// Only called after one successful focus write to this field. A page
  /// can acknowledge that write before the focused element changes.
  func awaitFocus(in document: Document, window t: WindowTarget, units: [UInt16], until limit: Double,
    approved: () -> Bool, check: () throws -> Void) throws -> Layout {
    guard allowsWait(in:document) else { throw Refusal("field_focus_changed") }
    let root = AXUIElementCreateApplication(t.app.processIdentifier)
    var landing: Layout?
    try LiveFocusTransfer.wait(value:units,selection:selection,until:limit,allowEndOnLanding:true,read:{
      guard !t.app.isTerminated, t.app.launchDate == t.launch, t.app.isActive,
        windowNumber(t.window) == t.windowID, rect(t.window) == t.frame,
        same(element(root,kAXFocusedWindowAttribute),t.window),
        pid(field) == t.app.processIdentifier, pid(document.area) == t.app.processIdentifier,
        string(document.area,kAXRoleAttribute) == "AXWebArea",
        rect(document.area)?.intersection(t.frame) == document.bounds,
        approved(), let bounds = rect(field), holds(document,beforeFocus:false,pinned:bounds),
        let current = LiveFocusedEdit.snapshot(field), let focus = element(root,kAXFocusedUIElementAttribute)
      else { return nil }
      if CFEqual(focus,field) {
        landing = .init(frame:bounds,selection:current.state.selection)
        return .init(responder:.field,focused:current.focused,state:current.state)
      }
      guard CFEqual(focus,responder), bounds == frame, sameOrigin(document) else { return nil }
      return .init(responder:.original,focused:current.focused,state:current.state)
    },check:check)
    guard let landing else { throw Refusal("field_focus_changed") }
    return landing
  }

  func holds(_ document: Document, beforeFocus: Bool, pinned: CGRect? = nil) -> Bool {
    guard LiveWebView.address(document.area)?.absoluteString.utf8.elementsEqual(document.page.address.utf8) == true,
      attr(document.area,"AXLoaded") as? Bool == true,
      rect(field) == (beforeFocus ? frame : pinned ?? frame), Self.groups(field,document) == groups else { return false }
    guard beforeFocus else { return true }
    if origin != nil && !sameOrigin(document) { return false }
    guard let range = selectedRange(field) else { return false }
    return selection == NSRange(location:range.location,length:range.length)
  }
}
#endif
