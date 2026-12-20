#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import ApplicationServices
import SpikeCore

/// Which window `driver/target` may bind (swarm spec §3.3, UCU-Live §06 I6). Pure so it is testable.
enum LiveTargetChoice {
  struct Row: Equatable {
    let pid: Int32
    let windowID: UInt32
    let layer: Int
    let alpha: Double
    let frame: CGRect
  }

  /// OS authorization / security surfaces: never a Live target. System Settings is deliberately NOT
  /// here: the owner gave ApexDriver full access to it.
  static let securityBundles: Set<String> = [
    "com.apple.securityagent", "com.apple.loginwindow",
    "com.apple.keychainaccess", "com.apple.passwords", "com.apple.usernotificationcenter",
  ]

  /// The Driver's own surfaces (consent window, Island, this helper). They are skipped, not refused:
  /// the person's app sits behind them.
  static func isOwnSurface(_ bundle: String?, pid: Int32, ownPID: Int32) -> Bool {
    if pid == ownPID { return true }
    guard let b = bundle else { return false }
    return isOwnBundle(b)
  }

  /// Every build of ApexDriver (`dev.apexdeck.driver`, `.practice`...) and of the UCU helper: their Stop,
  /// consent and Autopilot switches are never targets.
  static func isOwnBundle(_ bundle: String) -> Bool {
    let b = bundle.lowercased()
    return b == "dev.apexdeck.driver" || b.hasPrefix("dev.apexdeck.driver.") || b.hasPrefix("dev.apexdeck.unified-computer-use")
  }

  /// Apex Deck is an app like any other (the owner asked for full control of it, 2026-12-18). Refused:
  /// the Driver's own apps, a security surface, or a missing or malformed bundle ID.
  static func allowed(_ bundle: String?) -> Bool {
    guard let bundle, Policy.target(bundle) else { return false }
    return !isOwnBundle(bundle) && !securityBundles.contains(bundle.lowercased())
  }

  /// Smaller than this is a strip, not a window a person works in: full-screen Chromium keeps 40 px
  /// toolbar strips in front of the page, and Apex Terminal a 32 px one.
  static let minWorkSize = CGSize(width: 100, height: 60)

  /// One time budget shared by every window probe of a bind: `probe` gets the time left, and once it is
  /// spent no further window is probed (it counts as unusable), so a hung app costs `seconds` in all.
  static func budgeted(_ seconds: Double, now: @escaping () -> Double = { ProcessInfo.processInfo.systemUptime },
    probe: @escaping (Row, Double) -> Bool) -> (Row) -> Bool {
    let deadline = now() + seconds
    return { row in
      let left = deadline - now()
      return left > 0 && probe(row, left)
    }
  }

  static func visible(_ row: Row) -> Bool {
    row.layer == 0 && row.alpha > 0 && row.frame.width >= 1 && row.frame.height >= 1
  }

  /// Big enough for someone to work in. Strips are ruled out by size alone, without asking the app.
  static func roomy(_ row: Row) -> Bool {
    row.frame.width >= minWorkSize.width && row.frame.height >= minWorkSize.height
  }

  /// The window of the app the person was in when they pressed Option+Space. `rows` are front to back.
  /// Fails closed: the live owner of `hint.pid` must still carry `hint.bundle` and be allowed, and the
  /// window must be a normal visible one, big enough and `usable` (macOS has an accessibility window for it
  /// with something inside: full-screen Brave keeps empty `AXUnknown` strips and a toolbar window in front
  /// of the page, 2026-12-18). The remembered window is probed first and wins if usable; otherwise the
  /// app's front-most usable window. Probing stops at the first usable one. Returns `target_refused` for a
  /// refused app and `target_gone` when the app has no usable window.
  static func chooseHinted(rows: [Row], hint: LiveTargetHint, bundle: (Int32) -> String?,
    usable: (Row) -> Bool = { _ in true }) -> Result<Row, Refusal> {
    guard let live = bundle(hint.pid), live.lowercased() == hint.bundle.lowercased() else { return .failure(Refusal("target_gone")) }
    guard allowed(live) else { return .failure(Refusal("target_refused")) }
    let windows = rows.filter { $0.pid == hint.pid && visible($0) && roomy($0) }
    if let id = hint.windowID, let exact = windows.first(where: { $0.windowID == id }), usable(exact) { return .success(exact) }
    guard let front = windows.first(where: { $0.windowID != hint.windowID && usable($0) }) else { return .failure(Refusal("target_gone")) }
    return .success(front)
  }

  /// `rows` are front to back. The first visible, big-enough window that is not the Driver's own decides
  /// the app, and only that app's windows can be bound: its front-most usable one, else nothing. A window
  /// the Mac can't read never hands the target to the app behind it (review of d135ef84: Brave's unread
  /// page became TextEdit). Strips of any app are passed over, but a refused app in front fails closed
  /// whatever its shape — never "keep looking behind it".
  static func choose(rows: [Row], ownPID: Int32, bundle: (Int32) -> String?, usable: (Row) -> Bool = { _ in true }) -> Row? {
    for row in rows where visible(row) {
      let id = bundle(row.pid)
      if isOwnSurface(id, pid: row.pid, ownPID: ownPID) { continue }
      guard allowed(id) else { return nil }
      guard roomy(row) else { continue }
      return rows.first { $0.pid == row.pid && visible($0) && roomy($0) && usable($0) }
    }
    return nil
  }
}

/// Per binding, not per site. A failed read must not create an apparent page change.
/// Only the sequence number goes on the wire. A hash collision means no confirmation.
final class LivePageTracker {
  private let lock = NSLock()
  private var closed = false
  private var last: Int?
  private var counter: UInt32 = 0

  func reset(closing: Bool = false) {
    lock.lock(); defer { lock.unlock() }
    last = nil
    counter = 0
    if closing { closed = true }
  }

  func revision(_ url: URL?) -> UInt32? {
    guard let url, var parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
      let scheme = parts.scheme?.lowercased(), scheme == "http" || scheme == "https",
      let host = parts.host, LiveSession.hostName(host.lowercased()) != nil,
      parts.user == nil, parts.password == nil else { return nil }
    parts.fragment = nil
    guard let hash = parts.string?.hashValue else { return nil }
    lock.lock(); defer { lock.unlock() }
    guard !closed else { return nil }
    if last != hash {
      last = hash
      if counter < UInt32.max { counter += 1 }
    }
    return counter
  }

