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
  if let deadline = Thread.current.threadDictionary["axDeadline"] as? Double,
    ProcessInfo.processInfo.systemUptime >= deadline
  {
    return []
  }
  AXUIElementSetMessagingTimeout(e, 0.1)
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
  var valueHash: Int? = nil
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

enum AXTruncationReason: String, Equatable {
  case depth
  case nodes
  case elements
  case bytes
  case timeout
}

struct AXNodeInfo<Node: Hashable> {
  let pid: pid_t
  let role: String
  let subrole: String
  let frame: CGRect?
  let title: String
  let description: String
  let value: () -> String?
  let pressable: () -> Bool
  let children: () -> [Node]
  /// The element itself, kept so `set_value` can write into the control that was read.
  /// Nil for a node type that has no real element behind it.
  var element: AXUIElement? = nil
}

private let readerAttributes: CFArray = [
  kAXRoleAttribute,
  kAXSubroleAttribute,
  kAXTitleAttribute,
  kAXDescriptionAttribute,
  kAXPositionAttribute,
  kAXSizeAttribute,
  kAXChildrenAttribute,
] as [CFString] as CFArray

private let valueLessContainerRoles: Set<String> = [
  "AXGroup", "AXWebArea", "AXScrollArea", "AXWindow", "AXToolbar", "AXSplitGroup",
]

private func unpackRect(_ position: CFTypeRef?, _ size: CFTypeRef?) -> CGRect? {
  guard let p = position, let s = size,
    CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID()
  else { return nil }
  var point = CGPoint.zero
  var cgSize = CGSize.zero
  guard AXValueGetValue(p as! AXValue, .cgPoint, &point),
    AXValueGetValue(s as! AXValue, .cgSize, &cgSize)
  else { return nil }
  return CGRect(origin: point, size: cgSize)
}

private func batchAttrs(_ e: AXUIElement) -> [CFTypeRef?]? {
  if let deadline = Thread.current.threadDictionary["axDeadline"] as? Double,
    ProcessInfo.processInfo.systemUptime >= deadline
  {
    return nil
  }
  AXUIElementSetMessagingTimeout(e, 0.1)
  var raw: CFArray?
  guard AXUIElementCopyMultipleAttributeValues(e, readerAttributes, [], &raw) == .success,
    let values = raw as? [AnyObject], values.count == 7
  else { return nil }
  return values.map { item in
    let cf = item as CFTypeRef
    if CFGetTypeID(cf) == AXValueGetTypeID(), AXValueGetType(cf as! AXValue) == .axError {
      return nil
    }
    return cf
  }
}

private func axValueString(_ e: AXUIElement) -> String? {
  guard let v = attr(e, kAXValueAttribute) else { return nil }
  if let s = v as? String { return s }
  if let n = v as? NSNumber { return "\(n)" }
  return nil
}

private func inspectAXElement(_ e: AXUIElement) -> AXNodeInfo<AXUIElement> {
  let elementPID = pid(e)
  // A foreign element is read like any other: only the walk can tell whether it belongs to
  // this window, and it needs the role to do that. A sheet, dialog or popover the window put
  // up may keep its controls in an XPC service, so those carry another process ID.
  if let batch = batchAttrs(e) {
    let role = batch[0] as? String ?? ""
    let subrole = batch[1] as? String ?? ""
    let title = batch[2] as? String ?? ""
    let desc = batch[3] as? String ?? ""
    let frame = unpackRect(batch[4], batch[5])
    let kids = batch[6] as? [AXUIElement] ?? []
    return AXNodeInfo(
      pid: elementPID,
      role: role,
      subrole: subrole,
      frame: frame,
      title: title,
      description: desc,
      value: { valueLessContainerRoles.contains(role) ? "" : axValueString(e) },
      pressable: { actions(e).contains(kAXPressAction) },
      children: { kids },
      element: e
    )
  }
  let role = string(e, kAXRoleAttribute) ?? ""
  let subrole = string(e, kAXSubroleAttribute) ?? ""
  let frame = rect(e)
  let title = string(e, kAXTitleAttribute) ?? ""
  let desc = string(e, kAXDescriptionAttribute) ?? ""
  return AXNodeInfo(
    pid: elementPID,
    role: role,
    subrole: subrole,
    frame: frame,
    title: title,
    description: desc,
    value: { valueLessContainerRoles.contains(role) ? "" : axValueString(e) },
    pressable: { actions(e).contains(kAXPressAction) },
    children: { attr(e, kAXChildrenAttribute) as? [AXUIElement] ?? [] },
    element: e
  )
}

/// Bounded depth-first reader. It only names elements and their frames; agents click with
/// real mouse events, so nothing here is kept for later action.
struct AXTreeReader<Node: Hashable> {
  static var defaultMaxNodes: Int { 6_000 }
  static var defaultMaxElements: Int { 500 }
  static var defaultMaxBytes: Int { 24_000 }
  static var defaultMaxDepth: Int { 128 }
  static var textRoles: Set<String> { ["AXTextField", "AXTextArea", "AXComboBox"] }

  let targetPID: pid_t
  let deadline: Double
  let maxNodes: Int
  let maxElements: Int
  let maxBytes: Int
  let maxDepth: Int
  let now: () -> Double
  let inspect: (Node) -> AXNodeInfo<Node>

  var nodes = 0
  var elements = [ElementRef]()
  var lines = [String]()
  var bytes = 0
  var stopped = false
  var truncationReasons = [AXTruncationReason]()
  var visited = Set<Node>()

