import AppKit
import ApplicationServices
import SpikeCore

func same(_ a: AXUIElement?, _ b: AXUIElement?) -> Bool {
  guard let a = a, let b = b else { return a == nil && b == nil }
  return CFEqual(a, b)
}
func attr(_ e: AXUIElement, _ key: String) -> CFTypeRef? {
  if let deadline = Thread.current.threadDictionary["axDeadline"] as? Double,
    ProcessInfo.processInfo.systemUptime >= deadline
  {
    return nil
  }
  AXUIElementSetMessagingTimeout(e, 0.1)
  var value: CFTypeRef?
  guard AXUIElementCopyAttributeValue(e, key as CFString, &value) == .success else { return nil }
  return value
}
func element(_ e: AXUIElement, _ key: String) -> AXUIElement? {
  guard let v = attr(e, key), CFGetTypeID(v) == AXUIElementGetTypeID() else { return nil }
  return (v as! AXUIElement)
}
func string(_ e: AXUIElement, _ key: String) -> String? { attr(e, key) as? String }
/// A timeout or generic failure can come back after the app acted, as with a button that
/// opens a dialog. Only a call the app turned away proves nothing happened.
func axOutcome(_ error: AXError) -> TypeLadder.Write {
  switch error {
  case .success: return .applied
  case .attributeUnsupported, .actionUnsupported, .illegalArgument, .invalidUIElement, .notImplemented: return .refused
  default: return .unknown
  }
}
func axRefusal(_ code: String, _ error: AXError) -> Refusal {
  axOutcome(error) == .refused ? Refusal(code) : Refusal("\(code); delivery=delivery_uncertain; retry=unsafe")
}
func perform(_ e: AXUIElement, _ action: String, failure: String) throws {
  AXUIElementSetMessagingTimeout(e, 1)
  let error = AXUIElementPerformAction(e, action as CFString)
  guard error == .success else { throw axRefusal(failure, error) }
}
func actions(_ e: AXUIElement) -> [String] {
  var names: CFArray?
  guard AXUIElementCopyActionNames(e, &names) == .success else { return [] }
  return names as? [String] ?? []
}
func pid(_ e: AXUIElement) -> pid_t {
  var p: pid_t = 0
  AXUIElementGetPid(e, &p)
  return p
}
/// One attribute read, where "the app has no such attribute" is told apart from "the read
/// failed". Most controls, and the application root itself, carry no subrole at all, so a
/// failed subrole read must not pass for one.
enum AttributeRead: Equatable {
  case value(String), empty, failed
}
func readString(_ e: AXUIElement, _ key: String) -> AttributeRead {
  if let deadline = Thread.current.threadDictionary["axDeadline"] as? Double,
    ProcessInfo.processInfo.systemUptime >= deadline
  {
    return .failed
  }
  AXUIElementSetMessagingTimeout(e, 0.1)
  var out: CFTypeRef?
  switch AXUIElementCopyAttributeValue(e, key as CFString, &out) {
  case .success: return (out as? String).map(AttributeRead.value) ?? .empty
  case .attributeUnsupported, .noValue: return .empty
  default: return .failed
  }
}
/// Whether ancestry proves an element safe to act on, for the app that owns `root`.
func safe(_ e: AXUIElement, root: pid_t? = nil) -> Bool {
  // One process change is allowed, and only up through a sheet, dialog or popover of the
  // window: macOS keeps those controls in an XPC service.
  Policy.safeOwnedAncestry(e, process: pid, root: root) { current in
    guard let role = string(current, kAXRoleAttribute), role != kAXUnknownRole else { return nil }
    // No subrole is normal and means "none"; a failed read cannot establish anything.
    let subrole: String
    switch readString(current, kAXSubroleAttribute) {
    case .value(let text): subrole = text
    case .empty: subrole = ""
    case .failed: return nil
    }
    // Only a verified application root terminates ancestry. A failed parent
    // read on an ordinary control cannot establish that its ancestry is safe.
    let parent = role == kAXApplicationRole ? nil : element(current, kAXParentAttribute)
    return (role, subrole, parent)
  }
}
/// `AXWindowNumber` is not exposed on current macOS. This is the same private call
/// the engine uses to name windows, so both sides agree on the CoreGraphics number.
private typealias WindowBridge = @convention(c) (AXUIElement, UnsafeMutablePointer<CGWindowID>) -> AXError
private let windowBridge: WindowBridge? = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "_AXUIElementGetWindow")
  .map { unsafeBitCast($0, to: WindowBridge.self) }
