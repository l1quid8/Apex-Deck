import AppKit
import ApplicationServices
import SpikeCore

private let ended = Refusal("selection_ended")

struct SelectionScope {
  let owner: String
  let assistant: String
  let ownerName: String
  let assistantName: String
  let endpoint: String
  let lifetime: Double
  let fields: [String: Any]

  init(_ params: [String: Any]) throws {
    func id(_ value: Any?) -> String? {
      guard let s = value as? String, (1...128).contains(s.utf8.count),
        s.utf8.allSatisfy({ (48...57).contains($0) || (65...90).contains($0) || (97...122).contains($0) || $0 == 45 || $0 == 95 })
        else { return nil }
      return s
    }
    func hex(_ s: String) -> Bool {
      s.utf8.count == 64 && s.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) }
    }
    func label(_ value: Any?) -> String? {
      guard let text = value as? String, text.utf8.count <= 160, !text.contains("\n"), Self.permitted(text) else { return nil }
      return text
    }
    guard params["effectiveAccess"] as? String == "read", params["assistantFullAccess"] as? Bool == false,
      params["promptFree"] as? Bool == false, params["threadId"] as? String == "alfred-selection",
      params["participantId"] as? String == "alfred-selection",
      let scope = params["scope"] as? [String:Any], scope.count == 11,
      let ownerName = label(scope["ownerName"]), let assistantName = label(scope["assistantName"]),
      let owner = id(scope["ownerId"]), let host = id(scope["hostId"]), host != owner,
      let assistant = id(scope["assistantId"]), let endpoint = id(scope["hostEndpointId"]), hex(endpoint),
      id(scope["grantId"]) != nil, let task = id(scope["taskId"]),
      let action = scope["actionId"] as? String, action.hasPrefix(task + ":sha256:"),
      hex(String(action.dropFirst(task.count + 8))),
      let attempt = id(scope["attemptId"]), attempt.hasPrefix(task + "-op-"),
      let ms = scope["leaseMs"] as? Int, (1...30_000).contains(ms)
    else { throw ended }
    self.ownerName = ownerName; self.assistantName = assistantName
    self.owner = owner; self.assistant = assistant; self.endpoint = endpoint
    self.lifetime = Double(ms) / 1000; self.fields = scope
  }

  var destination: String { "Assistant    \(assistantName)  (\(assistant))\nHost         \(ownerName)  (\(owner))\nPaired ID    \(endpoint)" }

  static func permitted(_ text: String) -> Bool {
    guard text.utf8.count <= 512, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return false }
    return text.unicodeScalars.allSatisfy { s in
      switch s.properties.generalCategory {
      case .control, .format, .lineSeparator, .paragraphSeparator: return s.value == 10
      default: return true
      }
    }
  }

  func review<Identity: Equatable>(
    check: () throws -> Void, approve: (String?) throws -> Void,
    observe: () throws -> (Identity, String)
  ) throws -> [String:Any] {
    try check()
    try approve(nil)
    try check()
    let (target, text) = try observe()
    guard Self.permitted(text) else { throw ended }
    try check()
    try approve(text)
    try check()
    let (final, verified) = try observe()
    guard target == final, text.utf8.elementsEqual(verified.utf8) else { throw ended }
    try check()
    return ["confirmed":true,"scope":fields,"text":text]
  }
}

private struct TextEditTarget: Equatable {
  let identity: AppIdentity
  let process: pid_t
  let launched: Date
  let window: AXUIElement
  let number: CGWindowID
  let editor: AXUIElement
  let range: CFRange

  static func == (a: Self, b: Self) -> Bool {
    a.identity == b.identity && a.process == b.process && a.launched == b.launched &&
      a.number == b.number && same(a.window,b.window) && same(a.editor,b.editor) &&
      a.range.location == b.range.location && a.range.length == b.range.length
  }

  static func focused() throws -> Self {
    let bundle = "com.apple.TextEdit"
    guard Server.sessionAvailable(), AXIsProcessTrusted(),
      let front = NSWorkspace.shared.frontmostApplication, front.bundleIdentifier == bundle,
      !front.isTerminated, !front.isHidden, let launched = front.launchDate, let url = front.bundleURL,
      NSRunningApplication.runningApplications(withBundleIdentifier: bundle).count == 1,
      Policy.target(bundle, fullAccess: false),
      url.resolvingSymlinksInPath().standardizedFileURL.path == "/System/Applications/TextEdit.app"
    else { throw ended }
    let identity = try AppIdentity.capture(url,bundle:bundle)
    try identity.validate(front)
    let owner = front.processIdentifier
    let app = AXUIElementCreateApplication(owner)
    guard let window = element(app,kAXFocusedWindowAttribute), let number = windowNumber(window),
      pid(window) == owner, string(window,kAXSubroleAttribute) == kAXStandardWindowSubrole,
      let editor = element(app,kAXFocusedUIElementAttribute), pid(editor) == owner,
      same(element(editor,kAXWindowAttribute),window), string(editor,kAXRoleAttribute) == kAXTextAreaRole,
      attr(editor,kAXFocusedAttribute) as? Bool == true, safe(editor,root:owner),
      let range = selectedRange(editor), range.location >= 0, (1...512).contains(range.length),
      let ranges = attr(editor,kAXSelectedTextRangesAttribute) as? [AnyObject], ranges.count == 1,
      let item = ranges.first, CFGetTypeID(item) == AXValueGetTypeID()
    else { throw ended }
    var only = CFRange()
    guard AXValueGetValue(item as! AXValue,.cfRange,&only), only.location == range.location, only.length == range.length else { throw ended }
    return Self(identity:identity,process:owner,launched:launched,window:window,number:number,editor:editor,range:range)
  }