  /// Keep the existing first-document handoff check. A revision additionally
  /// requires one top-level web area. Never descend into its embedded frames.
  static func document<Node: Hashable>(_ root: Node, isWebArea: (Node) -> Bool?,
    onFirst: (Node) -> Void = { _ in }, children: (Node) -> [Node]?) -> (first: Node?, unique: Bool) {
    var queue = [root], seen = Set<Node>()
    var first: Node?
    var complete = true
    var index = 0
    while index < queue.count && seen.count < 400 {
      let node = queue[index]
      index += 1
      guard seen.insert(node).inserted else { continue }
      guard let isPage = isWebArea(node) else { complete = false; continue }
      if isPage {
        guard first == nil else { return (first, false) }
        first = node
        onFirst(node)
      } else {
        guard let next = children(node) else { complete = false; continue }
        queue += next
      }
    }
    return (first, first != nil && complete && index == queue.count)
  }
}

/// The real `LiveBackend`: binds the front-most allowed window, projects it, revalidates a ref
/// right before input, and delivers one foreground effect verified by `ActionCheck`.
/// Everything except `abortDial`/`close` runs on the session's serial action queue.
final class LiveHelperBackend: LiveBackend, @unchecked Sendable {
  private let ax = Accessibility()
  private let pageTracker = LivePageTracker()
  /// The reservation's own latch: real input in the target during an act refuses it.
  private let latch = Latch()
  private weak var activity: ActivityTap?
  private var listener: UUID?
  #if APEX_DRIVER_PRACTICE
  private let projector = LiveProjector(practiceTables: true)
  #else
  private let projector = LiveProjector()
  #endif
  private var table = ViewTable<AXUIElement>()
  private var target: WindowTarget?
  private var capture: LiveCapture?
  private var captureStarted = false
  private var appName = ""
  private var observedWindowFrame = CGRect.zero
  private var lastTitle = ""
  private var lastElementCount = -1
  /// Set by `revalidate`, used by `deliver` for the same ref in the same view.
  private var resolved: (view: UInt64, ref: String, point: CGPoint)?
  private let dials = DialSlot()
  private var searchBinding: LiveSearchBinding?
  /// UCU's switch for Electron apps and Chromium browsers (Deck, Slack, VS Code, Brave...): their page
  /// is invisible to accessibility until it is on. Shared with UCU so the two never fight over an app.
  private let pages: DriverPageAccess?

  init(activity: ActivityTap?, electron: ElectronAccess? = nil) {
    self.activity = activity
    self.pages = electron.map { DriverPageAccess($0) }
    if Self.readsText { LiveTextRecognizer.warmUp() }
  }

  /// Words read off the frame become items (docs/apexdriver/visible-text-targets.md). Practice keeps its
  /// exact accessibility projection.
  #if APEX_DRIVER_PRACTICE
  static let readsText = false
  #else
  static let readsText = true
  #endif

  /// The app has an accessibility window with this number that holds something (a strip holds nothing).
  /// `seconds` is what is left of the bind's shared probe budget.
  private func usableWindow(_ row: LiveTargetChoice.Row, within seconds: Double) -> Bool {
    ax.withDeadline(seconds) {
      guard let window = BackgroundSupport.allWindows(root: AXUIElementCreateApplication(row.pid))
        .first(where: { windowNumber($0) == CGWindowID(row.windowID) }) else { return false }
      return !((attr(window, kAXChildrenAttribute) as? [AXUIElement]) ?? []).isEmpty
    }
  }

  func navigate(_ request: BrowserNavigation, guardOpen: () -> Bool) -> BrowserNavigation.Outcome {
    request.open(guardOpen: guardOpen)
  }

  func resolveApp(_ name: String) -> Result<AppDirectory.App, Refusal> { AppDirectory.resolve(name) }

  /// The bound window's first web area (breadth-first, so the page before any frame inside it): its address's
  /// host and the browser's own "finished loading" flag. Bounded like `ElectronAccess.webAreaPresent`.
  func page() throws -> LivePage {
    guard let t = target, !t.app.isTerminated, windowNumber(t.window) == t.windowID else { throw Refusal("target_gone") }
    return ax.withDeadline(0.5) {
      var url: URL?, loaded: Bool?
      let result = LivePageTracker.document(t.window, isWebArea: { node in
        string(node, kAXRoleAttribute).map { $0 == "AXWebArea" }
      }, onFirst: { node in
        // Preserve the first page's handoff result even when checking the
        // rest of the window for a second top-level document exhausts the budget.
        url = attr(node, kAXURLAttribute).flatMap { CFGetTypeID($0) == CFURLGetTypeID() ? ($0 as! URL) : nil }
        loaded = attr(node, "AXLoaded") as? Bool
      }, children: { node in
        // The preceding role read sets a bounded timeout. Missing children
        // are normal for a leaf. A timeout is not proof of an empty subtree.
        var value: CFTypeRef?
        switch AXUIElementCopyAttributeValue(node, kAXChildrenAttribute as CFString, &value) {
        case .success: return value as? [AXUIElement]
        case .attributeUnsupported, .noValue: return []
        default: return nil
        }
      })
      return LivePage(host: url?.host, loaded: loaded, revision: result.unique ? pageTracker.revision(url) : nil)
    }
  }

  // MARK: target

  static func windowRows() -> [LiveTargetChoice.Row] {
    let rows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    return rows.compactMap { row in
      guard let pid = row[kCGWindowOwnerPID as String] as? Int32, let number = row[kCGWindowNumber as String] as? Int,
        let bounds = row[kCGWindowBounds as String] as? NSDictionary, let frame = CGRect(dictionaryRepresentation: bounds)
      else { return nil }
      return LiveTargetChoice.Row(pid: pid, windowID: UInt32(number), layer: row[kCGWindowLayer as String] as? Int ?? 0,
        alpha: row[kCGWindowAlpha as String] as? Double ?? 1, frame: frame)
    }
  }

  func bindTarget() throws -> LiveTargetInfo { try bindTarget(hint: nil) }

  /// Drops the previous binding (capture, input latch, tap listener) before a new goal binds its own.
  private func releaseTarget() {
    pageTracker.reset()
    searchBinding = nil
    capture?.stop(); capture = nil; captureStarted = false
    if let listener { activity?.remove(listener); self.listener = nil }
    latch.stop()
    target = nil; resolved = nil; lastElementCount = -1
    table = ViewTable<AXUIElement>()
  }

