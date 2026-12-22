#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import ApplicationServices

/// The caller must also prove the exact native document, field, value,
/// selection, ownership and delivery fence. Never open a menu to refresh
/// it, synthesize a shortcut, resolve a path or read the document on disk.
struct LiveDocumentMenu {
  enum Command {
    case undo, save
    var parent: String { self == .undo ? "Edit" : "File" }
    var title: String { self == .undo ? "Undo Typing" : "Save" }
    var key: String { self == .undo ? "Z" : "S" }

    struct Item {
      let name: String?
      let key: String?
      let modifiers: Int?
      let enabled: Bool
      let press: Bool
    }

    func index(in items: [Item]) -> Int? {
      let candidates = items.indices.filter { i in
        let item = items[i]
        return item.name == title || (item.key == key && (item.modifiers == nil || item.modifiers == 0))
      }
      guard candidates.count == 1, let i = candidates.first else { return nil }
      let item = items[i]
      guard item.name == title, item.key == key, item.modifiers == 0, item.enabled, item.press else { return nil }
      return i
    }
  }

  let command: Command
  private let bar: AXUIElement
  private let parent: AXUIElement
  private let menu: AXUIElement
  let item: AXUIElement

  // Only a documented absence can stand in for an empty title or shortcut.
  // An unreadable sibling might carry the same name or chord.
  static func metadata(status: AXError, value: CFTypeRef?) -> String? {
    switch status {
    case .success: return value as? String
    case .noValue, .attributeUnsupported: return ""
    default: return nil
    }
  }

  static func label(_ item: AXUIElement, _ key: String) -> String? {
    var v: CFTypeRef?
    let status = AXUIElementCopyAttributeValue(item,key as CFString,&v)
    return metadata(status:status,value:v)
  }

  func matches(_ candidate: Self?) -> Bool {
    guard let c = candidate else { return false }
    return command == c.command && CFEqual(bar,c.bar) && CFEqual(parent,c.parent)
      && CFEqual(menu,c.menu) && CFEqual(item,c.item)
  }

  /// A previously read item may have been repurposed while walking its
  /// siblings. Read its name, shortcut, state and parent together last.
  func readyToPress() -> Bool {
    var actions: CFArray?
    var result: CFArray?
    let names = [kAXRoleAttribute,kAXTitleAttribute,kAXMenuItemCmdCharAttribute,
      kAXMenuItemCmdModifiersAttribute,kAXEnabledAttribute,kAXParentAttribute]
    guard AXUIElementCopyActionNames(item,&actions) == .success,
      (actions as? [String])?.contains(kAXPressAction) == true,
      AXUIElementCopyMultipleAttributeValues(item,names as CFArray,[],&result) == .success,
      let fields = result as? [AnyObject], fields.count == names.count,
      fields[0] as? String == kAXMenuItemRole, fields[1] as? String == command.title,
      fields[2] as? String == command.key, let flags = fields[3] as? NSNumber,
      CFGetTypeID(flags) == CFNumberGetTypeID(), !CFNumberIsFloatType(flags), flags.stringValue == "0",
      CFGetTypeID(fields[4]) == CFBooleanGetTypeID(), fields[4] as? Bool == true,
      CFGetTypeID(fields[5]) == AXUIElementGetTypeID(), CFEqual(fields[5],menu) else { return false }
    return true
  }

  static func read(_ command: Command, owner: pid_t, window: AXUIElement) -> Self? {
    let app = AXUIElementCreateApplication(owner)
    func owned(_ e: AXUIElement, _ role: String) -> Bool {
      pid(e) == owner && string(e,kAXRoleAttribute) == role
    }
    func enabled(_ e: AXUIElement) -> Bool {
      guard let flag = attr(e,kAXEnabledAttribute), CFGetTypeID(flag) == CFBooleanGetTypeID() else { return false }
      return flag as? Bool == true
    }
    func list(_ e: AXUIElement) -> [AXUIElement]? {
      guard let children = attr(e,kAXChildrenAttribute) as? [AXUIElement], (1...128).contains(children.count)
        else { return nil }
      return children
    }
    guard let windows = attr(app,kAXWindowsAttribute) as? [AXUIElement], windows.count == 1,
      same(windows.first,window), same(element(app,kAXFocusedWindowAttribute),window),
      let bar = element(app,kAXMenuBarAttribute), owned(bar,kAXMenuBarRole), let headings = list(bar)
    else { return nil }
    var matched = [AXUIElement]()
    for heading in headings {
      guard let name = label(heading,kAXTitleAttribute) else { return nil }
      if name == command.parent { matched.append(heading) }
    }
    guard matched.count == 1, let parent = matched.first, owned(parent,kAXMenuBarItemRole), enabled(parent),
      let children = list(parent), children.count == 1, let menu = children.first, owned(menu,kAXMenuRole),
      let items = list(menu) else { return nil }
    var records = [Command.Item]()
    for item in items {
      guard owned(item,kAXMenuItemRole), let name = label(item,kAXTitleAttribute),
        let key = label(item,kAXMenuItemCmdCharAttribute) else { return nil }
      var modifiers: Int?
      if let n = attr(item,kAXMenuItemCmdModifiersAttribute) as? NSNumber,
        CFGetTypeID(n) == CFNumberGetTypeID(), !CFNumberIsFloatType(n) {
        modifiers = Int(n.stringValue)
      }
      var actions: CFArray?
      let press = name == command.title && AXUIElementCopyActionNames(item,&actions) == .success
        && (actions as? [String])?.contains(kAXPressAction) == true
      records.append(.init(name:name,key:key,modifiers:modifiers,enabled:press && enabled(item),press:press))
    }
    guard let index = command.index(in:records), same(element(app,kAXFocusedWindowAttribute),window)
      else { return nil }
    return Self(command:command,bar:bar,parent:parent,menu:menu,item:items[index])
  }

  /// Gather a fresh, unique item after the expensive window checks. The
  /// handle from the approval itself is only used for comparison.
  static func resolve<Item>(checkDocument: () throws -> Void, refresh: () -> Item?,
    stillFocused: () -> Bool, ready: (Item) -> Bool) rethrows -> Item? {
    try checkDocument()
    guard let item = refresh(), stillFocused(), ready(item) else { return nil }
    return item
  }
}
#endif
