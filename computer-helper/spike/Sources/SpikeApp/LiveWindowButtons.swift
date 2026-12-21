#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import ApplicationServices

/// A virtual menu can represent the three standard window buttons. Never
/// use it as an input target. Bind it to independent references on the
/// window and retain their identities and frames through approval.
struct LiveWindowButtons<H: Equatable>: Equatable {
  let window, ordinary, proxy: H
  let bounds, disabled, group, outline, bar: CGRect
  let children, buttons: [H]
  let frames: [CGRect]

  static func attached(to window: H, owner: H?, top: H?, parent: H?) -> Bool {
    owner == window && top == window && parent == window
  }

  init?(window: H, bounds: CGRect, children: [H], ordinary: H, disabled: CGRect, proxy: H,
    group: CGRect, buttons: [H], frames: [CGRect], outline: CGRect, bar: CGRect, unobstructed: Bool) {
    let handles = [window] + children + buttons
    guard unobstructed, children.count <= 64, ordinary != proxy, children.contains(ordinary),
      children.contains(proxy), buttons.count == 3, frames.count == 3,
      handles.indices.allSatisfy({ i in !handles.prefix(i).contains(handles[i]) }),
      ([bounds,disabled,group,outline,bar] + frames).allSatisfy({ r in
        !r.isEmpty && !r.isInfinite && r.minX.isFinite && r.minY.isFinite && r.maxX.isFinite && r.maxY.isFinite
      }), bounds.contains(group), bounds.contains(disabled), group.minX <= bounds.minX + 16,
      group.maxY <= bounds.minY + 38, disabled.maxY <= bounds.minY + 38, !group.intersects(disabled),
      [outline,bar].allSatisfy({ $0.minY >= group.maxY && $0.minY >= disabled.maxY && bounds.intersects($0) })
    else { return nil }
    let first = frames[0]
    let step = frames[1].minX - first.minX
    let pad = first.minY - group.minY
    guard first.width == first.height, (10...22).contains(first.width),
      (1...12).contains(step - first.width), (1...6).contains(pad),
      frames.indices.allSatisfy({ frames[$0] == first.offsetBy(dx:CGFloat($0)*step,dy:0) }),
      first.union(frames[2]).insetBy(dx:-pad,dy:-pad) == group else { return nil }
    self.window = window
    self.bounds = bounds
    self.children = children
    self.ordinary = ordinary
    self.disabled = disabled
    self.proxy = proxy
    self.group = group
    self.buttons = buttons
    self.frames = frames
    self.outline = outline
    self.bar = bar
  }
}

/// Keep only same-owner metadata. The auxiliary control surface, when
/// present, is immediately above the document among overlapping rows.
struct LiveListSurface: Equatable {
  let id: CGWindowID
  let layer: Int
  let frame: CGRect
  let alpha: Double

  init(id: CGWindowID, layer: Int, frame: CGRect, alpha: Double = 1) {
    self.id = id
    self.layer = layer
    self.frame = frame
    self.alpha = alpha
  }

  static func control(_ rows: [Self], window: CGWindowID, frame: CGRect, proxy: CGRect) -> Self? {
    guard frame.contains(proxy), let i = rows.firstIndex(where:{ $0.id == window }),
      let j = rows.firstIndex(where:{ $0.frame.intersects(frame) }), j < i else { return nil }
    let control = rows[j]
    guard control.id != window, control.id != 0, control.layer == 0, control.alpha == 1,
      control.frame == proxy.insetBy(dx:1,dy:1),
      rows.filter({ $0.id == control.id }).count == 1,
      clear(rows.enumerated().compactMap({ $0.offset == j ? nil : $0.element }),window:window,frame:frame)
    else { return nil }
    return control
  }

  static func clear(_ rows: [Self], window: CGWindowID, frame: CGRect) -> Bool {
    var found = false
    for row in rows {
      guard row.id != 0, !row.frame.isEmpty, !row.frame.isInfinite,
        row.frame.minX.isFinite, row.frame.minY.isFinite, row.frame.maxX.isFinite,
        row.frame.maxY.isFinite else { return false }
      if row.id == window {
        guard !found, row.layer == 0, row.alpha == 1, row.frame == frame else { return false }
        found = true
      } else if row.frame.intersects(frame) {
        return false
      }
    }
    return found
  }
}

struct LiveListChrome<H: Equatable>: Equatable {
  let bar: H
  let children: [H]
  let ordinary: H?
  let controls: LiveWindowButtons<H>?
  let surface: LiveListSurface?
}

