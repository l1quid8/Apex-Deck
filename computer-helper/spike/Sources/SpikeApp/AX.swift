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
func safe(_ e: AXUIElement) -> Bool {
  let expectedPID = pid(e)
  return Policy.safeAncestry(e) { current in
    guard pid(current) == expectedPID, let role = string(current, kAXRoleAttribute) else { return nil }
    guard let subrole = string(current, kAXSubroleAttribute), role != kAXUnknownRole else { return nil }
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

/// Bounded depth-first reader. It only names elements and their frames; agents click with
/// real mouse events, so nothing here is kept for later action.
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

  mutating func walk(_ e: AXUIElement, depth: Int) {
    guard !truncated else { return }
    guard depth <= Reader.maxDepth, nodes < Reader.maxNodes,
      ProcessInfo.processInfo.systemUptime < deadline
    else { truncated = true; return }
    guard visited.insert(e).inserted else { return }
    nodes += 1
    // Foreign surfaces (another app's sheet or popover) are skipped without comment.
    guard pid(e) == targetPID else { return }
    let role = string(e, kAXRoleAttribute) ?? ""
    let subrole = string(e, kAXSubroleAttribute) ?? ""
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
        add(ElementRef(frame: f, role: role, label: oneLine(label, limit: 200)), line)
        if truncated { return }
      }
    }
    guard let children = attr(e, kAXChildrenAttribute) as? [AXUIElement] else { return }
    for child in children {
      walk(child, depth: depth + 1)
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
