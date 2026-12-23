#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

enum LiveFocusTransfer {
  enum Responder { case original, field, other }
  struct Sample {
    let responder: Responder
    let focused: Bool?
    let state: ApexDriver.State
  }

  /// Finish the slow recipient reads before confirming the original
  /// responder. A focus change during that work revokes the transfer.
  static func authorizeDraft(check: () throws -> Void, route: () -> Bool, original: () -> Bool,
    now: () -> Double = { ProcessInfo.processInfo.systemUptime }) throws {
    let deadline = min(now()+0.10,Thread.current.threadDictionary["axDeadline"] as? Double ?? .infinity)
    try check()
    guard now() < deadline, route() else { throw Refusal("field_changed") }
    try check()
    guard now() < deadline, original() else { throw Refusal("field_focus_changed") }
    try check()
    guard now() < deadline else { throw Refusal("field_focus_changed") }
  }

  static func originalButton(_ button: AXUIElement, window: AXUIElement, root: AXUIElement) -> Bool {
    let keys = [kAXFocusedWindowAttribute,kAXFocusedUIElementAttribute]
    var result: CFArray?
    guard let end = Thread.current.threadDictionary["axDeadline"] as? Double else { return false }
    let remaining = end - ProcessInfo.processInfo.systemUptime
    guard remaining >= 0.001, AXUIElementSetMessagingTimeout(root,Float(min(0.10,remaining))) == .success,
      AXUIElementCopyMultipleAttributeValues(root,keys as CFArray,[],&result) == .success,
      let nodes = result as? [AnyObject], nodes.count == 2, CFEqual(nodes[0],window), CFEqual(nodes[1],button)
    else { return false }
    return true
  }

  static func wait(value: [UInt16], selection: NSRange, until: Double? = nil,
    allowEndOnLanding: Bool = false, read: () -> Sample?,
    check: () throws -> Void, now: () -> Double = { ProcessInfo.processInfo.systemUptime },
    pause: () -> Void = { Thread.sleep(forTimeInterval:0.006) }) throws {
    // A successful AXFocused write can return while the previous responder
    // still owns focus. Wait only for this one transfer, never to recover it.
    let deadline = min(until ?? .infinity,now() + 0.1)
    for _ in 0..<18 {
      try check()
      guard now() < deadline else { break }
      let sample = read()
      try check()
      guard now() < deadline, let sample,
        sample.state.value.utf16.elementsEqual(value) else { throw Refusal("field_focus_changed") }
      switch (sample.responder,sample.focused) {
      case (.field,true?):
        guard sample.state.selection == selection || (allowEndOnLanding && selection == NSRange(location:0,length:0)
          && sample.state.selection == NSRange(location:value.count,length:0)) else {
          throw Refusal("field_focus_changed")
        }
        return
      case (.original,false?) where sample.state.selection == selection: pause()
      default: throw Refusal("field_focus_changed")
      }
    }
    throw Refusal("field_focus_changed")
  }
}

/// Read these three properties in the same AX call after the slower
/// ownership and focus checks. A lost responder must not get a key.
enum LiveFocusedEdit {
  static func validSelection(_ selection: NSRange, in value: String) -> Bool {
    guard selection.location >= 0, selection.length >= 0,
      selection.location <= value.utf16.count, selection.length <= value.utf16.count - selection.location,
      let range = Range(selection, in:value), NSRange(range, in:value) == selection,
      value.indices.contains(range.lowerBound) || range.lowerBound == value.endIndex,
      value.indices.contains(range.upperBound) || range.upperBound == value.endIndex else { return false }
    return true
  }

  static func read(_ field: AXUIElement, proveSelection: Bool = false, binding: LiveFieldBinding? = nil) -> ApexDriver.State? {
    guard let snapshot = snapshot(field,proveSelection:proveSelection,binding:binding), snapshot.focused else { return nil }
    return snapshot.state
  }

  static func snapshot(_ field: AXUIElement, proveSelection: Bool = false, binding: LiveFieldBinding? = nil)
    -> (state:ApexDriver.State,focused:Bool)? {
    guard let items = batch(field,proveSelection:proveSelection,binding:binding) else { return nil }
    if let binding {
      return boundField(items,binding:binding,proveSelection:proveSelection).map { ($0,true) }
    }
    if proveSelection { return boundSelection(items).map { ($0,true) } }
    return decode(items)
  }