  func bindTarget(hint: LiveTargetHint?) throws -> LiveTargetInfo {
    releaseTarget()
    guard ax.trusted() else { throw Refusal("target_unavailable") }
    #if APEX_DRIVER_PRACTICE
    let row = try PracticeHelper.readyWindow()
    guard let app = NSRunningApplication(processIdentifier: row.pid), PracticeHelper.matches(app)
    else { throw Refusal("target_unavailable") }
    #else
    let ownPID = ProcessInfo.processInfo.processIdentifier
    let bundleOf: (Int32) -> String? = { NSRunningApplication(processIdentifier: $0)?.bundleIdentifier }
    let rows = Self.windowRows()
    let chosen: LiveTargetChoice.Row?
    // One second for all the window probes of this bind, however many windows the app has.
    let usable = LiveTargetChoice.budgeted(1) { [unowned self] row, left in self.usableWindow(row, within: left) }
    if let hint, !LiveTargetChoice.isOwnSurface(hint.bundle, pid: hint.pid, ownPID: ownPID) {
      switch LiveTargetChoice.chooseHinted(rows: rows, hint: hint, bundle: bundleOf, usable: usable) {
      case .success(let row): chosen = row
      case .failure(let refusal): throw refusal
      }
    } else {
      // No hint, or the Island itself was in front: the front-most window that is not the Driver's own.
      chosen = LiveTargetChoice.choose(rows: rows, ownPID: ownPID, bundle: bundleOf, usable: usable)
    }
    guard let row = chosen, let app = NSRunningApplication(processIdentifier: row.pid), !app.isTerminated
    else { throw Refusal("target_unavailable") }
    // Before the first read, so an Electron app or a browser page shows its contents, not just its frame.
    pages?.hold(app)
    #endif
    let root = AXUIElementCreateApplication(row.pid)
    let window = ax.withDeadline(1) { BackgroundSupport.allWindows(root: root).first { windowNumber($0) == CGWindowID(row.windowID) } }
    guard let window, let frame = rect(window) else { throw Refusal("target_unavailable") }
    let title = string(window, kAXTitleAttribute) ?? ""
    target = WindowTarget(app: app, launch: app.launchDate, window: window, windowID: CGWindowID(row.windowID), frame: frame, title: title)
    observedWindowFrame = frame; lastTitle = title
    appName = LiveText.clean(app.localizedName ?? app.bundleIdentifier ?? "")
    latch.setTarget(row.pid); latch.start()
    listener = activity?.add(latch)
    // Capture is optional: without Screen Recording the AX-only projection still works.
    let capture = LiveCapture(windowID: CGWindowID(row.windowID))
    self.capture = capture
    let started = DispatchSemaphore(value: 0)
    var ok = false
    capture.start { result in if case .success = result { ok = true }; started.signal() }
    _ = started.wait(timeout: .now() + 3)
    captureStarted = ok
    return LiveTargetInfo(app: appName, windowTitle: LiveText.clean(title), bundleID: app.bundleIdentifier, pid: row.pid)
  }

  // MARK: observe

  private struct WindowState { let bounds: CGRect?; let onScreen: Bool }
  private func windowState(_ id: CGWindowID) -> WindowState {
    let info = CGWindowListCopyWindowInfo(.optionIncludingWindow, id) as? [[String: Any]]
    guard let row = info?.first else { return WindowState(bounds: nil, onScreen: false) }
    let bounds = (row[kCGWindowBounds as String] as? NSDictionary).flatMap { CGRect(dictionaryRepresentation: $0) }
    return WindowState(bounds: bounds, onScreen: row[kCGWindowIsOnscreen as String] as? Bool ?? false)
  }

  private static func identical(_ a: AXUIElement, _ b: AXUIElement) -> Bool { CFEqual(a, b) }

  func observe(view: UInt64, detail: String, crop: [Int]?, exempt: [CGRect]) throws -> [String: Any] {
    guard var t = target, let capture else { throw Refusal("target_unavailable") }
    #if APEX_DRIVER_PRACTICE
    try PracticeHelper.check(t)
    #endif
    let wantImage = detail == "ax+image"
    let state = windowState(t.windowID)
    let live = !t.app.isTerminated && windowNumber(t.window) == t.windowID && rect(t.window) != nil
    var withheld: LiveWithheld?
    var read: LiveProjector.Read
    var frozen: FrozenSample?
    if !live || !state.onScreen {
      withheld = .targetGone
      read = LiveProjector.Read(nodes: [], ax: LiveAXRead(windowID: t.windowID, frame: observedWindowFrame, elements: [], childSurfaces: 0))
    } else {
      let frame = rect(t.window) ?? t.frame
      t = WindowTarget(app: t.app, launch: t.launch, window: t.window, windowID: t.windowID, frame: frame,
        title: string(t.window, kAXTitleAttribute) ?? "")
      target = t
      if !Self.near(frame, observedWindowFrame) { capture.noteScene(.geometry) }
      if t.title != lastTitle { capture.noteScene(.identity); lastTitle = t.title }
      observedWindowFrame = frame
      read = projector.read(window: t.window, windowID: t.windowID, frame: frame)
      if read.ax.elements.count != lastElementCount, lastElementCount >= 0 { capture.noteScene(.axStructure) }
      lastElementCount = read.ax.elements.count
      if windowFullyCovered(t.windowID) {
        withheld = .occluded
      } else if wantImage || (Self.readsText && captureStarted) {
        capture.noteWindow(frame: state.bounds ?? frame, visible: state.onScreen && !BackgroundSupport.isMinimized(t.window))
        // One frame per step: the image for `ax+image`, and the words on it for every step.
        if captureStarted, let shot = capture.freezeWithPixels() {
          // Coherence: AX before capture, the frozen sample, and an AX re-read after it.
          let after = projector.read(window: t.window, windowID: t.windowID, frame: frame)
          let verdict = LiveVerifier.coherence(before: read.ax, sampleWindowFrame: shot.sample.windowFrame, after: after.ax,
            same: Self.identical)
          if wantImage { frozen = shot.sample; withheld = verdict }
          // Words join only a coherent read; otherwise this step is the plain accessibility one.
          if Self.readsText, verdict == nil {
            read = withText(read, pixels: shot.pixels, windowFrame: shot.sample.windowFrame, window: t, exempt: exempt)
          }
        } else if wantImage {
          withheld = .captureUnavailable
        }
      }
    }
    let scene = capture.revisions.scene
    let observation = try projector.project(view: view, scene: scene, app: appName, title: LiveText.clean(t.title), read: read,
      frozen: frozen, wantImage: wantImage, withheld: withheld, table: &table)
    searchBinding = LiveSearchBinding(observation)
    resolved = nil
    guard let data = try? JSONEncoder().encode(observation),
      let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { throw Refusal("capture_unavailable") }
    return object
  }

  private static func near(_ a: CGRect, _ b: CGRect, _ tolerance: CGFloat = LiveVerifier.frameTolerance) -> Bool {
    abs(a.minX - b.minX) <= tolerance && abs(a.minY - b.minY) <= tolerance
      && abs(a.width - b.width) <= tolerance && abs(a.height - b.height) <= tolerance
  }

  // MARK: words on the frame

