#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit

/// A page can focus an empty combo box automatically. Only a native
/// tab press may leave this state. Never read field text or send a key.
struct LiveTabSource<H: Equatable>: Equatable {
  private let path: [H]
  private let frame: CGRect

  init?(role: String, subrole: String?, enabled: Bool?, focused: Bool?, expanded: Bool?,
    count: Int?, range: NSRange?, onlyRange: Bool, unmarked: Bool, document: CGRect,
    frame: CGRect?, path: [H]?) {
    guard role == "AXComboBox", subrole == "", enabled == true, focused == true, expanded == false,
      count == 0, range == NSRange(location:0,length:0), onlyRange, unmarked,
      let frame, !frame.isEmpty, !frame.isInfinite, !document.isEmpty, !document.isInfinite,
      document.contains(frame), let path, !path.isEmpty else { return nil }
    self.path = path
    self.frame = frame
  }
}

extension LiveTabSource where H == AXUIElement {
  static func read(_ field: H, owner: pid_t, document: LiveWebView.Document) -> Self? {
    guard let deadline = Thread.current.threadDictionary["axDeadline"] as? Double,
      ProcessInfo.processInfo.systemUptime < deadline, pid(field) == owner,
      string(field,kAXRoleAttribute) == "AXComboBox" else { return nil }
    func kind(_ node: H) -> String? {
      guard ProcessInfo.processInfo.systemUptime < deadline else { return nil }
      var raw: CFTypeRef?
      switch AXUIElementCopyAttributeValue(node,kAXSubroleAttribute as CFString,&raw) {
      case .attributeUnsupported, .noValue: return ""
      case .success: return raw as? String
      default: return nil
      }
    }
    func flag(_ key: String) -> Bool? {
      guard let value = attr(field,key), CFGetTypeID(value) == CFBooleanGetTypeID() else { return nil }
      return value as? Bool
    }
    guard kind(field) == "", flag(kAXEnabledAttribute) == true, flag(kAXFocusedAttribute) == true,
      flag(kAXExpandedAttribute) == false,
      let path = LiveWebField.path(from:field,to:document.area,parent:{ element($0,kAXParentAttribute) },
        group:{ node in
          guard pid(node) == owner, string(node,kAXRoleAttribute) == "AXGroup", let subrole = kind(node)
          else { return false }
          return subrole.isEmpty || subrole == "AXLandmarkSearch" || subrole == "AXLandmarkBanner"
            || subrole == "AXLandmarkForm" || subrole == "AXLandmarkMain"
        }),
      let rawCount = attr(field,kAXNumberOfCharactersAttribute), CFGetTypeID(rawCount) == CFNumberGetTypeID(),
      let count = rawCount as? NSNumber, count.doubleValue == 0,
      let selected = selectedRange(field), let ranges = attr(field,kAXSelectedTextRangesAttribute) as? [AnyObject],
      ranges.count == 1, let item = ranges.first, CFGetTypeID(item) == AXValueGetTypeID(),
      ProcessInfo.processInfo.systemUptime < deadline else { return nil }
    var only = CFRange()
    var marked: CFTypeRef?
    guard AXValueGetValue(item as! AXValue,.cfRange,&only), only.location == selected.location,
      only.length == selected.length else { return nil }
    // Some browsers omit marked ranges. Independently require zero
    // characters and one empty range at zero even if unsupported.
    switch AXUIElementCopyAttributeValue(field,"AXMarkedTextRange" as CFString,&marked) {
    case .attributeUnsupported, .noValue: break
    default: return nil
    }
    guard let frame = rect(field), ProcessInfo.processInfo.systemUptime < deadline else { return nil }
    return Self(role:"AXComboBox",subrole:"",enabled:true,focused:true,expanded:false,
      count:count.intValue,range:NSRange(location:selected.location,length:selected.length),
      onlyRange:true,unmarked:true,document:document.bounds,frame:frame,path:path)
  }
}
#endif