  var truncated: Bool { !truncationReasons.isEmpty }

  var truncationLine: String? {
    guard !truncationReasons.isEmpty else { return nil }
    return "truncated (" + truncationReasons.map(\.rawValue).joined(separator: ", ") + ")"
  }

  init(
    targetPID: pid_t,
    deadline: Double,
    maxNodes: Int = Self.defaultMaxNodes,
    maxElements: Int = Self.defaultMaxElements,
    maxBytes: Int = Self.defaultMaxBytes,
    maxDepth: Int = Self.defaultMaxDepth,
    now: @escaping () -> Double = { ProcessInfo.processInfo.systemUptime },
    inspect: @escaping (Node) -> AXNodeInfo<Node>
  ) {
    self.targetPID = targetPID
    self.deadline = deadline
    self.maxNodes = maxNodes
    self.maxElements = maxElements
    self.maxBytes = maxBytes
    self.maxDepth = maxDepth
    self.now = now
    self.inspect = inspect
  }

  private mutating func record(_ reason: AXTruncationReason) {
    if !truncationReasons.contains(reason) {
      truncationReasons.append(reason)
    }
  }

  mutating func walk(_ e: Node, depth: Int, owned: OwnedReading = OwnedReading()) {
    guard !stopped else { return }
    guard now() < deadline else { record(.timeout); stopped = true; return }
    guard nodes < maxNodes else { record(.nodes); stopped = true; return }
    // Depth limits clip only the over-deep branch so sibling subtrees still walk.
    guard depth <= maxDepth else { record(.depth); return }
    guard visited.insert(e).inserted else { return }
    nodes += 1
    let info = inspect(e)
    // Another app's window or menu is skipped without comment. A sheet, dialog or popover
    // this window put up is read as part of the window even when an XPC service owns its
    // controls, and one foreign process at a time is all any surface may bring in.
    var owned = owned
    guard owned.enter(info.pid, target: targetPID, role: info.role, subrole: info.subrole) else {
      return
    }
    if !info.role.isEmpty, Policy.protectedRole(info.role, info.subrole) {
      if let f = info.frame {
        add(ElementRef(frame: f, role: "protected field", label: ""), "protected field frame=\(frameText(f))")
      }
      return
    }
    if !info.role.isEmpty, let f = info.frame {
      let label = info.title.isEmpty ? info.description : info.title
      let observed = info.value()
      let value = observed ?? ""
      // An unavailable value can still be listed, but must never stand in
      // for a known empty field when authorizing a replacement.
      let valueHash = info.role == kAXTextFieldRole ? observed.map { Array($0.utf16).hashValue } : nil
      if Self.textRoles.contains(info.role) || !label.isEmpty || !value.isEmpty || info.pressable() {
        let n = elements.count + 1
        var line = "\(n). \(info.role) \"\(oneLine(label, limit: 200))\""
        if !value.isEmpty { line += " value=\"\(oneLine(value, limit: 200))\"" }
        line += " frame=\(frameText(f))"
        add(
          ElementRef(
            frame: f, role: info.role, label: oneLine(label, limit: 200), element: info.element,
            ownerPID: info.pid, valueHash: valueHash), line)
        if stopped { return }
      }
    }
    for child in info.children() {
      walk(child, depth: depth + 1, owned: owned)
      if stopped { return }
    }
  }

  private mutating func add(_ ref: ElementRef, _ line: String) {
    if elements.count >= maxElements {
      record(.elements)
      stopped = true
      return
    }
    if bytes + line.utf8.count + 1 > maxBytes {
      record(.bytes)
      stopped = true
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
  func withDeadline<T>(_ seconds: Double, _ body: () throws -> T) rethrows -> T {
    let scope = Thread.current.threadDictionary
    let prior = scope["axDeadline"]
    scope["axDeadline"] = min(prior as? Double ?? .infinity,ProcessInfo.processInfo.systemUptime + seconds)
    defer {
      if let prior { scope["axDeadline"] = prior }
      else { scope.removeObject(forKey:"axDeadline") }
    }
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
  /// Never throws. A spent budget ends the listing with `truncated (<reason>)`.
  func read(_ t: WindowTarget) -> Snapshot {
    let id = UUID().uuidString
    let budget = 1.5
    let started = ProcessInfo.processInfo.systemUptime
    let targetPID = t.app.processIdentifier
    var reader = AXTreeReader<AXUIElement>(targetPID: targetPID, deadline: started + budget) { e in
      inspectAXElement(e)
    }
    withDeadline(budget) { reader.walk(t.window, depth: 0) }
    let output =
      "snapshot: \(id)\napp: \(t.app.bundleIdentifier ?? "")\nwindow: \"\(oneLine(t.title, limit: 200))\" frame=\(frameText(t.frame))\n"
      + reader.lines.joined(separator: "\n") + (reader.truncationLine.map { "\n" + $0 } ?? "")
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
    guard let stored = string(e, kAXValueAttribute) else { return "method=accessibility field=unknown; retry=unsafe" }
    return stored.utf16.elementsEqual(text.utf16)
      ? "set value (\(text.count) characters); field=verified by readback only; app acceptance unknown"
      : "set value (\(text.count) characters); field=unverified; retry=unsafe"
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
          if let s = v as? String { view.focusedValue = s.hashValue; view.focusedText = s }
          else if let n = v as? NSNumber { view.focusedValue = n.hashValue }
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
