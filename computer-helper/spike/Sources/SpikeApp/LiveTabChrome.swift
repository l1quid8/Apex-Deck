#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// Only the browser's own native tab strip. A web page cannot supply any
/// part of this path, even when it projects controls with native roles.
struct LiveTabChrome {
  typealias Strip = LiveTabStrip<AXUIElement>
  let group: AXUIElement
  let frame: CGRect
  let strip: Strip
  private let surface: AXUIElement
  private let metrics: Bool
  private let windows: LiveTabWindows<AXUIElement>
  private let tabCount: Int?
  var button: Strip.Button { strip.buttons[strip.target] }

  func sameInventory(_ other: Self) -> Bool {
    same(group,other.group) && frame == other.frame && metrics == other.metrics
      && same(surface,other.surface) && windows.matches(other.windows,afterPress:false)
      && strip.sameSource(other.strip)
  }

  static func grew(_ prior: CGRect, to current: CGRect) -> Bool {
    // The native group can grow horizontally inside the same verified
    // window. Both snapshots independently bound every tab to the strip.
    prior.origin == current.origin && prior.height == current.height && current.width >= prior.width
      && !prior.isEmpty && !current.isInfinite && current.width.isFinite
  }

  func loadedSameTab(_ other: Self) -> Bool {
    same(group,other.group) && frame == other.frame && metrics == other.metrics
      && same(surface,other.surface) && windows.matches(other.windows,afterPress:true)
      && strip.loadedSameTab(other.strip)
  }

  func addedOne(_ other: Self) -> Bool {
    same(group,other.group) && Self.grew(frame,to:other.frame) && metrics == other.metrics
      && windows.matches(other.windows,afterPress:true) && strip.openedOne(other.strip)
  }

  func matches(_ candidate: Self, afterPress: Bool) -> Bool {
    CFEqual(group,candidate.group) && frame == candidate.frame && metrics == candidate.metrics
      && CFEqual(surface,candidate.surface)
      && windows.matches(candidate.windows,afterPress:afterPress)
      && strip.matches(candidate.strip,afterPress:afterPress)
  }

  private static func children(_ node: AXUIElement) -> [AXUIElement]? {
    var raw: CFTypeRef?
    switch AXUIElementCopyAttributeValue(node,kAXChildrenAttribute as CFString,&raw) {
    case .success: return raw as? [AXUIElement]
    case .noValue,.attributeUnsupported: return []
    default: return nil
    }
  }

  private static func uniqueGroup(_ window: AXUIElement, owner: pid_t, area: AXUIElement) -> AXUIElement? {
    var stack = [window]
    var found: AXUIElement?
    var count = 0
    var page = false
    while let current = stack.popLast() {
      count += 1
      guard count <= 512, let role = string(current,kAXRoleAttribute),
        pid(current) == owner else { return nil }
      switch role {
      case "AXWebArea":
        guard !page, CFEqual(area,current) else { return nil }
        page = true
      case kAXTabGroupRole:
        guard found == nil else { return nil }
        found = current
      case "AXSheet", "AXDialog", "AXMenu", "AXPopover": return nil
      default:
        guard let next = children(current), count + stack.count + next.count <= 512 else { return nil }
        stack += next
      }
    }
    return page ? found : nil
  }

  private static func button(_ tab: AXUIElement, group: AXUIElement, owner: pid_t,
    window: AXUIElement, bounds: CGRect) -> Strip.Button? {
    let names = [kAXRoleAttribute,kAXSubroleAttribute,kAXTitleAttribute,kAXDescriptionAttribute,
      kAXSelectedAttribute,kAXValueAttribute,kAXEnabledAttribute,kAXParentAttribute,kAXWindowAttribute]
    var result: CFArray?
    var actions: CFArray?
    guard pid(tab) == owner, let frame = rect(tab), bounds.contains(frame),
      AXUIElementCopyActionNames(tab,&actions) == .success,
      (actions as? [String])?.contains(kAXPressAction) == true,
      AXUIElementCopyMultipleAttributeValues(tab,names as CFArray,[],&result) == .success,
      let v = result as? [AnyObject], v.count == names.count,
      v[0] as? String == kAXRadioButtonRole, v[1] as? String == "AXTabButton",
      let title = v[2] as? String, let description = v[3] as? String,
      title.utf16.elementsEqual(description.utf16),
      CFGetTypeID(v[4]) == CFBooleanGetTypeID(), let selected = v[4] as? Bool,
      let value = v[5] as? NSNumber, value == NSNumber(value:selected ? 1 : 0),
      CFGetTypeID(v[6]) == CFBooleanGetTypeID(), v[6] as? Bool == true,
      CFGetTypeID(v[7]) == AXUIElementGetTypeID(), CFEqual(v[7],group),
      CFGetTypeID(v[8]) == AXUIElementGetTypeID(), CFEqual(v[8],window) else { return nil }
    return .init(handle:tab,label:title,selected:selected,frame:frame)
  }

