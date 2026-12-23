#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// Pin the nearest native form/search landmark and both paths beneath it.
/// A page-wide pair of unique labels is insufficient. The button must be
/// a direct sibling of the field (or its layout branch), with no third
/// branch at their junction. Never cross another landmark on either path.
struct LiveSearchOwner<H: Equatable>: Equatable {
  private let fieldPath, buttonPath, branches: [H]
  private let landmark: String

  init?(field: H, button: H, area: H, parent: (H) -> H?, group: (H) -> String?,
    children: (H) -> [H]?) {
    func path(_ start: H) -> ([H],String)? {
      var current = start, path: [H] = []
      for _ in 0..<16 {
        guard let next = parent(current), next != area, next != field, next != button,
          !path.contains(next), let role = group(next) else { return nil }
        path.append(next)
        if role == "AXLandmarkSearch" || role == "AXLandmarkForm" { return (path,role) }
        guard role.isEmpty else { return nil }
        current = next
      }
      return nil
    }
    guard field != button, let (left,name) = path(field), let (right,other) = path(button),
      name == other, let junction = right.first, let offset = left.firstIndex(of:junction),
      left.dropFirst(offset).elementsEqual(right), let pair = children(junction), pair.count == 2,
      pair.contains(button), pair.contains(offset == 0 ? field : left[offset-1]) else { return nil }
    fieldPath = left
    buttonPath = right
    branches = pair
    landmark = name
  }
}

extension LiveSearchOwner where H == AXUIElement {
  static func read(_ field: H, _ button: H, in area: H) -> Self? {
    let process = pid(area)
    guard process > 0, pid(field) == process, pid(button) == process,
      LiveWebView.topDocument(field,is:area), LiveWebView.topDocument(button,is:area) else { return nil }
    return Self(field:field,button:button,area:area,parent:{ element($0,kAXParentAttribute) },
      group:{ node in
        guard pid(node) == process, string(node,kAXRoleAttribute) == "AXGroup" else { return nil }
        switch readString(node,kAXSubroleAttribute) {
        case .failed: return nil
        case .empty: return ""
        case .value(let role): return role
        }
      },children:{ attr($0,kAXChildrenAttribute) as? [AXUIElement] })
  }
}

/// Private native identities. An edit can reveal a clear button and shorten
/// its field. Once observed after the edit, even that width is frozen.
struct LiveSearchForm<H: Equatable>: Equatable {
  struct Control: Equatable {
    let handle: H
    let exact: LiveExact
    let frame: CGRect
    let actions: [String]
    let focused: Bool

    init?(_ node: LiveNode<H>, in bounds: CGRect) {
      guard node.enabled, node.enabledRead == true, node.recognized == nil,
        !Policy.protectedRole(node.role,node.subrole),
        let box = node.frame, !box.isEmpty, !box.isInfinite, bounds.contains(box) else { return nil }
      handle = node.handle
      frame = box
      actions = node.actions
      focused = node.focused
      exact = LiveExact(role:node.role,subrole:node.subrole,label:node.label,value:node.value,
        enabled:node.enabledRead,title:node.titleRead,description:node.descriptionRead,
        subroleReadable:node.subroleReadable)
    }
  }
  let field, button: Control
  let owner: LiveSearchOwner<H>

  init?(_ nodes: [LiveNode<H>], bounds: CGRect, owner: (H,H) -> LiveSearchOwner<H>?) {
    let fields = nodes.filter { $0.role == "AXSearchField" ||
      (["AXTextField","AXTextArea","AXComboBox"].contains($0.role) && $0.label.lowercased() == "search") }
    let buttons = nodes.filter { $0.role == "AXButton" && $0.label.lowercased() == "search" }
    guard fields.count == 1, buttons.count == 1, let field = Control(fields[0],in:bounds),
      let button = Control(buttons[0],in:bounds), button.actions.contains(kAXPressAction),
      field.handle != button.handle, field.exact.value != nil,
      !field.frame.intersects(button.frame),
      let binding = owner(field.handle,button.handle) else { return nil }
    self.owner = binding
    self.field = field
    self.button = button
  }

  /// The local Host needs the two roles, their geometry and fresh refs.
  /// The original query and the page title stay here. Only after editing
  /// may the Host see the exact value it just asked us to write.
  func privateProjection(_ nodes: [LiveNode<H>], view: UInt64, scene: UInt64, app: String,
    geometry: LiveGeometry, after: String?, blankHome: Bool = false) -> (LiveObservation,[String:LiveEntry<H>])? {
    let pair = nodes.filter { $0.handle == field.handle || $0.handle == button.handle }
    guard pair.count == 2, let input = pair.first(where:{ $0.handle == field.handle }),
      let submit = pair.first(where:{ $0.handle == button.handle }),
      Control(input,in:geometry.windowFrame) == field, Control(submit,in:geometry.windowFrame) == button,
      let value = input.value, value.isEmpty == blankHome, !blankHome || after == nil, value.utf16.count <= 120,
      LiveText.clean(value).utf16.elementsEqual(value.utf16),
      after == nil || after?.utf16.elementsEqual(value.utf16) == true else { return nil }
    let visible = pair.map { native in
      var node = native
      node.value = native.handle == field.handle ? after : nil
      node.label = "Search"
      return node
    }
    let (projection,_) = LiveObservationBuilder.build(view:view,scene:scene,app:app,windowTitle:"",
      geometry:geometry,nodes:visible,image:nil)
    let (_,entries) = LiveObservationBuilder.build(view:view,scene:scene,app:app,windowTitle:"",
      geometry:geometry,nodes:pair,image:nil)
    guard entries.count == 2, projection.elements.count == 2 else { return nil }
    return (projection,entries)
  }

  func follows(_ before: Self, query: String) -> Bool {
    !query.isEmpty && query.count <= 120 && LiveText.clean(query).utf16.elementsEqual(query.utf16)
      && owner == before.owner && field.focused && !button.focused && field.handle == before.field.handle
      && field.exact.sameKind(before.field.exact) && field.actions == before.field.actions
      && field.exact.value == Array(query.utf16) && field.frame.origin == before.field.frame.origin
      && field.frame.height == before.field.frame.height && field.frame.width <= before.field.frame.width
      && button.handle == before.button.handle && button.exact == before.button.exact
      && button.actions == before.button.actions && button.frame == before.button.frame
  }
}

extension LiveSearchForm where H == AXUIElement {
  init?(_ nodes: [LiveNode<H>], in document: LiveWebView.Document) {
    self.init(nodes,bounds:document.bounds,owner:{ LiveSearchOwner.read($0,$1,in:document.area) })
  }

  func stillOwned(in area: H) -> Bool {
    LiveSearchOwner.read(field.handle,button.handle,in:area) == owner
  }
}
#endif