extension LiveListChrome where H == AXUIElement {
  /// Neither missing children nor an unsupported AXExpanded proves
  /// that a menu is closed. Check the compositor separately.
  private static func surface(_ t: WindowTarget, proxy: CGRect) -> LiveListSurface? {
    guard let rows = CGWindowListCopyWindowInfo([.optionOnScreenOnly,.excludeDesktopElements],
      kCGNullWindowID) as? [[String:Any]] else { return nil }
    var surfaces = [LiveListSurface]()
    for row in rows {
      guard let owner = row[kCGWindowOwnerPID as String] as? pid_t else { return nil }
      if owner != t.app.processIdentifier { continue }
      guard let number = row[kCGWindowNumber as String] as? CGWindowID,
        let layer = row[kCGWindowLayer as String] as? Int,
        let alpha = row[kCGWindowAlpha as String] as? Double,
        let box = row[kCGWindowBounds as String] as? NSDictionary,
        let frame = CGRect(dictionaryRepresentation:box) else { return nil }
      surfaces.append(LiveListSurface(id:number,layer:layer,frame:frame,alpha:alpha))
    }
    return LiveListSurface.control(surfaces,window:t.windowID,frame:t.frame,proxy:proxy)
  }

  private static func virtual(_ node: H, in t: WindowTarget) -> Bool {
    guard same(element(node,kAXParentAttribute),t.window), actions(node) == ["AXPress","AXShowMenu"]
    else { return false }
    for key in ["AXWindow","AXTopLevelUIElement","AXChildren","AXVisibleChildren","AXExpanded",
      "AXSubrole","AXValue","AXMenu","AXURL","AXSelected"] {
      if let end = Thread.current.threadDictionary["axDeadline"] as? Double,
        ProcessInfo.processInfo.systemUptime >= end { return false }
      var out: CFTypeRef?
      let reply = AXUIElementCopyAttributeValue(node,key as CFString,&out)
      switch key {
      case "AXWindow","AXTopLevelUIElement","AXChildren": guard reply == .noValue else { return false }
      default: guard reply == .attributeUnsupported || reply == .noValue else { return false }
      }
    }
    return true
  }

  static func read(_ t: WindowTarget, outline: H, bar: H, children: [H]) -> Self? {
    let owner = t.app.processIdentifier
    guard children.count <= 64, pid(bar) == owner, same(element(bar,kAXWindowAttribute),t.window),
      string(bar,kAXRoleAttribute) == "AXList" else { return nil }
    var proxy: H?, ordinary: H?
    for node in children {
      guard pid(node) == owner, let role = string(node,kAXRoleAttribute) else { return nil }
      guard role == "AXMenuButton" else { continue }
      guard let enabled = attr(node,kAXEnabledAttribute) as? Bool,
        attr(node,kAXFocusedAttribute) as? Bool == false, let box = rect(node),
        !box.isEmpty, t.frame.contains(box), box.maxY <= t.frame.minY+38 else { return nil }
      if enabled {
        guard proxy == nil, virtual(node,in:t) else { return nil }
        proxy = node
      } else {
        guard ordinary == nil, same(element(node,kAXParentAttribute),t.window),
          (attr(node,kAXChildrenAttribute) as? [H])?.isEmpty == true else { return nil }
        ordinary = node
      }
    }
    guard let proxy else { return Self(bar:bar,children:children,ordinary:ordinary,controls:nil,surface:nil) }
    guard let ordinary, let disabled = rect(ordinary), let group = rect(proxy),
      let pane = rect(outline), let path = rect(bar) else { return nil }
    var buttons = [H](), frames = [CGRect]()
    for key in ["AXCloseButton","AXMinimizeButton","AXFullScreenButton"] {
      guard let button = element(t.window,key), pid(button) == owner,
        string(button,kAXRoleAttribute) == "AXButton", string(button,kAXSubroleAttribute) == key,
        LiveWindowButtons.attached(to:t.window,owner:element(button,kAXWindowAttribute),
          top:element(button,kAXTopLevelUIElementAttribute),parent:element(button,kAXParentAttribute)),
        let bounds = rect(button) else { return nil }
      buttons.append(button)
      frames.append(bounds)
    }
    guard let auxiliary = surface(t,proxy:group),
      let controls = LiveWindowButtons(window:t.window,bounds:t.frame,children:children,
      ordinary:ordinary,disabled:disabled,proxy:proxy,group:group,buttons:buttons,frames:frames,
      outline:pane,bar:path,unobstructed:true) else { return nil }
    return Self(bar:bar,children:children,ordinary:ordinary,controls:controls,surface:auxiliary)
  }
}
#endif
