#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// Two independent actions, each naming the entire canonical origin.
/// There is no click, focus, new-window or launch fallback.
struct LiveBlankAddress: Equatable {
  enum Phase: String { case stage, load }
  let browser: String
  let address: String
  let phase: Phase

  init?(_ object: [String:Any]) {
    guard object.count == 4, object["source"] as? String == "blank",
      let browser = object["browser"] as? String, browser.utf8.allSatisfy({ $0 < 128 }),
      let address = object["address"] as? String, address == address.lowercased(),
      let destination = BrowserNavigation(browser:browser,address:address),
      let host = destination.url?.host, address == "https://\(host)/",
      let step = object["phase"] as? String, let phase = Phase(rawValue:step) else { return nil }
    self.browser = browser
    self.address = address
    self.phase = phase
  }

  func follows(_ stage: Self) -> Bool {
    phase == .load && stage.phase == .stage && browser == stage.browser && address == stage.address
  }

  func acceptsPage(_ url: String) -> Bool {
    // Script can populate an about:blank page without adding any AX
    // children. A blank-looking document is not proof of provenance.
    // An extension or a configured home page can replace New Tab.
    // Accept only the signed browser's own internal origin.
    switch browser {
    case "Brave": return url == "brave://newtab/" || url == "chrome://newtab/"
    case "Chrome": return url == "chrome://newtab/"
    case "Edge": return url == "edge://newtab/"
    case "Firefox": return url == "about:newtab"
    default: return false
    }
  }

  func acceptsField(_ text: String, selection: NSRange) -> Bool {
    let expected = phase == .stage ? "" : address
    return text.utf8.elementsEqual(expected.utf8) && selection == NSRange(location:expected.utf16.count,length:0)
  }

  var load: Self? {
    guard phase == .stage else { return nil }
    return Self(["browser":browser,"source":"blank","address":address,"phase":"load"])
  }
}

/// A trusted process is insufficient. Pin a native toolbar field above
/// the document. Never interpret the label of an in-page search field.
struct LiveAddressBar: Equatable {
  let field: AXUIElement
  let frame: CGRect
  let parents: [AXUIElement]
  let name: String
  let subrole: String

  static func accepts(role: String, subrole: String?, name: String, path: [String],
    bounds: CGRect, strip: CGRect, document: CGRect, frame: CGRect, enabled: Bool, focused: Bool,
    unprotected: Bool, unmarked: Bool, collapsed: Bool, quiet: Bool) -> Bool {
    guard role == "AXTextField", let subrole, subrole == "" || subrole == "AXURLField",
      subrole == "AXURLField" || name.lowercased() == "address and search bar",
      enabled, focused, unprotected, unmarked, collapsed, quiet,
      path.filter({ $0 == "AXToolbar" }).count == 1, path.allSatisfy({ $0 == "AXToolbar" || $0 == "AXGroup" }),
      !bounds.isInfinite, !frame.isEmpty, !strip.isEmpty, !document.isEmpty,
      bounds.contains(frame), bounds.contains(strip), bounds.contains(document),
      frame.minY >= strip.maxY, frame.maxY <= document.minY else { return false }
    return true
  }

  private static func raw(_ element: AXUIElement, _ key: String) -> (AXError,CFTypeRef?) {
    guard let deadline = Thread.current.threadDictionary["axDeadline"] as? Double else { return (.failure,nil) }
    let remaining = deadline - ProcessInfo.processInfo.systemUptime
    guard remaining >= 0.001,
      AXUIElementSetMessagingTimeout(element,Float(min(remaining,0.09))) == .success else { return (.failure,nil) }
    var value: CFTypeRef?
    let result = AXUIElementCopyAttributeValue(element,key as CFString,&value)
    return (result,value)
  }

  private static func absent(_ node: AXUIElement, _ name: String, allowOff: Bool = false) -> Bool {
    let (result,object) = raw(node,name)
    switch result {
    case .attributeUnsupported,.noValue: return true
    case .success:
      guard allowOff, let object, CFGetTypeID(object) == CFBooleanGetTypeID() else { return false }
      return object as? Bool == false
    default: return false
    }
  }

  private static func kind(_ node: AXUIElement, _ key: String) -> String? {
    let (result,object) = raw(node,key)
    switch result {
    case .attributeUnsupported,.noValue: return ""
    case .success: return object as? String
    default: return nil
    }
  }