  private static func batch(_ field: AXUIElement, proveSelection: Bool, binding: LiveFieldBinding?) -> [AnyObject]? {
    var result: CFArray?
    var names = [kAXValueAttribute,kAXSelectedTextRangeAttribute,kAXFocusedAttribute]
    if proveSelection { names += [kAXSelectedTextAttribute,kAXSelectedTextRangesAttribute] }
    if binding != nil { names += ["AXDOMIdentifier",kAXEnabledAttribute] }
    // This batched call bypasses attr(). Do not start another full AX
    // timeout when only a fraction of the focus transfer budget remains.
    let deadline = Thread.current.threadDictionary["axDeadline"] as? Double
    if let deadline {
      let remaining = deadline - ProcessInfo.processInfo.systemUptime
      guard remaining >= 0.001,
        AXUIElementSetMessagingTimeout(field,Float(min(remaining,0.1))) == .success,
        ProcessInfo.processInfo.systemUptime < deadline else { return nil }
    }
    guard AXUIElementCopyMultipleAttributeValues(field,names as CFArray,[],&result) == .success,
      deadline.map({ ProcessInfo.processInfo.systemUptime < $0 }) ?? true,
      let items = result as? [AnyObject] else { return nil }
    return items
  }

  static func transfer(_ field: AXUIElement, binding: LiveFieldBinding) -> (state:ApexDriver.State,focused:Bool)? {
    guard let items = batch(field,proveSelection:false,binding:binding) else { return nil }
    return transferState(items,binding:binding)
  }

  static func transferState(_ items: [AnyObject], binding: LiveFieldBinding) -> (state:ApexDriver.State,focused:Bool)? {
    guard items.count == 5, binding.state.supportsFocusTransfer,
      binding.matches(items[3] as? String), CFGetTypeID(items[4]) == CFBooleanGetTypeID(),
      (items[4] as? Bool) == true, let read = decode(Array(items.prefix(3))),
      binding.state.permits(value:read.state.value,selection:read.state.selection) else { return nil }
    return read
  }

  // All attributes come from a single AX call. No identifier
  // lookup may follow the comparison of the expected bytes and caret.
  static func boundField(_ items: [AnyObject], binding: LiveFieldBinding, proveSelection: Bool = false) -> ApexDriver.State? {
    let offset = proveSelection ? 5 : 3
    guard items.count == offset + 2, binding.matches(items[offset] as? String),
      CFGetTypeID(items[offset+1]) == CFBooleanGetTypeID(), (items[offset+1] as? Bool) == true else { return nil }
    let snapshot = Array(items.prefix(offset))
    return proveSelection ? boundSelection(snapshot) : focusedState(snapshot)
  }

  /// A primary range alone is insufficient when an editor supports
  /// multiple cursors. Require a matching singleton and the same bytes.
  static func boundSelection(_ items: [AnyObject]) -> ApexDriver.State? {
    guard items.count == 5, let state = focusedState(Array(items.prefix(3))),
      let selected = items[3] as? String, let ranges = items[4] as? [AnyObject], ranges.count == 1,
      let only = ranges.first, CFGetTypeID(only) == AXValueGetTypeID() else { return nil }
    let value = only as! AXValue
    var span = CFRange()
    guard AXValueGetType(value) == .cfRange, AXValueGetValue(value,.cfRange,&span),
      span.location == state.selection.location, span.length == state.selection.length,
      span.length == 0 ? selected.isEmpty :
        LiveEditDocument.selected(state.value,range:state.selection,read:selected) else { return nil }
    return state
  }

  static func focusedState(_ items: [AnyObject]) -> ApexDriver.State? {
    guard let snapshot = decode(items), snapshot.focused else { return nil }
    return snapshot.state
  }

  static func decode(_ items: [AnyObject]) -> (state:ApexDriver.State,focused:Bool)? {
    guard items.count == 3, CFGetTypeID(items[2]) == CFBooleanGetTypeID(), let focused = items[2] as? Bool,
      let text = items[0] as? String, CFGetTypeID(items[1]) == AXValueGetTypeID() else { return nil }
    let ax = items[1] as! AXValue
    var range = CFRange()
    guard AXValueGetType(ax) == .cfRange, AXValueGetValue(ax,.cfRange,&range) else { return nil }
    let selection = NSRange(location:range.location,length:range.length)
    guard validSelection(selection,in:text) else { return nil }
    return (ApexDriver.State(value:text,selection:selection),focused)
  }
}