  static func selection(check: () throws -> Void) throws -> (Self,String) {
    let target = try focused()
    var range = target.range
    var raw: CFTypeRef?
    try check()
    guard let argument = AXValueCreate(.cfRange,&range),
      AXUIElementCopyParameterizedAttributeValue(target.editor,kAXStringForRangeParameterizedAttribute as CFString,argument,&raw) == .success,
      let text = raw as? String, text.utf16.count == range.length, try focused() == target else { throw ended }
    return (target,text)
  }
}

private final class SelectionPanel: NSObject, NSWindowDelegate {
  let destination: String
  let excerpt: String?
  private var window: NSPanel?
  private let lock = NSLock()
  private var answer: Bool?
  init(destination: String, excerpt: String?) { self.destination = destination; self.excerpt = excerpt }
  func decision() -> Bool? { lock.lock(); defer { lock.unlock() }; return answer }
  func present() {
    guard decision() == nil else { return }
    let width: CGFloat = 620
    let intro = excerpt == nil
      ? "Select up to 512 bytes in the front TextEdit window. Preview keeps the selection on this Mac. You’ll review the exact text before sharing."
      : "Send only this selection to the paired Alfred chat below? The host will save it with the task and may use its configured AI provider."
    let lines = [intro, destination] + (excerpt.map { [$0] } ?? [])
    var y: CGFloat = 70
    var labels = [NSTextField]()
    for (index,line) in lines.enumerated().reversed() {
      let field = NSTextField(wrappingLabelWithString:line)
      let body = width - 48
      field.font = index == 0 ? .systemFont(ofSize:14,weight:.medium) : .monospacedSystemFont(ofSize:12,weight:.regular)
      field.maximumNumberOfLines = 0
      field.lineBreakMode = .byCharWrapping
      field.cell?.wraps = true
      field.cell?.truncatesLastVisibleLine = false
      let height = ceil(field.cell?.cellSize(forBounds:NSRect(x:0,y:0,width:body,height:10000)).height ?? 10000) + 8
      field.frame = NSRect(x:24,y:y,width:body,height:height)
      if index == 2 { field.drawsBackground = true; field.backgroundColor = .textBackgroundColor }
      labels.append(field)
      y += height + 8
    }
    guard let screen = NSScreen.main, y + 48 < screen.visibleFrame.height, width < screen.visibleFrame.width else { cancel(); return }
    let panel = NSPanel(contentRect:NSRect(x:0,y:0,width:width,height:y+12),styleMask:[.titled,.closable,.nonactivatingPanel],backing:.buffered,defer:false)
    panel.title = "Alfred · TextEdit selection · 30-second limit"
    panel.level = .floating; panel.hidesOnDeactivate = false; panel.isReleasedWhenClosed = false; panel.delegate = self
    labels.forEach { panel.contentView?.addSubview($0) }
    let stop = NSButton(title:"Stop",target:self,action:#selector(cancel))
    let once = NSButton(title:excerpt == nil ? "Preview on this Mac" : "Send once",target:self,action:#selector(allow))
    stop.frame = NSRect(x:24,y:18,width:90,height:34)
    once.frame = NSRect(x:excerpt == nil ? width-222 : 146,y:18,width:200,height:34)
    once.isEnabled = false
    DispatchQueue.main.asyncAfter(deadline:.now()+NSEvent.doubleClickInterval) { [weak once] in once?.isEnabled = true }
    panel.contentView?.addSubview(stop); panel.contentView?.addSubview(once)
    window = panel; panel.center(); panel.orderFrontRegardless()
  }
  func finish(_ value: Bool) {
    lock.lock(); if answer == nil { answer = value }; lock.unlock()
    window?.orderOut(nil); window = nil
  }
  @objc func allow() { finish(true) }
  @objc func cancel() { finish(false) }
  func windowWillClose(_ notification: Notification) { cancel() }
  func ask(check: () throws -> Void) throws {
    DispatchQueue.main.async { self.present() }
    defer { DispatchQueue.main.async { self.cancel() } }
    while decision() == nil { try check(); Thread.sleep(forTimeInterval:0.025) }
    guard decision() == true else { throw ended }
    try check()
  }
}

extension Server {
  func reviewSelection(_ scope: SelectionScope, token: String, deadline: Double, id: Any, client: Int32) {
    defer { turns.end(token) }
    do {
      func live() throws {
        try turns.check(token)
        guard ProcessInfo.processInfo.systemUptime < deadline, ax.trusted() else { throw ended }
      }
      try live()
      if try lease.claim(token) { activity.invalidateObservations() }
      defer {
        if lease.release(token) { activity.invalidateObservations() }
      }
      func check() throws { try live(); try lease.check(token) }
      let result = try scope.review(check:check,approve:{ text in
        try SelectionPanel(destination:scope.destination,excerpt:text).ask(check:check)
      },observe:{ try TextEditTarget.selection(check:check) })
      try check()
      response(id,result,client)
    } catch { fail(id,"selection_ended",client) }
  }
}