func windowNumber(_ e: AXUIElement) -> CGWindowID? {
  var number: CGWindowID = 0
  guard let windowBridge = windowBridge, windowBridge(e, &number) == .success, number > 0 else { return nil }
  return number
}
func selectedRange(_ e: AXUIElement) -> CFRange? {
  guard let v = attr(e, kAXSelectedTextRangeAttribute), CFGetTypeID(v) == AXValueGetTypeID() else {
    return nil
  }
  var range = CFRange()
  guard AXValueGetValue(v as! AXValue, .cfRange, &range) else { return nil }
  return range
}
func rect(_ e: AXUIElement) -> CGRect? {
  guard let p = attr(e, kAXPositionAttribute), let s = attr(e, kAXSizeAttribute),
    CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID()
  else { return nil }
  var point = CGPoint.zero
  var size = CGSize.zero
  guard AXValueGetValue(p as! AXValue, .cgPoint, &point),
    AXValueGetValue(s as! AXValue, .cgSize, &size)
  else { return nil }
  return CGRect(origin: point, size: size)
}
struct WindowTarget {
  let app: NSRunningApplication
  /// Nil for apps started at login, such as Finder.
  let launch: Date?
  let window: AXUIElement
  let windowID: CGWindowID
  let frame: CGRect
  let title: String
}
struct ElementRef {
  let frame: CGRect
  let role: String
  let label: String
  /// The element and the process that owns it, kept so `set_value` can write straight into
  /// it. Never kept for a protected field, so a password box cannot be named later.
  var element: AXUIElement? = nil
  var ownerPID: pid_t? = nil
}
struct Snapshot {
  let id: String
  let target: WindowTarget
  let elements: [ElementRef]
  let output: String
}

private func frameText(_ r: CGRect) -> String {
  "\(Int(r.minX.rounded())),\(Int(r.minY.rounded())),\(Int(r.width.rounded())),\(Int(r.height.rounded()))"
}
private func oneLine(_ s: String, limit: Int) -> String {
  String(s.prefix(limit)).replacingOccurrences(of: "\n", with: " ").replacingOccurrences(of: "\r", with: " ")
    .replacingOccurrences(of: "\"", with: "'")
}

/// Bounded depth-first reader. It names elements and their frames, and keeps each element
/// only so `set_value` can write into the exact control that was read; agents click with
/// real mouse events.
private struct Reader {
  static let maxNodes = 2_000, maxElements = 500, maxBytes = 24_000, maxDepth = 40
  static let textRoles: Set<String> = ["AXTextField", "AXTextArea", "AXComboBox"]
  let targetPID: pid_t
  let deadline: Double
  var nodes = 0
  var elements = [ElementRef]()
  var lines = [String]()
  var bytes = 0
  var truncated = false
  var visited = Set<AXUIElement>()