/// A focused local document can have a writable text area whose optional
/// description consistently returns AXError.failure. A file identity and a
/// matching error on a separate read are required for that case alone.
enum LiveEditDocument {
  static func acceptsReturn(window: AXUIElement, field: AXUIElement) -> Bool {
    quiet(window:window,field:field) && string(field,kAXSelectedTextAttribute) == ""
  }

  static func quiet(window: AXUIElement, field: AXUIElement) -> Bool {
    func absent(_ element: AXUIElement, _ name: String, unsupported: Bool = false) -> Bool {
      var result: CFTypeRef?
      let status = AXUIElementCopyAttributeValue(element,name as CFString,&result)
      return status == .noValue || (unsupported && status == .attributeUnsupported)
    }
    return string(window,kAXSubroleAttribute) == "AXStandardWindow"
      && attr(window,kAXMainAttribute) as? Bool == true && attr(window,kAXModalAttribute) as? Bool == false
      && absent(window,kAXDefaultButtonAttribute) && absent(window,kAXCancelButtonAttribute)
      && absent(window,"AXSheets",unsupported:true) && absent(field,"AXMarkedTextRange",unsupported:true)
      && absent(field,kAXExpandedAttribute,unsupported:true)
  }

  static func selected(_ value: String, range: NSRange, read: String?) -> Bool {
    guard range.length > 0, LiveFocusedEdit.validSelection(range,in:value), let read else { return false }
    return read.utf16.elementsEqual(value.utf16.dropFirst(range.location).prefix(range.length))
  }

  static func replaced(_ value: String, range: NSRange, with text: String, after: ApexDriver.State) -> Bool {
    guard range.length > 0, !text.isEmpty, LiveFocusedEdit.validSelection(range,in:value) else { return false }
    var expected = Array(value.utf16)
    expected.replaceSubrange(range.location..<NSMaxRange(range),with:text.utf16)
    return !expected.elementsEqual(value.utf16) && expected.elementsEqual(after.value.utf16)
      && after.selection == NSRange(location:range.location + text.utf16.count,length:0)
  }

  static func newlineMatches(_ value: String, selection: NSRange, after: ApexDriver.State) -> Bool {
    guard selection.length == 0, LiveFocusedEdit.validSelection(selection,in:value) else { return false }
    var expected = Array(value.utf16)
    expected.insert(10,at:selection.location)
    return after.selection == NSRange(location:selection.location + 1,length:0)
      && after.value.utf16.elementsEqual(expected)
  }

  static func identity(_ url: URL?, operation: String, role: String, parent: String,
    description: AXError, writable: Bool) -> [UInt8]? {
    guard ["insert","newline","selection","document"].contains(operation), role == "AXTextArea", parent == "AXScrollArea", writable,
      description == .failure, let url, url.isFileURL, url.path.hasPrefix("/"),
      url.host?.isEmpty != false, url.user == nil, url.password == nil, url.port == nil,
      url.fragment == nil, url.query == nil, !url.lastPathComponent.isEmpty else { return nil }
    return Array(url.absoluteString.utf8)
  }

  static func read(_ field: AXUIElement, window: AXUIElement, operation: String) -> [UInt8]? {
    guard ["insert","newline","selection","document"].contains(operation), let parent = element(field,kAXParentAttribute),
      same(element(field,kAXWindowAttribute),window),
      let document = attr(window,kAXDocumentAttribute) else { return nil }
    let url = (document as? URL) ?? (document as? String).flatMap(URL.init(string:))
    var ignored: CFTypeRef?
    let status = AXUIElementCopyAttributeValue(field,kAXDescriptionAttribute as CFString,&ignored)
    return identity(url, operation:operation, role:string(field,kAXRoleAttribute) ?? "",
      parent:string(parent,kAXRoleAttribute) ?? "", description:status,
      writable:LiveHelperBackend.writableWithoutEnabled(field))
  }
}

