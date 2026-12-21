#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// The search control is a precondition, never an input surface. Its
/// handle, contents, range and ancestry stay inside the native helper.
struct LiveSearchPeer<H> {
  let node: LiveNode<H>
  let parent: H
  let landmark: Bool
  let attributes: LiveEditAttributes

  init?(field: LiveNode<H>, nodes: [LiveNode<H>], tree: LiveEditScene<H>.Tree, frame: CGRect,
    same: (H,H) -> Bool) {
    let inputs = tree.filter { ActionCheck.textRoles.contains($0.role) }
    let others = nodes.filter { ActionCheck.textRoles.contains($0.role) && !$0.focused }
    guard inputs.count == 2, others.count == 1, let peer = others.first, field.focused,
      field.subrole != "AXSearchField", !same(peer.handle,field.handle),
      ["AXSearchField","AXTextField","AXComboBox"].contains(peer.role),
      !Policy.protectedRole(peer.role,peer.subrole), peer.enabled, peer.enabledRead == true,
      let value = peer.value, let bounds = peer.frame, !bounds.isEmpty, frame.contains(bounds),
      let box = field.frame, !bounds.intersects(box),
      let index = tree.firstIndex(where:{ same($0.handle,peer.handle) }), index > 0,
      tree.filter({ same($0.handle,peer.handle) }).count == 1,
      inputs.contains(where:{ same($0.handle,field.handle) && $0.role == field.role && $0.subrole == field.subrole }),
      let page = tree.first(where:{ $0.role == "AXWebArea" }), tree.filter({ $0.role == "AXWebArea" }).count == 1,
      let ancestor = tree[..<index].last(where:{ $0.depth <= page.depth }), same(ancestor.handle,page.handle),
      let container = tree[..<index].last(where:{ $0.depth < tree[index].depth }),
      container.depth + 1 == tree[index].depth,
      tree[index].role == peer.role, tree[index].subrole == peer.subrole,
      tree[index].attributes.hasExactValue(value)
    else { return nil }
    let semantic = container.role == "AXGroup" && container.subrole == "AXLandmarkSearch"
    guard peer.role == "AXSearchField" || peer.subrole == "AXSearchField" || semantic else { return nil }
    self.node = peer
    self.parent = container.handle
    self.landmark = semantic
    self.attributes = tree[index].attributes
  }

  func matches(_ live: LiveEditAttributes?, focused: Bool?, role: String?, subrole: String?,
    frame: CGRect?, parent: H?, landmark: Bool, same: (H,H) -> Bool) -> Bool {
    guard focused == false, let parent, same(self.parent,parent), self.landmark == landmark,
      role == node.role, subrole == node.subrole, frame == node.frame, live == attributes else { return false }
    return true
  }
}

extension LiveSearchPeer where H == AXUIElement {
  func holds(page: H, owner: pid_t) -> Bool {
    let peer = node.handle
    var remaining = 65536
    var writable = DarwinBoolean(false)
    guard let bounds = node.frame, let pageFrame = rect(page), pageFrame.contains(bounds),
      pid(peer) == owner, pid(page) == owner, LiveWebView.topDocument(peer,is:page),
      let container = element(peer,kAXParentAttribute), pid(container) == owner,
      AXUIElementIsAttributeSettable(peer,kAXValueAttribute as CFString,&writable) == .success,
      writable.boolValue else { return false }
    let semantic = string(container,kAXRoleAttribute) == "AXGroup" && string(container,kAXSubroleAttribute) == "AXLandmarkSearch"
    let subrole: String
    switch readString(peer,kAXSubroleAttribute) {
    case .failed: return false
    case .empty: subrole = ""
    case .value(let text): subrole = text
    }
    return matches(LiveEditAttributes.read(peer,remaining:&remaining,identify:true,requiringUnfocused:true),
      focused:attr(peer,kAXFocusedAttribute) as? Bool, role:string(peer,kAXRoleAttribute),subrole:subrole,
      frame:rect(peer),parent:container,landmark:semantic,same:{ CFEqual($0,$1) })
  }
}
#endif