  /// Lines of text the frame shows and the accessibility tree leaves out, each backed by the element under it in
  /// the bound window. Never throws: on any trouble (recognition slow or failing, a buffer whose shape no longer
  /// matches the window) the read is returned unchanged.
  private func withText(_ read: LiveProjector.Read, pixels: CVPixelBuffer, windowFrame: CGRect, window t: WindowTarget,
    exempt: [CGRect]) -> LiveProjector.Read {
    let room = LiveObservationBuilder.maxElements - read.nodes.count
    let width = Double(CVPixelBufferGetWidth(pixels)), height = Double(CVPixelBufferGetHeight(pixels))
    guard room > 0, windowFrame.width >= 1, windowFrame.height >= 1, width >= 1, height >= 1 else { return read }
    let aspect = Double(windowFrame.width / windowFrame.height)
    guard abs(width / height - aspect) <= 0.02 * aspect,
      case .success(let found) = LiveTextRecognizer.recognize(pixels, budget: 0.7) else { return read }
    let lines = found.map { LiveTextLine(text: LiveText.clean($0.text), box: LiveTextMerge.globalBox($0.box, windowFrame: windowFrame)) }
    let chosen = LiveTextMerge.select(lines, nodes: read.nodes, windowFrame: windowFrame, exempt: exempt, room: room)
    guard !chosen.isEmpty else { return read }
    var nodes = read.nodes
    let root = AXUIElementCreateApplication(t.app.processIdentifier)
    // One budget for every lookup; lines past it are dropped.
    let deadline = ProcessInfo.processInfo.systemUptime + 0.3
    ax.withDeadline(0.3) {
      for line in chosen where ProcessInfo.processInfo.systemUptime < deadline {
        guard let backed = backing(line, root: root, window: t.window) else { continue }
        var node = LiveNode(role: "AXStaticText", label: line.text, frame: line.box, actions: ["AXPress"], handle: backed.element)
        node.recognized = LiveRecognized(point: CGPoint(x: line.box.midX, y: line.box.midY), box: line.box,
          text: LiveTextMerge.key(line.text), backingRole: backed.role, backingFrame: backed.frame, backingSignature: backed.signature)
        nodes.append(node)
      }
    }
    return LiveProjector.Read(nodes: nodes, ax: read.ax)
  }

  /// The element under the line's centre, when it belongs to the bound window, holds that point, and is
  /// neither protected nor secure.
  private func backing(_ line: LiveTextLine, root: AXUIElement, window: AXUIElement)
    -> (element: AXUIElement, role: String, frame: CGRect, signature: String)? {
    let centre = CGPoint(x: line.box.midX, y: line.box.midY)
    var found: AXUIElement?
    AXUIElementSetMessagingTimeout(root, 0.1)
    guard AXUIElementCopyElementAtPosition(root, Float(centre.x), Float(centre.y), &found) == .success, let e = found,
      let frame = rect(e), frame.insetBy(dx: -1, dy: -1).contains(centre) else { return nil }
    let live = Self.liveRead(e)
    guard !Policy.protectedRole(live.rawRole, live.subrole), !live.secure, belongs(e, to: window) else { return nil }
    return (e, live.role, frame, live.signature)
  }

  /// `e` sits in `window` itself: its AXWindow, or else an ancestor within 64 levels (web pages run deep).
  private func belongs(_ e: AXUIElement, to window: AXUIElement) -> Bool {
    if let owner = element(e, kAXWindowAttribute) { return CFEqual(owner, window) }
    var current = e
    for _ in 0..<64 {
      if CFEqual(current, window) { return true }
      guard let parent = element(current, kAXParentAttribute) else { return false }
      current = parent
    }
    return false
  }

  /// Role, enabled state and signature of a live element, exactly as `revalidate` compares them.
  static func liveRead(_ e: AXUIElement) -> (role: String, rawRole: String, subrole: String, enabled: Bool, secure: Bool, signature: String) {
    let subrole = string(e, kAXSubroleAttribute) ?? ""
    let rawRole = string(e, kAXRoleAttribute) ?? ""
    let enabled = (attr(e, kAXEnabledAttribute) as? Bool) ?? true
    let secure = subrole == "AXSecureTextField" || rawRole == "AXSecureTextField"
    let label = string(e, kAXTitleAttribute).flatMap { $0.isEmpty ? nil : $0 } ?? string(e, kAXDescriptionAttribute) ?? ""
    let signature = LiveEntry<AXUIElement>.signature(label: label, value: secure ? nil : LiveProjector.valueText(e),
                                                    enabled: enabled, secure: secure)
    return (rawRole == "AXSecureTextField" ? "AXTextField" : rawRole, rawRole, subrole, enabled, secure, signature)
  }

  /// Right before a click on a word read off the frame: the same words must still be at that spot in a capture
  /// taken now. A scroll can swap a title under an unchanged container, which no accessibility check sees.
  private func recheck(_ rec: LiveRecognized, windowFrame: CGRect) throws {
    guard #available(macOS 14.0, *), let capture else { throw Refusal("capture_unavailable") }
    let bounds = CGRect(origin: .zero, size: windowFrame.size)
    let local = rec.box.offsetBy(dx: -windowFrame.minX, dy: -windowFrame.minY).insetBy(dx: -6, dy: -4).intersection(bounds)
    guard !local.isNull, local.width >= 4, local.height >= 4, let image = capture.captureRegion(local, windowSize: windowFrame.size, timeout: 0.5),
      case .success(let lines) = LiveTextRecognizer.recognize(image, budget: 0.5) else { throw Refusal("capture_unavailable") }
    let centreY = rec.point.y - windowFrame.minY
    let same = lines.contains { line in
      abs(local.minY + (1 - line.box.midY) * local.height - centreY) <= max(4, rec.box.height / 2)
        && LiveTextMerge.sameText(line.text, rec.text)
    }
    guard same else { throw Refusal("content_changed") }
  }

  // MARK: revalidate

  private static let scrollRoles: Set<String> = ["AXScrollArea", "AXList", "AXTable", "AXOutline"]

  /// A wheel can be consumed by a nested scroller even when the original
  /// list is still an ancestor. Stop at the first scrollable owner.
  static func checkScrollOwner<Node>(_ expected: Node, expectedRole: String, hit: Node?,
    role: (Node) -> String?, parent: (Node) -> Node?, same: (Node, Node) -> Bool,
    checkOpen: () throws -> Void) throws {
    var candidate = hit
    for _ in 0..<8 {
      try checkOpen()
      guard let node = candidate, let current = role(node), !current.isEmpty else { break }
      if scrollRoles.contains(current) {
        guard current == expectedRole, same(node, expected) else { break }
        try checkOpen()
        return
      }
      if same(node, expected) || LiveObservationBuilder.actionableRoles.contains(current)
        || ["AXSecureTextField", "AXScrollBar", "AXWebArea", "AXWindow"].contains(current) { break }
      candidate = parent(node)
    }
    throw LiveNotDelivered(code: "target_changed")
  }