/// The projection omits containers, clipped controls and offscreen nodes.
/// They can still identify a recipient or a changed window. Retain their
/// native state only within this pending edit, never in the model payload.
struct LiveEditAttributes: Equatable {
  enum Value: Equatable {
    case absent(Int32), text([UInt16]), number(String), point(CGPoint), size(CGSize), range(Int,Int)
  }
  let values: [Value]
  let actions: [String]
  // Never included in the projected nodes or observation.
  var identifier: String? = nil

  private static let keys = [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute, kAXEnabledAttribute,
    kAXPositionAttribute, kAXSizeAttribute, kAXSelectedTextRangeAttribute, kAXPlaceholderValueAttribute]

  func selecting(from: NSRange, to: NSRange) -> Self? {
    // Only AXSelectedTextRange can differ after our own selection.
    guard let index = Self.keys.firstIndex(of:kAXSelectedTextRangeAttribute), values.count == Self.keys.count,
      values[index] == .range(from.location,from.length) else { return nil }
    var next = values
    next[index] = .range(to.location,to.length)
    return Self(values:next,actions:actions)
  }

  func hasExactValue(_ value: String) -> Bool {
    guard values.count == Self.keys.count, let index = Self.keys.firstIndex(of:kAXValueAttribute) else { return false }
    return values[index] == .text(Array(value.utf16))
  }

  static func read(_ element: AXUIElement, remaining: inout Int, identify: Bool = false,
    requiringUnfocused: Bool = false) -> Self? {
    var keys = identify ? Self.keys + ["AXDOMIdentifier"] : Self.keys
    if requiringUnfocused { keys.append(kAXFocusedAttribute) }
    var result: CFArray?
    guard AXUIElementCopyMultipleAttributeValues(element,keys as CFArray,[],&result) == .success,
      var items = result as? [AnyObject], items.count == keys.count else { return nil }
    if requiringUnfocused {
      let focused = items.removeLast()
      guard CFGetTypeID(focused) == CFBooleanGetTypeID(), (focused as? Bool) == false else { return nil }
    }
    var values: [Value] = []
    for item in items {
      if let text = item as? String {
        guard text.utf16.count <= remaining else { return nil }
        remaining -= text.utf16.count
        values.append(.text(Array(text.utf16)))
      } else if let number = item as? NSNumber {
        values.append(.number(number.stringValue))
      } else if CFGetTypeID(item) == AXValueGetTypeID() {
        let value = item as! AXValue
        switch AXValueGetType(value) {
        case .axError:
          var error = AXError.failure
          guard AXValueGetValue(value,.axError,&error), error == .attributeUnsupported || error == .noValue
            || (error == .failure && keys[values.count] == kAXDescriptionAttribute)
          else { return nil }
          values.append(.absent(error.rawValue))
        case .cgPoint:
          var point = CGPoint.zero
          guard AXValueGetValue(value,.cgPoint,&point), point.x.isFinite, point.y.isFinite else { return nil }
          values.append(.point(point))
        case .cgSize:
          var size = CGSize.zero
          guard AXValueGetValue(value,.cgSize,&size), size.width.isFinite, size.height.isFinite else { return nil }
          values.append(.size(size))
        case .cfRange:
          var range = CFRange()
          guard AXValueGetValue(value,.cfRange,&range) else { return nil }
          values.append(.range(range.location,range.length))
        default: return nil
        }
      } else { return nil }
    }
    var names: CFArray?
    guard AXUIElementCopyActionNames(element,&names) == .success, let actions = names as? [String] else { return nil }
    var identifier: String?
    if identify {
      switch values.removeLast() {
      case .absent: break
      case .text(let units):
        let decoded = String(decoding:units,as:UTF16.self)
        guard decoded.utf16.elementsEqual(units) else { return nil }
        identifier = decoded
      default: return nil
      }
    }
    return Self(values:values,actions:actions,identifier:identifier)
  }
}

/// Kept inside the helper. Never derive edit authority from cleaned strings,
/// numbered refs, or the apparent similarity of two pictures.
struct LiveEditScene<H> {
  typealias Tree = [(handle:H, role:String, subrole:String, depth:Int, attributes:LiveEditAttributes)]
  let window: H
  let id: CGWindowID
  let frame: CGRect
  let title: [UInt16]
  let epoch: UInt64
  let tree: Tree
  let nodes: [LiveNode<H>]
  let selection: NSRange
  let field: LiveNode<H>
  let document: [UInt8]?
  let binding: LiveFieldBinding?
  var awaitsDraftFocus: Bool { binding != nil && !field.focused }
  let searchPeer: LiveSearchPeer<H>?

