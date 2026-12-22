#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit

/// A browser may list its bottom link preview alongside its standard window.
/// This proof only classifies the window list. It never supplies an action
/// target or an exemption from hit testing, occlusion, or focus checks.
struct LiveTabWindows<Handle: Equatable> {
  struct Node: Equatable {
    var handle: Handle
    var owner: pid_t
    var parent: Handle
    var window: Handle?
    var role: String
    var subrole: String
    var actions: [String]
    var frame: CGRect
    var children: [Handle]
    // Kept locally for exact comparison. Never a navigation destination.
    var value: [UInt16]
  }

  private let main: Handle
  private let footer: [Node]

  init?(windows: [Handle], app: Handle, main: Handle, owner: pid_t, bounds: CGRect, strip: CGRect,
    allowHelp: Bool, read: (Handle) -> Node?) {
    self.main = main
    guard windows.contains(main), !bounds.isEmpty, bounds.contains(strip), !strip.isEmpty else { return nil }
    if windows.count == 1 { footer = []; return }
    guard allowHelp, windows.count == 2, let help = windows.first(where:{ $0 != main }) else { return nil }
    var nodes = [Node]()
    var handle = help
    for (index,role) in ["AXHelpTag","AXGroup","AXGroup","AXStaticText"].enumerated() {
      let root = index == 0, leaf = index == 3
      let actions = root ? ["AXRaise"] : (leaf ? ["AXShowMenu"] : [])
      guard handle != main, handle != app, !nodes.contains(where:{ $0.handle == handle }),
        let node = read(handle), node.handle == handle, node.owner == owner,
        node.parent == (nodes.last?.handle ?? app), node.window == (root ? nil : help),
        node.role == role, node.subrole == (root ? "AXUnknown" : ""), node.actions == actions,
        !node.frame.isEmpty, !node.frame.isInfinite, !node.frame.intersects(strip),
        node.children.count == (leaf ? 0 : 1) else { return nil }
      let frame = node.frame
      if root {
        guard abs(frame.maxY-bounds.maxY) <= 2, frame.minY > strip.maxY, frame.height <= strip.height,
          frame.minX >= bounds.minX-2, frame.maxX <= bounds.maxX+2,
          min(abs(frame.minX-bounds.minX),abs(frame.maxX-bounds.maxX)) <= 2 else { return nil }
      } else {
        guard let parent = nodes.last, leaf ? parent.frame.contains(frame) : parent.frame == frame else { return nil }
      }
      if leaf {
        guard (1...2048).contains(node.value.count) else { return nil }
        let display = String(decoding:node.value,as:UTF16.self)
        guard display.hasPrefix("https://"), !display.contains(where:{ $0.isWhitespace }),
          let url = URLComponents(string:display), let host = url.host, !host.isEmpty,
          url.user == nil, url.password == nil else { return nil }
      } else {
        guard node.value.isEmpty, let child = node.children.first else { return nil }
        handle = child
      }
      nodes.append(node)
    }
    footer = nodes
  }

  func matches(_ other: Self, afterPress: Bool) -> Bool {
    main == other.main && (footer == other.footer || (afterPress && other.footer.isEmpty))
  }
}

extension LiveTabWindows where Handle == AXUIElement {
  static func capture(app: Handle, main: Handle, owner: pid_t, strip: CGRect, allowHelp: Bool) -> Self? {
    guard same(element(app,kAXFocusedWindowAttribute),main), pid(main) == owner,
      string(main,kAXRoleAttribute) == kAXWindowRole, string(main,kAXSubroleAttribute) == "AXStandardWindow",
      attr(main,kAXModalAttribute) as? Bool == false, let bounds = rect(main),
      let windows = attr(app,kAXWindowsAttribute) as? [Handle] else { return nil }
    return Self(windows:windows,app:app,main:main,owner:owner,bounds:bounds,strip:strip,
      allowHelp:allowHelp,read:{ status($0,owner:owner) })
  }

  /// AX groups in a browser's nonfocused link preview advertise settable
  /// selection attributes. Never write them. Match the complete native
  /// hierarchy, including the default empty selection and exact action sets.
  private static func status(_ node: Handle, owner: pid_t) -> Node? {
    func inBudget() -> Bool {
      guard let deadline = Thread.current.threadDictionary["axDeadline"] as? Double else { return false }
      let remaining = deadline - ProcessInfo.processInfo.systemUptime
      return remaining >= 0.001 && AXUIElementSetMessagingTimeout(node,Float(min(remaining,0.08))) == .success
    }
    guard pid(node) == owner, inBudget(), let role = string(node,kAXRoleAttribute),
      ["AXHelpTag","AXGroup","AXStaticText"].contains(role), let frame = rect(node) else { return nil }
    let root = role == "AXHelpTag"
    let keys = [kAXRoleAttribute,kAXSubroleAttribute,kAXParentAttribute,kAXWindowAttribute,
      kAXTopLevelUIElementAttribute,kAXChildrenAttribute,kAXFocusedAttribute,kAXMainAttribute,
      kAXModalAttribute,"AXEditable","AXProtected",kAXSelectedTextRangeAttribute,
      kAXInsertionPointLineNumberAttribute,kAXValueAttribute]
    var raw: CFArray?
    var actions: CFArray?
    guard inBudget(), AXUIElementCopyMultipleAttributeValues(node,keys as CFArray,[],&raw) == .success,
      let v = raw as? [AnyObject], v.count == keys.count,
      inBudget(), AXUIElementCopyActionNames(node,&actions) == .success,
      let list = actions as? [String], inBudget() else { return nil }
    func missing(_ i: Int, _ expected: AXError) -> Bool {
      guard CFGetTypeID(v[i]) == AXValueGetTypeID() else { return false }
      let object = v[i] as! AXValue
      var error = AXError.success
      return AXValueGetType(object) == .axError && AXValueGetValue(object,.axError,&error) && error == expected
    }
    func absent(_ i: Int) -> Bool { missing(i,.noValue) || missing(i,.attributeUnsupported) }
    func off(_ i: Int) -> Bool { CFGetTypeID(v[i]) == CFBooleanGetTypeID() && v[i] as? Bool == false }
    guard v[0] as? String == role, CFGetTypeID(v[2]) == AXUIElementGetTypeID(),
      let children = v[5] as? [Handle], off(6), off(7), off(8) else { return nil }
    let window: Handle?
    let value: String
    if root {
      guard v[1] as? String == "AXUnknown", absent(3), absent(4),
        (9...13).allSatisfy({ missing($0,.attributeUnsupported) }) else { return nil }
      window = nil
      value = ""
    } else {
      guard missing(1,.noValue), CFGetTypeID(v[3]) == AXUIElementGetTypeID(),
        CFGetTypeID(v[4]) == AXUIElementGetTypeID(), CFEqual(v[3],v[4]),
        missing(9,.noValue), missing(10,.noValue),
        CFGetTypeID(v[11]) == AXValueGetTypeID(), CFGetTypeID(v[12]) == CFNumberGetTypeID(),
        v[12] as? Int == 0, let text = v[13] as? String, text.utf16.count <= 2048 else { return nil }
      var range = CFRange()
      guard AXValueGetValue(v[11] as! AXValue,.cfRange,&range),
        range.location == 0, range.length == 0 else { return nil }
      window = (v[3] as! Handle)
      value = text
    }
    return Node(handle:node,owner:owner,parent:v[2] as! Handle,window:window,role:role,
      subrole:root ? "AXUnknown" : "",actions:list,frame:frame,children:children,value:Array(value.utf16))
  }
}
#endif