  mutating func walk(_ e: AXUIElement, depth: Int, owned: OwnedReading = OwnedReading()) {
    guard !truncated else { return }
    guard depth <= Reader.maxDepth, nodes < Reader.maxNodes,
      ProcessInfo.processInfo.systemUptime < deadline
    else { truncated = true; return }
    guard visited.insert(e).inserted else { return }
    nodes += 1
    let elementPID = pid(e)
    let role = string(e, kAXRoleAttribute) ?? ""
    let subrole = string(e, kAXSubroleAttribute) ?? ""
    var owned = owned
    // Another app's window or menu is skipped without comment. A sheet, dialog or popover
    // this window put up may keep its controls in an XPC service of its own — macOS runs
    // Open/Save panels and app extensions that way — so it is read as part of the window.
    guard owned.enter(Int32(elementPID), target: Int32(targetPID), role: role, subrole: subrole) else {
      return
    }
    body(e, depth: depth, elementPID: elementPID, role: role, subrole: subrole, owned: owned)
  }
  private mutating func body(
    _ e: AXUIElement, depth: Int, elementPID: pid_t, role: String, subrole: String, owned: OwnedReading
  ) {
    if !role.isEmpty, Policy.protectedRole(role, subrole) {
      if let f = rect(e) { add(ElementRef(frame: f, role: "protected field", label: ""), "protected field frame=\(frameText(f))") }
      return
    }
    if !role.isEmpty, let f = rect(e) {
      let press = actions(e).contains(kAXPressAction)
      let title = string(e, kAXTitleAttribute) ?? ""
      let desc = string(e, kAXDescriptionAttribute) ?? ""
      var value = ""
      if let v = attr(e, kAXValueAttribute) {
        if let s = v as? String { value = s } else if let n = v as? NSNumber { value = "\(n)" }
      }
      let label = title.isEmpty ? desc : title
      if press || Reader.textRoles.contains(role) || !label.isEmpty || !value.isEmpty {
        let n = elements.count + 1
        var line = "\(n). \(role) \"\(oneLine(label, limit: 200))\""
        if !value.isEmpty { line += " value=\"\(oneLine(value, limit: 200))\"" }
        line += " frame=\(frameText(f))"
        add(ElementRef(frame: f, role: role, label: oneLine(label, limit: 200), element: e, ownerPID: elementPID), line)
        if truncated { return }
      }
    }
    guard let children = attr(e, kAXChildrenAttribute) as? [AXUIElement] else { return }
    for child in children {
      walk(child, depth: depth + 1, owned: owned)
      if truncated { return }
    }
  }
  private mutating func add(_ ref: ElementRef, _ line: String) {
    guard elements.count < Reader.maxElements, bytes + line.utf8.count + 1 <= Reader.maxBytes else {
      truncated = true
      return
    }
    elements.append(ref)
    lines.append(line)
    bytes += line.utf8.count + 1
  }
}
final class Accessibility {
  /// Each reply starts with no app chosen, even one used in an earlier reply.
  static let noAppChosen = "app_grant_required; no app chosen in this reply. Call request_app with the app's bundle ID (list_apps shows them) first"
  var targetBundle = ""
  var verifyIdentity: ((NSRunningApplication) throws -> Void)?
  let system = AXUIElementCreateSystemWide()
  init() { AXUIElementSetMessagingTimeout(system, 0.1) }
  func trusted() -> Bool {
    AXIsProcessTrustedWithOptions(
      [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: false] as CFDictionary)
  }
  func running(_ bundle: String) throws -> NSRunningApplication {
    let apps = NSRunningApplication.runningApplications(withBundleIdentifier: bundle).filter(NativeAppCandidates.includes)
    guard apps.count == 1 else {
      throw Refusal("target_not_running_or_ambiguous")
    }
    return apps[0]
  }
  private var browsers = [String: Bool]()
  /// Apps registered for web links. Only used to tell a missing page from a native window.
  func browser(_ app: NSRunningApplication) -> Bool {
    guard let url = app.bundleURL?.standardizedFileURL else { return false }
    if let known = browsers[url.path] { return known }
    let handlers = URL(string: "https://example.com").map { NSWorkspace.shared.urlsForApplications(toOpen: $0) } ?? []
    let result = handlers.contains { $0.standardizedFileURL == url }
    browsers[url.path] = result
    return result
  }
  private func withDeadline<T>(_ seconds: Double, _ body: () throws -> T) rethrows -> T {
    Thread.current.threadDictionary["axDeadline"] = ProcessInfo.processInfo.systemUptime + seconds
    defer { Thread.current.threadDictionary.removeObject(forKey: "axDeadline") }
    return try body()
  }
  /// The app's focused window, or its best other window. No tree walk, and nothing needs the app in front.
  func window() throws -> WindowTarget {
    guard trusted() else { throw Refusal("accessibility_not_trusted") }
    // Only the format is checked here; the self-app rule is enforced by the caller.
    guard Policy.target(targetBundle, fullAccess: true) else { throw Refusal(Accessibility.noAppChosen) }
    let app = try running(targetBundle)
    try verifyIdentity?(app)
    let root = AXUIElementCreateApplication(app.processIdentifier)
    return try withDeadline(0.5) {
      let focused = element(root, kAXFocusedWindowAttribute)
      let normalFocus = focused.flatMap(windowNumber).flatMap(windowLayer).map { $0 == 0 } ?? (focused != nil)
      let best = normalFocus ? focused
        : BackgroundSupport.readableWindow(infos: BackgroundSupport.windowInfos(root: root, focusedWindow: focused))?.element ?? focused
      guard let window = best else { throw Refusal("app_has_no_window") }
      guard let number = windowNumber(window), let frame = rect(window) else { throw Refusal("app_has_no_window") }
      return WindowTarget(app: app, launch: app.launchDate, window: window, windowID: number, frame: frame,
        title: string(window, kAXTitleAttribute) ?? "")
    }
  }
  /// Never throws. A spent budget ends the listing with `truncated`.
  func read(_ t: WindowTarget) -> Snapshot {
    let id = UUID().uuidString
    let started = ProcessInfo.processInfo.systemUptime
    var reader = Reader(targetPID: t.app.processIdentifier, deadline: started + 0.75)
    withDeadline(0.75) { reader.walk(t.window, depth: 0) }
    let output =
      "snapshot: \(id)\napp: \(t.app.bundleIdentifier ?? "")\nwindow: \"\(oneLine(t.title, limit: 200))\" frame=\(frameText(t.frame))\n"
      + reader.lines.joined(separator: "\n") + (reader.truncated ? "\ntruncated" : "")
    return Snapshot(id: id, target: t, elements: reader.elements, output: output)
  }
  /// Writes straight into a field with AXSetValue: no pointer and no keystrokes, so it also
  /// works in a background window that ignores synthetic input, and one that isn't in front.
  /// A password box is never written to, and a field that won't take a value is refused so the
  /// agent can fall back to `type_text`.
  func setValue(_ t: WindowTarget, _ ref: ElementRef, text: String) throws -> String {
    guard let e = ref.element else { throw Refusal("element_not_in_reading; read_screen the field first") }
    let role = string(e, kAXRoleAttribute) ?? ref.role
    // A failed subrole read cannot pass for "no subrole" on the one check that keeps text
    // out of a password box.
    let subrole: String
    switch readString(e, kAXSubroleAttribute) {
    case .value(let held): subrole = held
    case .empty: subrole = ""
    case .failed: throw Refusal("element_not_readable; read_screen the field again")
    }
    guard ref.role != "protected field", !Policy.protectedRole(role, subrole) else {
      throw Refusal("protected_field; password fields never take typed or written text")
    }
    try verify(t)
    // The walk is bounded by the deadline, and each call below by the messaging timeout:
    // withDeadline only stops the attribute reads inside safe().
    guard withDeadline(1.5, { safe(e, root: t.app.processIdentifier) }) else {
      throw Refusal("element_not_safe; read_screen the window again")
    }
    AXUIElementSetMessagingTimeout(e, 1.5)
    var settable = DarwinBoolean(false)
    let asked = AXUIElementIsAttributeSettable(e, kAXValueAttribute as CFString, &settable)
    guard asked == .success, settable.boolValue else { throw Refusal("attribute_not_settable; use type_text instead") }
    AXUIElementSetMessagingTimeout(e, 2)
    let error = AXUIElementSetAttributeValue(e, kAXValueAttribute as CFString, text as CFString)
    guard error == .success else { throw axRefusal("set_value_failed", error) }
    // A control can accept the call and keep its old value, so read back what it now holds.
    guard let stored = string(e, kAXValueAttribute) else { return "set value (\(text.count) characters)" }
    return stored == text
      ? "set value (\(text.count) characters); the field reads it back"
      : "set value (\(text.count) characters); the field still reports another value"
  }
  /// The accessibility half of an action check: what is in front, and what has focus in the app.
  /// Bounded like `window()`; a slow app yields a partial view rather than a stall.
  func view(_ app: NSRunningApplication) -> ActionView {
    let front = NSWorkspace.shared.frontmostApplication
    var view = ActionView(frontPID: front?.processIdentifier, frontName: front?.localizedName ?? "")
    let root = AXUIElementCreateApplication(app.processIdentifier)
    withDeadline(0.4) {
      if let window = element(root, kAXFocusedWindowAttribute) {
        view.windowID = windowNumber(window)
        view.windowTitle = string(window, kAXTitleAttribute) ?? ""
      }
      view.windowCount = BackgroundSupport.allWindows(root: root).count
      if let focused = element(root, kAXFocusedUIElementAttribute) {
        view.focusedElement = Int(bitPattern: UInt(CFHash(focused)))
        view.focusedRole = string(focused, kAXRoleAttribute) ?? ""
        if let v = attr(focused, kAXValueAttribute) {
          if let s = v as? String { view.focusedValue = s.hashValue } else if let n = v as? NSNumber { view.focusedValue = n.hashValue }
        }
        view.selection = selectedRange(focused).map { [$0.location, $0.length] }
      }
    }
    return view
  }
  /// The same app instance still shows the same window where it was read.
  func verify(_ t: WindowTarget) throws {
    try verifyIdentity?(t.app)
    guard !t.app.isTerminated, t.app.launchDate == t.launch else { throw Refusal("target_changed") }
    let root = AXUIElementCreateApplication(t.app.processIdentifier)
    let ok = withDeadline(0.5) {
      BackgroundSupport.allWindows(root: root).contains(where: { same($0, t.window) }) && rect(t.window) == t.frame
    }
    guard ok else { throw Refusal("window_moved_or_closed; take a new screenshot") }
  }
  /// Brings the window in front so real mouse and key events reach it.
  func focus(_ t: WindowTarget) throws {
    let app = t.app
    if BackgroundSupport.isMinimized(t.window) {
      AXUIElementSetAttributeValue(t.window, kAXMinimizedAttribute as CFString, kCFBooleanFalse)
    }
    if NSWorkspace.shared.frontmostApplication?.processIdentifier != app.processIdentifier {
      ActivityTap.expectOwnActivation(app.processIdentifier)
      // A background helper's activate() can be declined on macOS 14+; the AX frontmost
      // attribute is honoured for a trusted process, so ask both ways.
      let root = AXUIElementCreateApplication(app.processIdentifier)
      AXUIElementSetAttributeValue(root, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
      if #available(macOS 14, *) { app.activate() } else { app.activate(options: [.activateIgnoringOtherApps]) }
    }
    AXUIElementPerformAction(t.window, kAXRaiseAction as CFString)
    AXUIElementSetAttributeValue(t.window, kAXMainAttribute as CFString, kCFBooleanTrue)
    let deadline = ProcessInfo.processInfo.systemUptime + 1.5
    while NSWorkspace.shared.frontmostApplication?.processIdentifier != app.processIdentifier {
      guard ProcessInfo.processInfo.systemUptime < deadline else { throw Refusal("app_would_not_come_forward") }
      Thread.sleep(forTimeInterval: 0.03)
    }
  }
}