  // The helper keeps the complete tree and checks both fields. The
  // conditional edit exposes only its destination to the Host.
  var exposedNodes: [LiveNode<H>] { binding == nil ? nodes : [field] }

  /// Our insertion may change the draft and decorations around it.
  /// It may never introduce a new input, subdocument or dialog. Refuse
  /// even hidden extra editors that were omitted from the projection.
  func holdsSearchInventory(_ fresh: Tree?, complete: Bool, same: (H,H) -> Bool) -> Bool {
    guard complete, let fresh, let peer = searchPeer, let binding, binding.state == .searchVisible,
      fresh.count <= LiveObservationBuilder.maxElements,
      !fresh.contains(where:{ Policy.protectedRole($0.role,$0.subrole)
        || ["AXSheet","AXPopover","AXMenu","AXDialog","AXDrawer"].contains($0.role) }),
      fresh.filter({ binding.matches($0.attributes.identifier) }).count == 1,
      let page = tree.first(where:{ $0.role == "AXWebArea" }) else { return false }
    let pages = fresh.filter { $0.role == "AXWebArea" }
    let inputs = fresh.filter { ActionCheck.textRoles.contains($0.role) }
    guard pages.count == 1, let current = pages.first, same(current.handle,page.handle),
      inputs.count == 2 else { return false }
    return inputs.contains(where:{ same($0.handle,field.handle) && field.role == $0.role && field.subrole == $0.subrole
        && binding.matches($0.attributes.identifier) })
      && inputs.contains(where:{ same($0.handle,peer.node.handle) && peer.node.role == $0.role
        && peer.node.subrole == $0.subrole && peer.attributes == $0.attributes })
  }

  /// Some native editors do not implement AXEnabled. An unreadable result,
  /// a disabled field, or only one writable property is insufficient.
  static func writableWithoutEnabled(status: AXError, settable: (Int) -> Bool) -> Bool {
    status == .attributeUnsupported && (0..<3).allSatisfy(settable)
  }

  init?(window: H, id: CGWindowID, frame: CGRect, title: String, epoch: UInt64, tree: Tree,
    nodes: [LiveNode<H>], selection: NSRange, complete: Bool, writableWithoutEnabled: Bool = false,
    document: [UInt8]? = nil, namedReplacement: Bool = false, binding: LiveFieldBinding? = nil,
    focusFromButtonFor: String? = nil, same: (H,H) -> Bool = { _,_ in false }) {
    let failures = tree.filter { $0.attributes.values.contains(.absent(AXError.failure.rawValue)) }
    if !failures.isEmpty || document != nil {
      guard document != nil, writableWithoutEnabled, failures.count == 1, failures.first?.role == "AXTextArea",
        !tree.contains(where:{ $0.role == "AXWebArea" }) else { return nil }
    }
    let fields = nodes.filter { ActionCheck.textRoles.contains($0.role) }
    let withSearch = binding?.state == .searchVisible
    let expected = withSearch ? 2 : 1
    guard complete, !tree.isEmpty, !frame.isEmpty, !nodes.isEmpty,
      tree.filter({ ActionCheck.textRoles.contains($0.role) }).count == expected,
      nodes.count <= LiveObservationBuilder.maxElements,
      nodes.allSatisfy({ $0.recognized == nil && !Policy.protectedRole($0.role, $0.subrole) }),
      fields.count == expected, let field = fields.first(where:{ !withSearch || $0.focused }),
      ["AXTextField", "AXTextArea"].contains(field.role),
      nodes.filter({ $0.focused }).count == 1, field.enabled,
      field.enabledRead == true || (field.enabledRead == nil && writableWithoutEnabled),
      let bounds = field.frame, !bounds.isEmpty, frame.contains(bounds),
      let value = field.value, LiveFocusedEdit.validSelection(selection,in:value)
    else { return nil }
    if let binding {
      guard field.focused || binding.state.canFocus(from:focusFromButtonFor),
        field.enabledRead == true, !namedReplacement, document == nil,
        !field.label.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty,
        binding.state.permits(value:value,selection:selection) else { return nil }
    }
    if withSearch {
      guard let peer = LiveSearchPeer(field:field,nodes:nodes,tree:tree,frame:frame,same:same) else { return nil }
      searchPeer = peer
    } else { searchPeer = nil }
    self.binding = binding
    if !field.focused {
      // Only an explicit replacement may request focus. The original
      // responder must also have a stable identity in this exact window.
      if let binding {
        let named = tree.filter { binding.matches($0.attributes.identifier) }
        guard named.count == 1, let destination = named.first, same(destination.handle,field.handle),
          field.role == "AXTextArea", tree.filter({ $0.role == "AXWebArea" }).count == 1 else { return nil }
      }
      guard namedReplacement || binding != nil, document == nil, field.enabledRead == true,
        !field.label.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty,
        let owner = nodes.first(where: { $0.focused }), owner.role == "AXButton",
        owner.enabledRead == true, let bounds = owner.frame, !bounds.isEmpty,
        frame.contains(bounds), !tree.contains(where: { ["AXSheet","AXPopover","AXMenu"].contains($0.role) })
      else { return nil }
    }
    self.window = window
    self.id = id
    self.frame = frame
    self.title = Array(title.utf16)
    self.epoch = epoch
    self.tree = tree
    self.nodes = nodes
    self.selection = selection
    self.field = field
    self.document = document
  }