  static func read(_ field: AXUIElement, in t: WindowTarget, strip: CGRect, document: CGRect) -> Self? {
    let owner = t.app.processIdentifier
    guard pid(field) == owner, same(element(field,kAXWindowAttribute),t.window),
      let role = string(field,kAXRoleAttribute), role == "AXTextField",
      let subrole = kind(field,kAXSubroleAttribute), !Policy.protectedRole(role,subrole),
      absent(field,"AXProtected",allowOff:true), let frame = rect(field),
      let label = kind(field,kAXDescriptionAttribute), let title = kind(field,kAXTitleAttribute),
      label.isEmpty || title.isEmpty || label.utf8.elementsEqual(title.utf8) else { return nil }
    let name = label.isEmpty ? title : label
    var path = [String](), parents = [AXUIElement](), node = field
    while !same(node,t.window) {
      guard parents.count < 18, let parent = element(node,kAXParentAttribute),
        pid(parent) == owner, !parents.contains(parent) else { return nil }
      if same(parent,t.window) { break }
      guard let role = string(parent,kAXRoleAttribute), role == "AXToolbar" || role == "AXGroup",
        let kind = kind(parent,kAXSubroleAttribute), kind.isEmpty,
        same(element(parent,kAXWindowAttribute),t.window) else { return nil }
      if role == "AXToolbar" {
        guard let toolbar = rect(parent), toolbar.contains(frame), !toolbar.intersects(document) else { return nil }
      }
      path.append(role)
      parents.append(parent)
      node = parent
    }
    var writable = DarwinBoolean(false)
    guard AXUIElementIsAttributeSettable(field,kAXValueAttribute as CFString,&writable) == .success,
      writable.boolValue, let enabled = attr(field,kAXEnabledAttribute), CFGetTypeID(enabled) == CFBooleanGetTypeID(),
      let focused = attr(field,kAXFocusedAttribute), CFGetTypeID(focused) == CFBooleanGetTypeID(),
      accepts(role:role,subrole:subrole,name:name,path:path,bounds:t.frame,strip:strip,document:document,frame:frame,
        enabled:enabled as? Bool == true,focused:focused as? Bool == true,unprotected:true,
        unmarked:absent(field,"AXMarkedTextRange"),collapsed:absent(field,kAXExpandedAttribute,allowOff:true),
        quiet:absent(field,"AXSelectedChildren") && absent(t.window,"AXSheets")
          && absent(t.window,kAXDefaultButtonAttribute) && absent(t.window,kAXCancelButtonAttribute)),
      let deadline = Thread.current.threadDictionary["axDeadline"] as? Double,
      ProcessInfo.processInfo.systemUptime < deadline else { return nil }
    return Self(field:field,frame:frame,parents:parents,name:name,subrole:subrole)
  }


  /// All nine attributes come from one read. A normal caret and an
  /// exact value do not exclude an open popup or an active composition.
  static func confirmed(_ operation: LiveBlankAddress, _ items: [AnyObject]) -> Bool {
    guard items.count == 9,
      let state = LiveFocusedEdit.boundSelection(Array(items.prefix(5))),
      operation.acceptsField(state.value,selection:state.selection) else { return false }
    func noValue(_ item: AnyObject) -> Bool {
      guard CFGetTypeID(item) == AXValueGetTypeID() else { return false }
      let v = item as! AXValue
      var error = AXError.success
      return AXValueGetType(v) == .axError && AXValueGetValue(v,.axError,&error) && error == .noValue
    }
    // An unsupported attribute is never negative evidence. Explicitly
    // require closed suggestions and no selected item or marked text.
    guard CFGetTypeID(items[5]) == CFBooleanGetTypeID(), items[5] as? Bool == true,
      CFGetTypeID(items[6]) == CFBooleanGetTypeID(), items[6] as? Bool == false,
      (items[7] as? [AnyObject])?.isEmpty == true || noValue(items[7]), noValue(items[8])
    else { return false }
    return true
  }

  func holds(_ operation: LiveBlankAddress, in t: WindowTarget) -> Bool {
    let root = AXUIElementCreateApplication(t.app.processIdentifier)
    guard same(element(root,kAXFocusedWindowAttribute),t.window),
      same(element(root,kAXFocusedUIElementAttribute),field),
      let deadline = Thread.current.threadDictionary["axDeadline"] as? Double else { return false }
    let keys = [kAXValueAttribute,kAXSelectedTextRangeAttribute,kAXFocusedAttribute,
      kAXSelectedTextAttribute,kAXSelectedTextRangesAttribute,kAXEnabledAttribute,
      kAXExpandedAttribute,kAXSelectedChildrenAttribute,"AXMarkedTextRange"]
    let remaining = deadline - ProcessInfo.processInfo.systemUptime
    var raw: CFArray?
    guard remaining >= 0.001,
      AXUIElementSetMessagingTimeout(field,Float(min(remaining,0.08))) == .success,
      AXUIElementCopyMultipleAttributeValues(field,keys as CFArray,[],&raw) == .success,
      let items = raw as? [AnyObject], ProcessInfo.processInfo.systemUptime < deadline else { return false }
    return Self.confirmed(operation,items)
  }
}

/// Dispatch can happen inside a synchronous key authentication callback.
/// Missing the callback or failing its checks must never count as input.
final class LiveAddressAttempt {
  private(set) var sent = false

  func commit(_ check: () throws -> Void) throws {
    guard !sent else { throw Refusal("already_attempted") }
    try check()
    sent = true
  }
}
#endif
