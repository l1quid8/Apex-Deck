#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

struct LiveBlankPage: Equatable {
  let area: AXUIElement
  let address: String
  let bounds: CGRect

  private static func children(_ node: AXUIElement) -> [AXUIElement]? {
    var raw: CFTypeRef?
    switch AXUIElementCopyAttributeValue(node,kAXChildrenAttribute as CFString,&raw) {
    case .success: return raw as? [AXUIElement]
    case .attributeUnsupported, .noValue: return []
    default: return nil
    }
  }

  static func read(in t: WindowTarget, operation: LiveBlankAddress) -> Self? {
    let owner = t.app.processIdentifier
    let surface = LivePageTracker.document(t.window,isWebArea:{ node in
      guard pid(node) == owner, let role = string(node,kAXRoleAttribute),
        !["AXSheet","AXDrawer","AXDialog","AXPopover","AXMenu","AXList","AXListBox","AXTable","AXOutline"].contains(role),
        role != "AXWindow" || same(node,t.window) else { return nil }
      return role == "AXWebArea"
    },children:children)
    guard surface.unique, let area = surface.first, let frame = rect(area), !frame.isEmpty,
      t.frame.contains(frame), same(element(area,kAXWindowAttribute),t.window),
      let address = location(area) else { return nil }
    let page = Self(area:area,address:address,bounds:frame)
    return page.holds(operation) ? page : nil
  }

  private static func location(_ area: AXUIElement) -> String? {
    guard let raw = attr(area,kAXURLAttribute), CFGetTypeID(raw) == CFURLGetTypeID(),
      let url = raw as? URL, url.baseURL == nil, url.absoluteString.utf8.count < 80 else { return nil }
    return url.absoluteString
  }

  func holds(_ op: LiveBlankAddress) -> Bool {
    guard Self.location(area) == address, rect(area) == bounds,
      attr(area,"AXLoaded") as? Bool == true else { return false }
    return op.acceptsPage(address)
  }
}

/// Exact foreground and AX identity, kept local from observation to
/// readback. A change of capture stream, toolbar, page, or tab retires it.
struct LiveBlankTab {
  let operation: LiveBlankAddress
  let view, epoch: UInt64
  let stamp: LiveCapture.ReadStamp
  let window: AXUIElement
  let number: CGWindowID
  let bounds: CGRect
  let title: [UInt16]
  let chrome: LiveTabChrome
  let page: LiveBlankPage
  let bar: LiveAddressBar
  let refreshed: Bool
  let exempt: [CGRect]
  var checkedExempt: [CGRect]? = nil

  var point: CGPoint { CGPoint(x:bar.frame.midX,y:bar.frame.midY) }

  func matches(_ next: Self, staged: Bool = false) -> Bool {
    (staged ? next.operation.follows(operation) : operation == next.operation)
      && epoch == next.epoch && stamp.sameStream(as:next.stamp)
      && window == next.window && number == next.number && bounds == next.bounds && title == next.title
      && page == next.page && bar == next.bar && chrome.sameInventory(next.chrome)
  }

  static func read(in t: WindowTarget, operation: LiveBlankAddress, view: UInt64, epoch: UInt64,
    stamp: LiveCapture.ReadStamp, refreshed: Bool, exempt: [CGRect]) -> Self? {
    let owner = t.app.processIdentifier
    guard let deadline = Thread.current.threadDictionary["axDeadline"] as? Double,
      t.app.isActive, !t.app.isTerminated, let launch = t.launch, t.app.launchDate == launch,
      windowNumber(t.window) == t.windowID, rect(t.window) == t.frame,
      let title = string(t.window,kAXTitleAttribute), title.utf16.elementsEqual(t.title.utf16),
      attr(t.window,kAXMainAttribute) as? Bool == true,
      let field = element(AXUIElementCreateApplication(owner),kAXFocusedUIElementAttribute),
      let page = LiveBlankPage.read(in:t,operation:operation),
      let chrome = LiveTabChrome.read(goal:nil,owner:owner,window:t.window,area:page.area,metrics:operation.browser == "Brave"),
      let bar = LiveAddressBar.read(field,in:t,strip:chrome.frame,document:page.bounds),
      !exempt.contains(where:{ $0.intersects(chrome.button.frame) || $0.intersects(bar.frame) }),
      page.holds(operation), bar.holds(operation,in:t), ProcessInfo.processInfo.systemUptime < deadline
    else { return nil }
    return Self(operation:operation,view:view,epoch:epoch,stamp:stamp,window:t.window,number:t.windowID,
      bounds:t.frame,title:Array(title.utf16),chrome:chrome,page:page,bar:bar,refreshed:refreshed,exempt:exempt)
  }

  func recipient(in t: WindowTarget) -> Bool {
    guard let deadline = Thread.current.threadDictionary["axDeadline"] as? Double,
      windowNumber(t.window) == number, rect(t.window) == bounds,
      let now = LiveAddressBar.read(bar.field,in:t,strip:chrome.frame,document:page.bounds), now == bar,
      page.holds(operation), chrome.selectedReady(owner:t.app.processIdentifier,window:t.window),
      bar.holds(operation,in:t) else { return false }
    return ProcessInfo.processInfo.systemUptime < deadline
  }
}
#endif