  /// Before the first projection only, a lazy container may materialize.
  /// Require two equal complete reads within three tries. Neither a
  /// different field nor any visible change may become the new baseline.
  static func initial<T>(_ first: T, scene: (T) -> Self, read: () -> T?, same: (H,H) -> Bool) -> T? {
    guard let second = read() else { return nil }
    if scene(first).matches(scene(second),same:same) { return second }
    guard scene(first).searchPeer == nil,
      scene(first).sameProjection(scene(second),afterFocusing:false,selection:scene(first).selection,same:same),
      let third = read(), scene(second).matches(scene(third),same:same) else { return nil }
    return third
  }

  func matches(_ other: Self, afterFocusing: Bool = false, afterSelecting: NSRange? = nil, same: (H,H) -> Bool) -> Bool {
    if let afterSelecting {
      let end = field.value.map { NSRange(location:$0.utf16.count,length:0) }
      guard document != nil, !afterFocusing, selection.length == 0,
        afterSelecting.length > 0 || (afterSelecting == end && afterSelecting != selection),
        tree.filter({same($0.handle,field.handle)}).count == 1 else { return false }
    }
    guard sameProjection(other,afterFocusing:afterFocusing,selection:afterSelecting ?? selection,same:same),
      tree.count == other.tree.count else { return false }
    return zip(tree,other.tree).allSatisfy { a,b in
      guard same(a.handle,b.handle), a.role == b.role, a.subrole == b.subrole, a.depth == b.depth else { return false }
      if let afterSelecting, same(a.handle,field.handle) {
        return a.attributes.selecting(from:selection,to:afterSelecting) == b.attributes
      }
      return a.attributes == b.attributes
    }
  }

  private func sameProjection(_ other: Self, afterFocusing: Bool, selection: NSRange, same: (H,H) -> Bool) -> Bool {
    if afterFocusing {
      guard !field.focused, other.field.focused, same(field.handle,other.field.handle) else { return false }
    }
    guard id == other.id, same(window,other.window), frame == other.frame, title == other.title, document == other.document, binding == other.binding,
      epoch == other.epoch, selection == other.selection,
      nodes.count == other.nodes.count else { return false }
    func exact(_ n: LiveNode<H>) -> LiveExact {
      LiveExact(role:n.role, subrole:n.subrole, label:n.label, value:n.value, enabled:n.enabledRead,
        title:n.titleRead, description:n.descriptionRead, subroleReadable:n.subroleReadable)
    }
    return zip(nodes,other.nodes).allSatisfy { a,b in
      same(a.handle,b.handle) && a.frame == b.frame && (afterFocusing || a.focused == b.focused) && a.enabled == b.enabled
        && a.actions == b.actions && exact(a) == exact(b)
    }
  }
}
#endif