  /// The element under `point` is `entry` or one of its descendants (a button's label, a row's cell).
  private func hit(_ point: CGPoint, is entry: AXUIElement, pid: pid_t) -> Bool {
    var found: AXUIElement?
    guard AXUIElementCopyElementAtPosition(AXUIElementCreateApplication(pid), Float(point.x), Float(point.y), &found) == .success,
      var current = found else { return false }
    for _ in 0..<8 {
      if CFEqual(current, entry) { return true }
      guard let parent = element(current, kAXParentAttribute) else { return false }
      current = parent
    }
    return false
  }

  func revalidate(view: UInt64, ref: String, exempt: [CGRect]) throws {
    guard let t = target, !t.app.isTerminated, windowNumber(t.window) == t.windowID, let windowFrame = rect(t.window)
    else { throw Refusal("target_gone") }
    guard Self.near(windowFrame, observedWindowFrame) else { throw Refusal("moved") }
    let entry = try table.resolve(ref: ref, view: view)
    let live = Self.liveRead(entry.handle)
    guard !Policy.protectedRole(live.rawRole, live.subrole) else { throw Refusal("protected_field") }
    let read = LiveElementRead(handle: entry.handle, role: live.role, enabled: live.enabled, frame: rect(entry.handle),
      windowFrame: windowFrame, signature: live.signature)
    switch LiveVerifier.revalidate(entry, live: read, exempt: exempt, same: Self.identical) {
    case .failure(let refusal): throw refusal
    case .success(let ok):
      // Hit-test: the point we would click must still land on this element, not on something over it.
      guard hit(ok.point, is: entry.handle, pid: t.app.processIdentifier) else { throw Refusal("occluded") }
      if let rec = entry.recognized { try recheck(rec, windowFrame: windowFrame) }
      resolved = (view, ref, ok.point)
    }
  }

  /// For acts that name no element: the bound window is alive, unmoved and the same one observed.
  func revalidateWindow(view: UInt64, exempt: [CGRect]) throws {
    guard let t = target, !t.app.isTerminated, windowNumber(t.window) == t.windowID, let windowFrame = rect(t.window)
    else { throw Refusal("target_gone") }
    guard Self.near(windowFrame, observedWindowFrame) else { throw Refusal("moved") }
    resolved = nil
  }

  // MARK: deliver

  /// Codes `Input` throws before posting anything. Everything else thrown inside an input call may
  /// follow a posted event, so it stays `uncertain`.
  private static let beforePosting = ["point_outside_window", "invalid_arguments", "target_changed", "window_moved_or_closed",
    "app_would_not_come_forward", "point_on_computer_use_prompt", "event_creation_failed"]
  static func shortCode(_ error: Error) -> String {
    let raw = (error as? Refusal)?.code ?? "not_delivered"
    let first = raw.split(whereSeparator: { $0 == ";" || $0 == " " }).first.map(String.init) ?? "not_delivered"
    return String(first.prefix(48))
  }

  private func thumbnailView(_ t: WindowTarget, id: String) -> ActionView {
    ActionCheck.observe(ax.view(t.app), targetWindowID: t.windowID) { windowID in
      guard #available(macOS 14.2, *) else { return nil }
      return WindowScreenshot(latch: self.latch).thumbnail(id: id, app: t.app, windowID: windowID)
    }
  }

