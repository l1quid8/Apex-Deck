#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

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
        enabled:node.enabledRead,title:node.titleRead,description:node.descriptionRead)
    }
  }
  let field, button: Control

  init?(_ nodes: [LiveNode<H>], bounds: CGRect) {
    let fields = nodes.filter { $0.role == "AXSearchField" ||
      (["AXTextField","AXTextArea","AXComboBox"].contains($0.role) && $0.label.lowercased() == "search") }
    let buttons = nodes.filter { $0.role == "AXButton" && $0.label.lowercased() == "search" }
    guard fields.count == 1, buttons.count == 1, let field = Control(fields[0],in:bounds),
      let button = Control(buttons[0],in:bounds), button.actions.contains(kAXPressAction),
      field.handle != button.handle, field.exact.value != nil,
      !field.frame.intersects(button.frame) else { return nil }
    self.field = field
    self.button = button
  }

  func follows(_ before: Self, query: String) -> Bool {
    !query.isEmpty && query.count <= 120 && LiveText.clean(query).utf16.elementsEqual(query.utf16)
      && field.focused && !button.focused && field.handle == before.field.handle
      && field.exact.sameKind(before.field.exact) && field.actions == before.field.actions
      && field.exact.value == Array(query.utf16) && field.frame.origin == before.field.frame.origin
      && field.frame.height == before.field.frame.height && field.frame.width <= before.field.frame.width
      && button.handle == before.button.handle && button.exact == before.button.exact
      && button.actions == before.button.actions && button.frame == before.button.frame
  }
}
#endif