  static func read(goal: LiveTabTitle?, owner: pid_t, window: AXUIElement, area: AXUIElement, metrics: Bool) -> Self? {
    let root = AXUIElementCreateApplication(owner)
    guard same(element(root,kAXFocusedWindowAttribute),window),
      attr(window,kAXModalAttribute) as? Bool == false,
      let title = string(area,kAXTitleAttribute), attr(area,"AXLoaded") as? Bool == true,
      let group = uniqueGroup(window,owner:owner,area:area), same(element(group,kAXWindowAttribute),window),
      let frame = rect(group), let bounds = rect(window), bounds.contains(frame),
      let page = rect(area), !frame.intersects(page),
      let windows = LiveTabWindows.capture(app:root,main:window,owner:owner,strip:frame,allowHelp:metrics),
      let tabs = children(group), ((goal == nil ? 1 : 2)...64).contains(tabs.count) else { return nil }
    let buttons = tabs.compactMap { button($0,group:group,owner:owner,window:window,bounds:frame) }
    guard buttons.count == tabs.count,
      let strip = Strip(goal:goal,buttons:buttons,pageTitle:title,metrics:metrics),
      same(element(root,kAXFocusedWindowAttribute),window),
      string(area,kAXTitleAttribute)?.utf16.elementsEqual(title.utf16) == true,
      let surface = visible(group,strip.buttons[strip.target],owner:owner,window:window,frame:frame,metrics:metrics)
    else { return nil }
    if let expected = goal?.tabCount {
      // Refuse a partial array even when its length happens to agree with
      // the request. Confirm the group still owns the same ordered children.
      guard LiveInventoryCount.recheck(expected,owner:group,attribute:kAXChildrenAttribute,
        original:tabs,ordered:true) else { return nil }
    }
    return Self(group:group,frame:frame,strip:strip,surface:surface,metrics:metrics,windows:windows,
      tabCount:goal?.tabCount)
  }

  /// A signed browser can expose an inert, coextensive peer as the
  /// surface of its tab strip. This can corroborate visibility only. It
  /// never authorizes a coordinate click or a press on that peer.
  private static func visible(_ group: AXUIElement, _ button: Strip.Button, owner: pid_t,
    window: AXUIElement, frame: CGRect, metrics: Bool) -> AXUIElement? {
    let x = Float(button.frame.midX), y = Float(button.frame.midY)
    var local: AXUIElement?, global: AXUIElement?
    guard AXUIElementCopyElementAtPosition(AXUIElementCreateApplication(owner),x,y,&local) == .success,
      AXUIElementCopyElementAtPosition(AXUIElementCreateSystemWide(),x,y,&global) == .success,
      let hit = local, same(hit,global), pid(hit) == owner, same(element(hit,kAXWindowAttribute),window)
    else { return nil }
    if CFEqual(hit,button.handle) { return hit }
    var actions: CFArray?
    guard metrics, string(hit,kAXRoleAttribute) == kAXGroupRole, rect(hit) == frame,
      let parent = element(group,kAXParentAttribute), same(element(hit,kAXParentAttribute),parent),
      let pair = children(parent), pair.count == 2, pair.contains(group), pair.contains(hit),
      (attr(hit,kAXChildrenAttribute) as? [AXUIElement])?.isEmpty == true,
      AXUIElementCopyActionNames(hit,&actions) == .success, (actions as? [String])?.isEmpty == true
    else { return nil }
    for key in [kAXTitleAttribute,kAXDescriptionAttribute,kAXHelpAttribute,kAXValueAttribute,kAXIdentifierAttribute,kAXURLAttribute] {
      var value: CFTypeRef?
      switch AXUIElementCopyAttributeValue(hit,key as CFString,&value) {
      case .success: guard value as? String == "" else { return nil }
      case .noValue,.attributeUnsupported: break
      default: return nil
      }
    }
    return hit
  }

  func selectedReady(owner: pid_t, window: AXUIElement) -> Bool {
    guard strip.selected == strip.target, button.selected,
      let state = LiveTabWindows.capture(app:AXUIElementCreateApplication(owner),main:window,owner:owner,
        strip:frame,allowHelp:false), windows.matches(state,afterPress:false),
      rect(group) == frame, let fresh = Self.button(button.handle,group:group,owner:owner,window:window,bounds:frame),
      fresh.selected, fresh.frame == button.frame, fresh.label.utf16.elementsEqual(button.label.utf16)
    else { return false }
    return LiveInventoryCount.recheck(strip.buttons.count,owner:group,attribute:kAXChildrenAttribute,
      original:strip.buttons.map(\.handle),ordered:true)
  }

  /// Never click a point or substitute the strip or any ancestor. The
  /// event goes only to the original, still-unselected AXTabButton.
  func ready(owner: pid_t, window: AXUIElement) -> Bool {
    let root = AXUIElementCreateApplication(owner)
    guard let state = LiveTabWindows.capture(app:root,main:window,owner:owner,strip:frame,allowHelp:metrics),
      windows.matches(state,afterPress:false),
      rect(group) == frame, same(surface,Self.visible(group,button,owner:owner,window:window,frame:frame,metrics:metrics)),
      let fresh = Self.button(button.handle,group:group,owner:owner,window:window,bounds:frame),
      !fresh.selected, fresh.frame == button.frame, fresh.label.utf16.elementsEqual(button.label.utf16)
    else { return false }
    if let tabCount {
      return LiveInventoryCount.recheck(tabCount,owner:group,attribute:kAXChildrenAttribute,
        original:strip.buttons.map(\.handle),ordered:true)
    }
    return true
  }
}
#endif