  func deliver(_ act: LiveAct, view: UInt64, id: String, guardOpen: () throws -> Void) throws -> Bool? {
    guard let t = target else { throw LiveNotDelivered(code: "stale") }
    // Keyboard acts may name no element; everything else (and a targeted type_text) needs the
    // ref `revalidate` just resolved, in this view.
    var entry: LiveEntry<AXUIElement>?
    var point = CGPoint.zero
    if let ref = act.ref {
      guard let r = resolved, r.view == view, r.ref == ref else { throw LiveNotDelivered(code: "stale") }
      entry = try table.resolve(ref: ref, view: view)
      point = r.point
    } else if resolved != nil {
      throw LiveNotDelivered(code: "stale")
    }
    #if APEX_DRIVER_PRACTICE
    try PracticeHelper.check(t)
    guard t.app.isActive else { throw LiveNotDelivered(code: "target_changed") }
    // Stamp pointer events for the fixture even if focus changes during dispatch.
    let delivery = DeliveryMode.background
    #else
    let delivery = DeliveryMode.foreground
    #endif
    let input = Input(ax: ax, latch: latch, fullAccess: false)
    var watch: AXChangeWatch?
    defer { watch?.stop(); CursorOverlayIntegration.hideAfterAction() }
    var acting = false
    // Set by `goingOut` right before the first click, wheel event, key or text write could reach the app, including
    // a click made only to focus a field. From then on nothing thrown is "not delivered" (`settled`).
    var sent = false
    // Where a type_text with a ref must type, fixed when its field took focus.
    var keyTarget: KeyTarget<AXUIElement>?
    // Stop, a takeover or the input latch. Checked on every pass of a wait.
    func stillOpen() throws {
      try guardOpen()
      try latch.check(id)
      // The hover or a previous wheel event may have put a different list
      // under the pointer. Check before moving and again before every wheel.
      if case .scroll = act, let entry, Self.scrollRoles.contains(entry.role) {
        var hit: AXUIElement?
        let root = AXUIElementCreateApplication(t.app.processIdentifier)
        guard let frame = rect(entry.handle), Self.near(frame, entry.frame),
          (attr(entry.handle, kAXEnabledAttribute) as? Bool) != false,
          AXUIElementCopyElementAtPosition(root, Float(point.x), Float(point.y), &hit) == .success
        else { throw LiveNotDelivered(code: "target_changed") }
        try Self.checkScrollOwner(entry.handle, expectedRole: entry.role, hit: hit,
          role: { string($0, kAXRoleAttribute) }, parent: { element($0, kAXParentAttribute) },
          same: { CFEqual($0, $1) }, checkOpen: { try guardOpen(); try self.latch.check(id) })
        if delivery == .foreground, NSWorkspace.shared.frontmostApplication?.processIdentifier != t.app.processIdentifier {
          throw LiveNotDelivered(code: "target_changed")
        }
        try guardOpen()
        try latch.check(id)
        return
      }
      // Input calls this again after the hover delay, immediately before each
      // down event. A hover may have changed the query or covered the button.
      guard let pair = searchBinding, case .click(let ref) = act, pair.button == ref else { return }
      try pair.check(act, view: view) { fieldRef in
        guard let button = entry, let field = try? self.table.resolve(ref: fieldRef, view: view),
              field.recognized == nil, button.recognized == nil,
              self.belongs(field.handle, to: t.window), let frame = rect(field.handle),
              Self.near(frame, field.frame), self.hit(point, is: button.handle, pid: t.app.processIdentifier)
        else { return nil }
        let control = Self.liveRead(button.handle)
        let live = Self.liveRead(field.handle)
        guard control.enabled, control.role == button.role, control.signature == button.signature,
              !live.secure, !Policy.protectedRole(live.rawRole, live.subrole), live.enabled,
              live.role == field.role, live.signature == field.signature else { return nil }
        // The projection may be cleaned or truncated. Compare the entire raw value.
        return LiveProjector.valueText(field.handle)
      }
      if delivery == .foreground, NSWorkspace.shared.frontmostApplication?.processIdentifier != t.app.processIdentifier {
        throw LiveNotDelivered(code: "target_changed")
      }
      try guardOpen()
      try latch.check(id)
    }
    // The last check before input can reach the app, made after every slow read (review of 5a770b59: a focus check
    // can take a busy app's whole AX timeout, and Stop or another app coming forward in that time must still stop
    // the input). Passing it marks the delivery begun.
    func goingOut(_ mode: DeliveryMode) throws {
      try Self.lastCheck(mode, stillOpen: stillOpen,
        targetInFront: { NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier })
      sent = true
    }
    do {
      let (before, after, _) = try ActionCheck.run(targetPID: t.app.processIdentifier, background: false,
        validate: {
          try guardOpen(); try self.latch.check(id); try self.ax.verify(t)
          if let entry { guard Self.near(rect(entry.handle) ?? .zero, entry.frame) else { throw Refusal("moved") } }
        },
        focus: {
          try guardOpen()
          let wasFront = NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier
          try self.ax.focus(t)
          // Coming to the front repaints the title bar; that must not count as the action's effect.
          if !wasFront { Thread.sleep(forTimeInterval: 0.15) }
        },
        front: {
          let app = NSWorkspace.shared.frontmostApplication
          return (app?.processIdentifier, app?.localizedName ?? "")
        },
        prepare: {
          try guardOpen()
          if case .replace = act, let entry { try self.focusField(entry.handle, window: t) }
          if case .typeText(let ref, _) = act {
            keyTarget = try self.prepareTyping(entry: ref == nil ? nil : entry, point: point, window: t, input: input, id: id,
              mode: delivery, goingOut: { try goingOut(delivery) })
          }
        },
        observe: { self.thumbnailView(t, id: id) },
        act: {
          acting = true
          watch = AXChangeWatch(pid: t.app.processIdentifier)
          try guardOpen()
          #if APEX_DRIVER_PRACTICE
          try PracticeHelper.check(t)
          guard t.app.isActive else { throw LiveNotDelivered(code: "target_changed") }
          #endif
          switch act {
          case .click:
            do {
              try input.click(at: point, button: "left", count: 1, target: t, id: id, mode: delivery,
                beforePost: { try goingOut(delivery) })
            } catch let e as Refusal where Self.beforePosting.contains(where: { e.code.hasPrefix($0) }) {
              throw LiveNotDelivered(code: Self.shortCode(e))
            }
          case .scroll(_, let direction, let steps):
            do {
              try input.scroll(at: point, direction: direction, amount: steps, target: t, id: id, mode: delivery,
                beforePost: { try goingOut(delivery) })
            } catch let e as Refusal where Self.beforePosting.contains(where: { e.code.hasPrefix($0) }) {
              throw LiveNotDelivered(code: Self.shortCode(e))
            }
          case .replace(_, let text):
            guard let entry else { throw LiveNotDelivered(code: "stale") }
            try self.replace(text, field: entry.handle, window: t, id: id, input: input, guardOpen: guardOpen,
              goingOut: { try goingOut(delivery) })
          case .typeText(_, let text):
            try self.typeText(text, into: keyTarget, window: t, id: id, input: input, mode: delivery,
              stillOpen: stillOpen, goingOut: goingOut)
          case .pressKey(let keys):
            try self.pressKey(keys, window: t, id: id, input: input, mode: delivery, goingOut: { try goingOut(delivery) })
          }
        },
        wait: { seconds in if let watch { watch.wait(seconds) } else { Thread.sleep(forTimeInterval: seconds) } },
        now: { ProcessInfo.processInfo.systemUptime },
        // Stream-backed reference and after-samples when the bound stream is delivering; otherwise
        // (nil) the one-shot behaviour is unchanged.
        envelope: captureStarted ? { self.capture?.envelopeSnapshot() } : nil,
        streamAfter: captureStarted ? { time in self.capture?.latestFrame(after: time) } : nil)
      return ActionCheck.changed(before, after)
    } catch {
      throw Self.settled(error, sent: sent, acting: acting)
    }
  }

  /// What an error thrown while delivering means for the receipt. Once a click, wheel event, key or text write may
  /// have gone out (`sent`), whatever threw is uncertain: Stop between two batches of keys is not "nothing sent"
  /// (review of 5a770b59). Before that: before the act phase, a clean refusal; inside it, only the cases the caller
  /// already proved come before posting (`LiveNotDelivered`) stay refusals.
  static func settled(_ error: Error, sent: Bool, acting: Bool) -> Error {
    if let e = error as? LiveNotDelivered { return sent ? Refusal("\(e.code); delivery_uncertain") : e }
    return acting || sent ? error : LiveNotDelivered(code: shortCode(error))
  }

  /// `goingOut`'s check, the last before input can reach the app: nothing has stopped (`stillOpen`: Stop, a takeover
  /// or the latch) and, sending in the foreground, the target is still in front. `stillOpen` runs again after the
  /// front read (review of 86083a27), so a Stop landing during that read still stops the input.
  static func lastCheck(_ mode: DeliveryMode, stillOpen: () throws -> Void, targetInFront: () -> Bool) throws {
    try stillOpen()
    if mode == .foreground, !targetInFront() { throw LiveNotDelivered(code: "target_changed") }
    try stillOpen()
  }

  // MARK: type_text / press_key

  /// A named target gets keyboard focus first: AXFocused, else one click on the revalidated point (`goingOut` is the
  /// last check before that click, and marks it sent). A word read off the frame is only a place to click: it never
  /// takes AXFocused (its backing element may be a whole page). After a click, the field it went into must hold
  /// focus — the named element itself or something in it, or an editable element of the bound window that holds
  /// the clicked point — or nothing is typed. A field elsewhere that merely kept focus (the address bar) never gets
  /// the text. Returns where the keys must land, which `typeText` checks again before every key. Nothing here types.
  private func prepareTyping(entry: LiveEntry<AXUIElement>?, point: CGPoint, window t: WindowTarget, input: Input,
    id: String, mode: DeliveryMode, goingOut: () throws -> Void) throws -> KeyTarget<AXUIElement>? {
    guard let entry else { return nil }
    let role = string(entry.handle, kAXRoleAttribute) ?? ""
    let subrole = string(entry.handle, kAXSubroleAttribute) ?? ""
    guard !Policy.protectedRole(role, subrole) else { throw Refusal("protected_field") }
    if entry.recognized == nil {
      var settable: DarwinBoolean = false
      if AXUIElementIsAttributeSettable(entry.handle, kAXFocusedAttribute as CFString, &settable) == .success, settable.boolValue,
        AXUIElementSetAttributeValue(entry.handle, kAXFocusedAttribute as CFString, kCFBooleanTrue) == .success {
        return .named(entry.handle)
      }
    }
    try input.click(at: point, button: "left", count: 1, target: t, id: id, mode: mode, beforePost: goingOut)
    Thread.sleep(forTimeInterval: 0.1)
    guard let focused = focusedElement(t) else { throw Refusal("not_a_text_field") }
    let named = entry.recognized == nil && within(focused, entry.handle)
    guard named || Self.clickedInto(point, focused: rect(focused), editable: editable(focused),
      inWindow: belongs(focused, to: t.window)) else { throw Refusal("not_a_text_field") }
    return .field(focused)
  }

  /// `e` is `container`, or sits inside it.
  private func within(_ e: AXUIElement, _ container: AXUIElement) -> Bool {
    var current: AXUIElement? = e
    for _ in 0..<16 {
      guard let c = current else { return false }
      if CFEqual(c, container) { return true }
      current = element(c, kAXParentAttribute)
    }
    return false
  }

  /// Where a type_text's keys must land, fixed before the first key (review of a40dba3c).
  enum KeyTarget<Element> {
    /// The named element took AXFocused: focus on it or anything inside it. The first key pins the exact element.
    case named(Element)
    /// Focus went in with a click and was checked: this element exactly.
    case field(Element)
    /// No field named: whatever held focus when typing began (nil when the app doesn't say).
    case cursor(Element?)

    /// The element the keys were checked against; nil until a named element's focus is seen, or if the app doesn't say.
    var element: Element? {
      switch self {
      case .named: return nil
      case .field(let e): return e
      case .cursor(let e): return e
      }
    }
  }

  /// Right before keys go out: focus is still where this type_text was fixed to type, it is not a password
  /// field, and (typing in the foreground) its app is still in front. Returns what the next keys check against,
  /// or nil to type nothing more. Focus moved by the page, a pop-up or another app between the field's check and
  /// the keys (review of a40dba3c) stops the typing instead of sending the rest somewhere else.
  static func keysMayGo<E>(to target: KeyTarget<E>, focused: E?, frontmost: Bool, same: (E, E) -> Bool,
    within: (E, E) -> Bool, protected: (E) -> Bool) -> KeyTarget<E>? {
    guard frontmost else { return nil }
    if let focused, protected(focused) { return nil }
    switch target {
    case .named(let e):
      guard let focused, within(focused, e) else { return nil }
      return .field(focused)
    case .field(let e):
      guard let focused, same(focused, e) else { return nil }
      return target
    case .cursor(let e):
      switch (focused, e) {
      case (nil, nil): return target
      case (let f?, let c?) where same(f, c): return target
      default: return nil
      }
    }
  }

  /// Right before a batch of keys: `keysMayGo`, waiting up to `wait` seconds for focus to land with no key going out
  /// meanwhile. Stop, a takeover or the latch (`stillOpen`) end the wait on the next pass. Focus is read before the
  /// front app, and `go` — the last check before the key, which marks it sent — runs after both, since each read can
  /// take a busy app's whole AX timeout (review of 5a770b59): what the reads approved is used only if nothing stopped
  /// and no other app came forward in the meantime. Throws `field_focus_changed` if focus never comes right.
  static func awaitKeys<E>(_ target: KeyTarget<E>, wait: Double, stillOpen: () throws -> Void, focused: () -> E?,
    frontmost: () -> Bool, go: () throws -> Void, same: (E, E) -> Bool, within: (E, E) -> Bool, protected: (E) -> Bool,
    now: () -> Double, sleep: (Double) -> Void) throws -> KeyTarget<E> {
    let deadline = now() + wait
    while true {
      try stillOpen()
      let focus = focused()
      if let next = keysMayGo(to: target, focused: focus, frontmost: frontmost(), same: same, within: within,
        protected: protected) {
        try go()
        return next
      }
      guard now() < deadline else { throw LiveNotDelivered(code: "field_focus_changed") }
      sleep(0.05)
    }
  }

  /// `awaitKeys` against the live app. Before the first key it allows 0.5 s, since a named element's AXFocused can
  /// land a moment later (Chromium moves focus asynchronously); later, 0.2 s for a busy app's slow answer.
  private func checkKeys(_ target: KeyTarget<AXUIElement>, window t: WindowTarget, mode: DeliveryMode, first: Bool,
    stillOpen: () throws -> Void, goingOut: (DeliveryMode) throws -> Void) throws -> KeyTarget<AXUIElement> {
    try Self.awaitKeys(target, wait: first ? 0.5 : 0.2, stillOpen: stillOpen, focused: { focusedElement(t) },
      frontmost: { mode == .background || NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier },
      go: { try goingOut(mode) }, same: { CFEqual($0, $1) }, within: within,
      protected: { Policy.protectedRole(string($0, kAXRoleAttribute) ?? "", string($0, kAXSubroleAttribute) ?? "") },
      now: { ProcessInfo.processInfo.systemUptime }, sleep: { Thread.sleep(forTimeInterval: $0) })
  }

  /// After a click on a word read off the frame: focus went into the field under the click. The focused element
  /// is editable, in the bound window, and holds the clicked point (2 pt of slack for its border).
  static func clickedInto(_ point: CGPoint, focused frame: CGRect?, editable: Bool, inWindow: Bool) -> Bool {
    guard editable, inWindow, let frame else { return false }
    return frame.insetBy(dx: -2, dy: -2).contains(point)
  }

  /// Keyboard input lands as text here: a text role, or an element that takes text at its caret.
  private func editable(_ e: AXUIElement) -> Bool {
    let role = string(e, kAXRoleAttribute) ?? "", subrole = string(e, kAXSubroleAttribute) ?? ""
    guard !Policy.protectedRole(role, subrole), role != "AXSecureTextField", subrole != "AXSecureTextField" else { return false }
    return ActionCheck.textRoles.contains(role) || selectedTextSettable(e)
  }

  /// The element holding keyboard focus in the target app, if it can be read.
  private func focusedElement(_ t: WindowTarget) -> AXUIElement? {
    element(AXUIElementCreateApplication(t.app.processIdentifier), kAXFocusedUIElementAttribute)
  }

  /// UCU's own typing (Unicode key events to the target app; a newline is Return, a tab is Tab).
  /// Text is never replaced. Only if no event was posted and the keyboard route is unavailable does a
  /// text area take the text through AXSelectedText at the caret.
  private func typeText(_ text: String, into prepared: KeyTarget<AXUIElement>?, window t: WindowTarget, id: String,
    input: Input, mode: DeliveryMode, stillOpen: () throws -> Void, goingOut: (DeliveryMode) throws -> Void) throws {
    let focused = focusedElement(t)
    if let focused {
      let role = string(focused, kAXRoleAttribute) ?? "", subrole = string(focused, kAXSubroleAttribute) ?? ""
      guard !Policy.protectedRole(role, subrole) else { throw LiveNotDelivered(code: "protected_field") }
    }
    var keys = prepared ?? .cursor(focused)
    var attempted = 0
    do {
      try input.type(text, target: t, id: id, mode: mode, beforePost: {
        keys = try self.checkKeys(keys, window: t, mode: mode, first: attempted == 0, stillOpen: stillOpen, goingOut: goingOut)
        attempted += 1
      })
    } catch let e as Refusal where attempted == 0 && Self.beforePosting.contains(where: { e.code.hasPrefix($0) }) {
      // No key was sent. Fall back to the caret of a text area, which is an insert, not a replace, and only into
      // the element the keys were fixed to. No key goes out, so the app need not be in front; Stop and a takeover
      // are still checked last, right before the write.
      let checked = try checkKeys(keys, window: t, mode: .background, first: true, stillOpen: stillOpen, goingOut: { _ in })
      guard let field = checked.element, ActionCheck.textRoles.contains(string(field, kAXRoleAttribute) ?? ""),
        selectedTextSettable(field)
      else { throw LiveNotDelivered(code: Self.shortCode(e)) }
      try goingOut(.background)
      guard AXUIElementSetAttributeValue(field, kAXSelectedTextAttribute as CFString, text as CFString) == .success
      else { throw LiveNotDelivered(code: "selected_text_failed") }
    }
  }

  private func selectedTextSettable(_ field: AXUIElement) -> Bool {
    var settable: DarwinBoolean = false
    return AXUIElementIsAttributeSettable(field, kAXSelectedTextAttribute as CFString, &settable) == .success && settable.boolValue
  }

  private func pressKey(_ keys: String, window t: WindowTarget, id: String, input: Input, mode: DeliveryMode,
    goingOut: () throws -> Void) throws {
    guard let name = LiveKeys.ucuName(keys) else { throw LiveNotDelivered(code: "unsupported_key") }
    do { try input.key(name, target: t, id: id, mode: mode, beforePost: goingOut) }
    catch let e as Refusal where e.code.hasPrefix("unsupported_key") || e.code.hasPrefix("shortcut_blocked") {
      throw LiveNotDelivered(code: Self.shortCode(e))
    }
  }

  // MARK: replace_field (foreground)

  private func focusField(_ field: AXUIElement, window t: WindowTarget) throws {
    let role = string(field, kAXRoleAttribute) ?? ""
    guard ActionCheck.textRoles.contains(role) else { throw Refusal("not_a_text_field") }
    guard attr(field, kAXEnabledAttribute) as? Bool != false else { throw Refusal("disabled") }
    var settable: DarwinBoolean = false
    guard AXUIElementIsAttributeSettable(field, kAXValueAttribute as CFString, &settable) == .success, settable.boolValue
    else { throw Refusal("field_not_editable") }
    let result = AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue)
    guard result == .success else { throw Refusal("field_focus_failed") }
    guard let original = string(field, kAXValueAttribute) else { throw Refusal("field_not_readable") }
    var range = CFRange(location: 0, length: original.utf16.count)
    guard let selection = AXValueCreate(.cfRange, &range),
      AXUIElementSetAttributeValue(field, kAXSelectedTextRangeAttribute as CFString, selection) == .success
    else { throw Refusal("selection_failed") }
  }

  private func replace(_ text: String, field: AXUIElement, window t: WindowTarget, id: String, input: Input,
    guardOpen: () throws -> Void, goingOut: () throws -> Void) throws {
    // Second, independent check of the text (the helper's own ApexDriver rules); no Return is ever sent.
    let driver = try ApexDriver(["snapshot": "live", "element": 1, "text": text])
    guard let original = string(field, kAXValueAttribute) else { throw Refusal("field_not_readable") }
    let root = AXUIElementCreateApplication(t.app.processIdentifier)
    func inspect() throws -> ApexDriver.State {
      try guardOpen(); try self.latch.check(id)
      guard let value = string(field, kAXValueAttribute), let caret = selectedRange(field) else { throw Refusal("field_not_readable") }
      return ApexDriver.State(value: value, selection: NSRange(location: caret.location, length: caret.length))
    }
    var attempted = false
    do {
      _ = try driver.replace(original: original, inspect: inspect, post: { key, expected in
        guard case .text(let units) = key else { throw Refusal("return_not_allowed") }
        try expected.validateDispatch(inspect())
        guard same(element(root, kAXFocusedUIElementAttribute), field),
          NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier
        else { throw Refusal("field_focus_changed") }
        try goingOut()
        attempted = true
        #if APEX_DRIVER_PRACTICE
        try PracticeHelper.check(t)
        try input.postPracticeText(units, pid: t.app.processIdentifier)
        #else
        try input.postForegroundText(units)
        #endif
      })
    } catch let e as Refusal {
      // `replace` already says "delivery_uncertain" once a key went out; before that it is a clean refusal. Stop
      // after a key (`LiveNotDelivered` from `guardOpen`) passes through, and `deliver` makes it uncertain.
      if !attempted && !e.code.contains("delivery_uncertain") { throw LiveNotDelivered(code: Self.shortCode(e)) }
      throw e
    }
  }

  // MARK: dial (By Feel)

  func dial(view: UInt64, ref: String, op: String, value: Double?) throws -> (value: Double, min: Double, max: Double) {
    #if APEX_DRIVER_PRACTICE
    guard let target else { throw Refusal("not_allowed") }
    try PracticeHelper.check(target)
    #else
    guard target != nil else { throw Refusal("not_allowed") }
    #endif
    let entry = try table.resolve(ref: ref, view: view)
    // A word read off the frame is backed by whatever is under it, never a dial.
    guard entry.recognized == nil else { throw Refusal("not_allowed") }
    let r = try dials.run(view: view, ref: ref, op: op, value: value, live: AXDialElement(ax: entry.handle))
    return (r.value, r.min, r.max)
  }

  func abortDial() { dials.abort() }

  func close() {
    pageTracker.reset(closing: true)
    guard dials.shutdown() else { return }
    capture?.stop()
    if let listener { activity?.remove(listener) }
    latch.stop()
    pages?.close()
  }
}
#endif
