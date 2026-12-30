#if APEXDRIVER_PREVIEW && !APEX_NIGHTLY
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

  /// Makers whose apps hold passwords: never a target, never listed, never in a picture.
  static let passwordMakers = [
    "com.1password.", "com.agilebits.", "com.bitwarden.", "com.lastpass.", "com.dashlane.", "org.keepassxc.",
    "com.callpod.", "com.nordpass.", "com.nordsec.nordpass", "me.proton.pass", "in.sinew.enpass", "com.markmcguill.strongbox",
    "com.outercorner.secrets", "com.roboform.", "com.siber.roboform", "com.keepersecurity.",
  ]

  /// The Driver's own surfaces (consent window, Island, this helper). They are skipped, not refused:
  /// the person's app sits behind them.
  static func isOwnSurface(_ bundle: String?, pid: Int32, ownPID: Int32) -> Bool {
    if pid == ownPID { return true }
    guard let b = bundle else { return false }
    return isOwnBundle(b)
  }

  /// Every build of ApexDriver (`dev.apexdeck.driver`, `.dev`...) and of the UCU helper: their Stop,
  /// consent and Autopilot switches are never targets.
  static func isOwnBundle(_ bundle: String) -> Bool {
    let b = bundle.lowercased()
    return b == "dev.apexdeck.driver" || b.hasPrefix("dev.apexdeck.driver.") || b.hasPrefix("dev.apexdeck.unified-computer-use")
  }

  /// Apex Deck is an app like any other (the owner asked for full control of it, 2026-12-18). Refused:
  /// the Driver's own apps, a security surface, or a missing or malformed bundle ID.
  static func allowed(_ bundle: String?) -> Bool {
    guard let bundle, Policy.target(bundle) else { return false }
    let id = bundle.lowercased()
    return !isOwnBundle(bundle) && !securityBundles.contains(id) && !passwordMakers.contains { id.hasPrefix($0) }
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
    if hint.exact {
      guard let exact = windows.first(where: { $0.windowID == hint.windowID }), usable(exact) else { return .failure(Refusal("target_gone")) }
      return .success(exact)
    }
    if let id = hint.windowID, let exact = windows.first(where: { $0.windowID == id }), usable(exact) { return .success(exact) }
    guard let front = windows.first(where: { $0.windowID != hint.windowID && usable($0) }) else { return .failure(Refusal("target_gone")) }
    return .success(front)
  }

  /// A correction must not probe a new app or silently switch siblings.
  static func preserved(rows: [Row], ownPID: Int32, pid: Int32, windowID: UInt32,
    bundle: (Int32) -> String?, usable: (Row) -> Bool) -> Row? {
    for row in rows where visible(row) {
      let id = bundle(row.pid)
      if isOwnSurface(id, pid: row.pid, ownPID: ownPID) { continue }
      guard allowed(id) else { return nil }
      guard roomy(row) else { continue }
      guard row.pid == pid, row.windowID == windowID, usable(row) else { return nil }
      return row
    }
    return nil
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
  private var webView: LiveWebView?
  private var matchedTitle: (id:String,view:UInt64)?

  func takeMatchingTitle(id:String,view:UInt64) -> Bool {
    defer { matchedTitle = nil }
    return matchedTitle?.id == id && matchedTitle?.view == view
  }
  /// The reservation's own latch: real input in the target during an act refuses it.
  private let latch = Latch()
  private weak var activity: ActivityTap?
  private var listener: UUID?
  private let projector = LiveProjector()
  private var table = ViewTable<AXUIElement>()
  private var target: WindowTarget?
  private var signedEditor: NSRunningApplication?
  private let streams = LiveCaptureSlot()
  private var capture: LiveCapture? { streams.current }
  private var captureStarted = false
  var captureContinuity: UInt64? { captureStarted ? capture?.continuity : nil }
  var captureFrame: LiveCapture.ReadStamp? { captureStarted ? capture?.currentStamp : nil }
  /// Called on the capture queue for each material repaint, already bound to the session's notice. It carries the
  /// capture's generation as well as its revision: a new capture starts counting again from one (review of 805f34df).
  private var onFrame: (@Sendable (UInt64, UInt64) -> Void)?
  private var timing = LiveObservationTiming()
  private var words = LiveWordsSeen<LiveCapture.ReadStamp>()
  func observationTiming(for view: UInt64) -> [String: Any]? { timing.fields(for: view) }
  private var lastImageSkip: (view: UInt64, reason: LiveProjector.ImageSkipReason)?
  func imageSkipReason(for view: UInt64) -> String? {
    lastImageSkip?.view == view ? lastImageSkip?.reason.rawValue : nil
  }
  private var appName = ""
  private var observedWindowFrame = CGRect.zero
  private var lastTitle = ""
  private var lastElementCount = -1
  /// Set by `revalidate`, used by `deliver` for the same ref in the same view.
  private var resolved: (view: UInt64, ref: String, point: CGPoint, entry: LiveEntry<AXUIElement>?)?
  /// What the last `deliver` left for a Return right after it. One use: every `deliver` takes it, so only the act
  /// right after the edit can be its Return (`pressKeyIn`, or a plain Return).
  private var lastEdit: PriorEdit<AXUIElement>?
  /// What held keyboard focus in the target app when `view` was observed. A standalone Return goes only while that
  /// same element still holds it (primitive review of c83f2a78: focus moved to another field after the look and the
  /// Return followed it).
  /// `state` is how it read then (role, label, value, enabled, selection), kept in the helper: keys that name no field
  /// go only while it still reads the same (primitive review of 0a262acf).
  private var observedFocus: (view: UInt64, element: AXUIElement?, state: FocusState?)?
  private typealias EditScene = LiveEditScene<AXUIElement>
  private var nativeEdit: (view: UInt64, scene: EditScene, kind: String, exempt: [CGRect])?
  private var documentMenu: (view: UInt64, menu: LiveDocumentMenu, refreshed: Bool)?
  private struct NamedWindow {
    let view: UInt64
    let proof: LiveDocumentWindow.Proof
    let ready, refreshed: Bool
  }
  private var namedWindow: NamedWindow?
  private var nativeTab: TabView?
  private var nativeAddress: LiveBlankTab?
  private var stagedAddress: LiveBlankTab?
  private var nativeItem: ItemView?
  private typealias Player = LivePlayer<AXUIElement>
  private typealias PlayerView = (view: UInt64, scene: Player, start: Double, exempt: [CGRect], pause: Bool, exposed: Bool)
  private var nativePlayer: PlayerView?
  var playerNeedsReveal: Bool {
    guard let p = nativePlayer else { return false }
    return !p.pause && !p.exposed && p.scene.needsReveal
  }
  /// The screenshot the model was shown for `view`, kept so a click on one of its pixels can be re-checked against
  /// the screen. Only set when the image was actually published; cleared by the next observe and `releaseTarget`.
  private var frozen: (view: UInt64, sample: FrozenSample)?
  private let dials = DialSlot()
  private var searchBinding: LiveSearchBinding?
  private var searchSource: SearchSource?
  private var nativeSearch: SearchView?
  private var nativeResult: ResultView?
  private var submittedResults: SubmittedResults?
  private var nativeQuery: QueryView?
  /// UCU's switch for Electron apps and Chromium browsers (Deck, Slack, VS Code, Brave...): their page
  /// is invisible to accessibility until it is on. Shared with UCU so the two never fight over an app.
  private let pages: DriverPageAccess?

  /// Wired by `Server` to the session's `driver/frame` notice, so the backend needs no session handle.
  func onFrameChange(_ handler: @escaping @Sendable (UInt64, UInt64) -> Void) { onFrame = handler }

  init(activity: ActivityTap?, electron: ElectronAccess? = nil) {
    self.activity = activity
    self.pages = electron.map { DriverPageAccess($0) }
    if Self.readsText { LiveTextRecognizer.warmUp() }
  }

  /// Words read off the frame become items (docs/apexdriver/visible-text-targets.md).
  static let readsText = true

  /// An AX-only refresh before a click must be able to reach every control the initial look could list.
  static func observationOptions(detail: String) -> (image: Bool, budget: Double) {
    (detail == "ax+safe-image-v1", 3.0)
  }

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

  func desktop(image: Bool) -> [String: Any] {
    let desktop = LiveDesktop.list(boundPID: target?.app.processIdentifier, boundWindow: target?.windowID)
    var out = LiveDesktop.json(desktop)
    out["image"] = NSNull()
    // Only the listed windows are ever drawn, and a minimized one has nothing to draw.
    if image, let display = desktop.display,
      let jpeg = LiveDesktopPicture.jpeg(display: display, windows: desktop.windows.filter { !$0.minimized }.map(\.window)) {
      out["image"] = ["format": "jpeg", "base64": jpeg.base64EncodedString()]
    }
    return out
  }

  var boundIsFront: Bool {
    guard let t = target, !t.app.isTerminated else { return false }
    return NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier && hasKeyboard(t)
  }

  /// The bound window's first web area (breadth-first, so the page before any frame inside it): its address's
  /// host and the browser's own "finished loading" flag. Bounded like `ElectronAccess.webAreaPresent`.
  func page() throws -> LivePage {
    guard let t = target, !t.app.isTerminated, windowNumber(t.window) == t.windowID else { throw Refusal("target_gone") }
    return pageInfo(t).0
  }

  private func pageInfo(_ t: WindowTarget, strictSurface: Bool = false) -> (LivePage,LiveWebView.Document?) {
    return ax.withDeadline(0.5) {
      var url: URL?, loaded: Bool?
      let result = LivePageTracker.document(t.window, isWebArea: { node in
        guard let role = string(node,kAXRoleAttribute) else { return nil }
        if strictSurface {
          guard pid(node) == t.app.processIdentifier,
            !["AXSheet","AXDrawer","AXDialog","AXPopover","AXMenu"].contains(role),
            role != "AXWindow" || same(node,t.window) else { return nil }
        }
        return role == "AXWebArea"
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
      let page = LivePage(host:url?.host,loaded:loaded,revision:result.unique ? pageTracker.revision(url) : nil)
      guard loaded == true, let area = result.first, let frame = rect(area), frame.intersects(t.frame),
        let identity = LiveWebProof.Page(url,revision:page.revision) else { return (page,nil) }
      return (page,LiveWebView.Document(area:area,page:identity,bounds:frame.intersection(t.frame)))
    }
  }

  private func observeWeb(_ t: WindowTarget, view: UInt64, read: LiveProjector.Read) -> LiveWebView? {
    guard (searchBinding != nil || read.nodes.contains { $0.role == "AXLink" || ActionCheck.textRoles.contains($0.role) }),
      ax.browser(t.app), let document = pageInfo(t).1 else { return nil }
    return ax.withDeadline(0.35) {
      LiveWebView(view:view,document:document,nodes:read.nodes,responder:self.focusedElement(t))
    }
  }

  private func webSample(_ t: WindowTarget, proof: LiveWebProof) -> LiveWebProof.Sample? {
    guard let doc = pageInfo(t,strictSurface:true).1, doc.page.host == proof.origin.host,
      doc.page.revision > proof.origin.revision, let frame = rect(t.window), frame == t.frame,
      attr(t.window,kAXModalAttribute) as? Bool == false, belongs(doc.area,to:t.window),
      let stamp = captureFrame else { return nil }
    // A loaded address match needs no new pixels or page contents. Reading
    // thousands of unrelated descendants twice can exhaust the deadline.
    // Full window and native document identity must match on both samples.
    if let exact = proof.sample(doc,window:t.windowID,stamp:stamp,heading:nil,query:nil),
      exact.outcome == .address {
      guard let fresh = pageInfo(t,strictSurface:true).1, doc.matches(fresh),
        stamp.sameStream(as:captureFrame) else { return nil }
      return exact
    }
    let read = projector.read(window:t.window,windowID:t.windowID,frame:frame,checkImage:true,requireWebArea:true)
    guard read.imageSafe, read.ax.frame == frame else { return nil }
    let heading = proof.title.flatMap { LiveWebView.visibleHeading($0,in:doc,window:t.window,nodes:read.nodes) }
    let query = proof.query == nil ? nil : LiveWebView.visibleQuery(in:doc,nodes:read.nodes)
    guard let fresh = pageInfo(t,strictSurface:true).1, doc.matches(fresh),
      stamp.sameStream(as:captureFrame) else { return nil }
    return proof.sample(doc,window:t.windowID,stamp:stamp,heading:heading,query:query)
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
    searchSource = nil
    nativeSearch = nil
    nativeResult = nil
    nativeQuery = nil
    submittedResults = nil
    namedWindow = nil
    nativeEdit = nil
    nativeTab = nil
    nativeAddress = nil
    stagedAddress = nil
    nativeItem = nil
    documentMenu = nil
    nativePlayer = nil
    pageTracker.reset()
    webView = nil
    matchedTitle = nil
    searchBinding = nil
    streams.retire(); captureStarted = false
    if let listener { activity?.remove(listener); self.listener = nil }
    latch.stop()
    signedEditor = nil
    target = nil; resolved = nil; frozen = nil; observedFocus = nil; lastElementCount = -1
    lastEdit = nil
    table = ViewTable<AXUIElement>()
  }

  func bindTarget(hint: LiveTargetHint?) throws -> LiveTargetInfo {
    try bindTarget(hint:hint,previous:nil)
  }

  /// Typed corrections do not always have an invocation hint. They can
  /// renew the exact bound foreground window, never choose a replacement.
  func preserveTarget() throws -> LiveTargetInfo {
    guard let previous = target else { throw Refusal("target_unavailable") }
    return try bindTarget(hint:nil,previous:previous)
  }

  private func bindTarget(hint: LiveTargetHint?, previous: WindowTarget?) throws -> LiveTargetInfo {
    releaseTarget()
    guard ax.trusted() else { throw Refusal("target_unavailable") }
    let ownPID = ProcessInfo.processInfo.processIdentifier
    let bundleOf: (Int32) -> String? = { NSRunningApplication(processIdentifier: $0)?.bundleIdentifier }
    let rows = Self.windowRows()
    let chosen: LiveTargetChoice.Row?
    // One second for all the window probes of this bind, however many windows the app has.
    let usable = LiveTargetChoice.budgeted(1) { [unowned self] row, left in self.usableWindow(row, within: left) }
    if let previous {
      guard !previous.app.isTerminated, previous.app.isActive, previous.app.launchDate == previous.launch,
        let selected = LiveTargetChoice.preserved(rows: rows, ownPID: ownPID,
          pid: previous.app.processIdentifier, windowID: previous.windowID, bundle: bundleOf, usable: usable)
      else { throw Refusal("target_gone") }
      chosen = selected
    } else if let hint, hint.exact || !LiveTargetChoice.isOwnSurface(hint.bundle, pid: hint.pid, ownPID: ownPID) {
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
    let root = AXUIElementCreateApplication(row.pid)
    let window = ax.withDeadline(1) { BackgroundSupport.allWindows(root: root).first { windowNumber($0) == CGWindowID(row.windowID) } }
    guard let window, let frame = rect(window) else { throw Refusal("target_unavailable") }
    func current() -> Bool {
      guard let previous else { return true }
      return previous.app.processIdentifier == app.processIdentifier && !previous.app.isTerminated
        && !app.isTerminated && app.isActive && app.launchDate == previous.launch
        && previous.windowID == row.windowID && CFEqual(previous.window,window)
        && same(element(root,kAXFocusedWindowAttribute),window)
        && NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier
    }
    guard current() else { throw Refusal("target_gone") }
    let title = string(window, kAXTitleAttribute) ?? ""
    target = WindowTarget(app: app, launch: app.launchDate, window: window, windowID: CGWindowID(row.windowID), frame: frame, title: title)
    observedWindowFrame = frame; lastTitle = title
    appName = LiveText.clean(app.localizedName ?? app.bundleIdentifier ?? "")
    latch.setTarget(row.pid); latch.start()
    listener = activity?.add(latch)
    // Capture is optional: without Screen Recording the AX-only projection still works.
    guard let frameGeneration = streams.reserveGeneration() else { releaseTarget(); throw Refusal("target_gone") }
    let capture = LiveCapture(windowID: CGWindowID(row.windowID), generation: frameGeneration, expectedOwner:row.pid)
    guard streams.install(capture,onFrame:onFrame) else { releaseTarget(); throw Refusal("target_gone") }
    let started = DispatchSemaphore(value: 0)
    var ok = false
    capture.start { result in if case .success = result { ok = true }; started.signal() }
    _ = started.wait(timeout: .now() + 3)
    captureStarted = ok
    guard current() else { releaseTarget(); throw Refusal("target_gone") }
    return LiveTargetInfo(app: appName, windowTitle: LiveText.clean(title), bundleID: app.bundleIdentifier, pid: row.pid,
      windowID: row.windowID)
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

  static func writableWithoutEnabled(_ field: AXUIElement) -> Bool {
    var value: CFTypeRef?
    let status = AXUIElementCopyAttributeValue(field, kAXEnabledAttribute as CFString, &value)
    let attributes = [kAXValueAttribute, kAXSelectedTextAttribute, kAXSelectedTextRangeAttribute]
    return EditScene.writableWithoutEnabled(status:status) { index in
      var writable: DarwinBoolean = false
      return AXUIElementIsAttributeSettable(field, attributes[index] as CFString, &writable) == .success
        && writable.boolValue
    }
  }

  private func searchInventoryHolds(_ scene: EditScene, window t: WindowTarget) -> Bool {
    guard scene.searchPeer != nil else { return scene.binding?.state != .searchVisible }
    let next = projector.read(window:t.window,windowID:t.windowID,frame:t.frame,checkImage:true,
      requireWebArea:true,forEdit:true,identify:true)
    return next.ax.frame == scene.frame && scene.holdsSearchInventory(next.editTree,complete:next.imageSafe,same:Self.identical)
  }

  private func searchPeerHolds(_ scene: EditScene, window t: WindowTarget, exempt: [CGRect]) -> Bool {
    guard let peer = scene.searchPeer else { return scene.binding?.state != .searchVisible }
    let owner = t.app.processIdentifier
    guard scene.binding?.state == .searchVisible, let box = peer.node.frame,
      let page = scene.tree.first(where:{ $0.role == "AXWebArea" })?.handle,
      belongs(peer.node.handle,to:t.window) else { return false }
    let point = CGPoint(x:box.midX,y:box.midY)
    guard !exempt.contains(where:{ $0.intersects(box) }),
      let top = LiveForeground.owner(at:point), top.pid == owner, top.number == Int(scene.id),
      hit(point,is:peer.node.handle,pid:owner) else { return false }
    return peer.holds(page:page,owner:owner)
  }

  /// One edit destination and a pinned responder. Only a named replacement
  /// can start on a button, and it must prove the focus transfer separately.
  private func ownsEditor(_ scene: EditScene, window t: WindowTarget, exempt: [CGRect]) -> Bool {
    let field = scene.field.handle
    let owner = t.app.processIdentifier
    guard !t.app.isTerminated, t.app.isActive, t.app.launchDate == t.launch,
      let box = scene.field.frame, rect(field) == box, rect(t.window) == scene.frame,
      windowNumber(t.window) == scene.id, pid(field) == owner,
      let title = string(t.window,kAXTitleAttribute), title.utf16.elementsEqual(scene.title),
      belongs(field, to:t.window) else { return false }
    let point = CGPoint(x:box.midX, y:box.midY)
    if let document = scene.document {
      guard LiveEditDocument.read(field,window:t.window,operation:"insert") == document else { return false }
    }
    let root = AXUIElementCreateApplication(owner)
    guard !exempt.contains(where:{ $0.contains(point) }),
      let top = LiveForeground.owner(at:point),
      top.pid == owner, top.number == Int(scene.id), hit(point, is:field, pid:owner),
      same(element(root,kAXFocusedWindowAttribute), t.window),
      let responder = scene.nodes.first(where: { $0.focused })?.handle,
      same(element(root,kAXFocusedUIElementAttribute), responder),
      pid(responder) == owner, belongs(responder,to:t.window) else { return false }
    if !scene.field.focused {
      guard !CFEqual(responder,field), string(responder,kAXRoleAttribute) == "AXButton",
        !protectedElement(responder), !editable(responder), attr(field,kAXFocusedAttribute) as? Bool == false
      else { return false }
    }
    if let binding = scene.binding {
      guard t.app === signedEditor, searchPeerHolds(scene,window:t,exempt:exempt) else { return false }
      if scene.awaitsDraftFocus {
        guard binding.beforeFocus(field:field,tree:scene.tree),
          let prior = scene.field.value, let read = LiveFocusedEdit.transfer(field,binding:binding),
          !read.focused, read.state.matches(prior,scene.selection) else { return false }
      } else if !binding.holds(field:field,tree:scene.tree) { return false }
    }
    let live = Self.liveRead(field), state = latch.state()
    return live.readable && !live.secure && live.rawRole == scene.field.role
      && live.subrole == scene.field.subrole && live.exact.enabled == scene.field.enabledRead
      && (live.exact.enabled == true || (live.exact.enabled == nil && Self.writableWithoutEnabled(field)))
      && editable(field)
      && state.0 == scene.epoch && !state.1 && state.2
  }

  private func readEditor(_ t: WindowTarget, kind: String, exempt: [CGRect]) -> (EditScene, LiveProjector.Read, FocusState)? {
    let state = latch.state()
    let condition: LiveFieldState? = kind == "draft_cursor" ? .draft : LiveFieldState(rawValue:kind)
    let namedHandoff = condition?.canFocus(from:kind) == true
    guard !state.1, state.2, t.app.isActive, !t.app.isTerminated,
      windowNumber(t.window) == t.windowID, let frame = rect(t.window), frame == t.frame,
      let title = string(t.window,kAXTitleAttribute), t.title.utf16.elementsEqual(title.utf16),
      let responder = focusedElement(t), let initial = focusState(responder),
      initial.editable || ((kind == "replace" || namedHandoff) && initial.exact.role == "AXButton") else { return nil }
    if condition != nil, signedEditor !== t.app {
      guard LiveFieldBinding.signedOwner(t.app) else { return nil }
      signedEditor = t.app
    }
    // checkImage here requests the full protected-role and child traversal.
    // Neither a capture nor OCR contributes to this projection.
    let read = projector.read(window:t.window, windowID:t.windowID, frame:frame, checkImage:true,
      requireWebArea:ElectronAccess.bundled(t.app), forEdit:true, identify:condition != nil)
    guard let tree = read.editTree, read.ax.frame == frame,
      let focus = read.nodes.first(where: {
        ActionCheck.textRoles.contains($0.role) && (condition == nil || $0.focused || (namedHandoff && !initial.editable))
      })?.handle else { return nil }
    let binding = condition.flatMap {
      LiveFieldBinding.read($0,window:t,field:focus,tree:tree,trusted:signedEditor === t.app)
    }
    guard condition == binding?.state, same(focusedElement(t),responder), focusUnchanged(responder,initial),
      let before = focusState(focus), before.editable,
      CFEqual(responder,focus) ? before == initial : !initial.editable,
      let range = before.selection, range.count == 2,
      let scene = EditScene(window:t.window, id:t.windowID, frame:frame, title:title, epoch:state.0,
        tree:tree, nodes:read.nodes, selection:NSRange(location:range[0],length:range[1]), complete:read.imageSafe,
        writableWithoutEnabled:condition == nil && kind != "replace" && before.exact.enabled == nil && Self.writableWithoutEnabled(focus),
        document:LiveEditDocument.read(focus,window:t.window,operation:kind), namedReplacement:kind == "replace",
        binding:binding,focusFromButtonFor:namedHandoff ? kind : nil,same:Self.identical),
      same(scene.nodes.first(where: { $0.focused })?.handle,responder),
      CFEqual(scene.field.handle, focus), ownsEditor(scene,window:t,exempt:exempt),
      focusUnchanged(focus,before), focusUnchanged(responder,initial), same(focusedElement(t),responder),
      before.exact == LiveExact(role:scene.field.role, subrole:scene.field.subrole, label:scene.field.label,
        value:scene.field.value, enabled:scene.field.enabledRead, title:scene.field.titleRead,
        description:scene.field.descriptionRead, subroleReadable:scene.field.subroleReadable) else { return nil }
    if kind == "newline" && !canReturn(scene,in:t) { return nil }
    if kind == "selection" {
      guard scene.document != nil, let value = scene.field.value,
        LiveEditDocument.selected(value,range:scene.selection,read:string(focus,kAXSelectedTextAttribute))
      else { return nil }
    }
    return (scene,read,before)
  }

  private func canReturn(_ scene: EditScene, in t: WindowTarget) -> Bool {
    canEditDocument(scene,in:t,operation:nil)
  }

  private func canEditDocument(_ scene: EditScene, in t: WindowTarget, operation: LiveDocumentOperation?) -> Bool {
    let replacingSelection = operation?.kind == .replaceSelection
    guard scene.document != nil, (scene.selection.length > 0) == replacingSelection,
      scene.field.role == "AXTextArea", scene.field.focused,
      !scene.tree.contains(where:{ ["AXSheet","AXPopover","AXMenu","AXWebArea","AXList","AXTable","AXOutline"].contains($0.role) }),
      !ax.browser(t.app), !ElectronAccess.bundled(t.app),
      let approved = scene.field.value else { return false }
    let field = scene.field.handle
    if replacingSelection {
      guard selectedTextSettable(field), LiveEditDocument.quiet(window:t.window,field:field) else { return false }
    } else if !LiveEditDocument.acceptsReturn(window:t.window,field:field) { return false }
    guard let state = LiveFocusedEdit.read(field,proveSelection:operation?.requiresSingleRange == true) else { return false }
    return state.matches(approved,scene.selection)
  }

  private func ownsPlayer(_ scene: Player, window t: WindowTarget, exempt: [CGRect], pause: Bool) -> Bool {
    let point = CGPoint(x:scene.buttonFrame.midX,y:scene.buttonFrame.midY)
    let owner = t.app.processIdentifier
    guard !t.app.isTerminated, t.app.isActive, t.app.launchDate == t.launch,
      windowNumber(t.window) == t.windowID, rect(t.window) == scene.frame,
      scene.window == t.window, pid(scene.button) == owner, pid(scene.slider) == owner,
      belongs(scene.button,to:t.window), belongs(scene.slider,to:t.window),
      !exempt.contains(where:{ $0.intersects(scene.buttonFrame) }),
      LiveNativePointer.owns(point,in:t),
      same(element(AXUIElementCreateApplication(owner),kAXFocusedWindowAttribute),t.window),
      same(focusedElement(t),scene.focus), rect(scene.button) == scene.buttonFrame,
      rect(scene.slider) == scene.sliderFrame,
      attr(t.window,kAXModalAttribute) as? Bool == false,
      attr(scene.document,"AXLoaded") as? Bool == true,
      let address = attr(scene.document,kAXURLAttribute) as? URL,
      address.absoluteString.utf8.elementsEqual(scene.page.address.utf8),
      same(hitElement(point,pid:owner),scene.button) else { return false }
    let control = Self.liveRead(scene.button)
    guard scene.control.actions == actions(scene.button), scene.control.actions.contains("AXPress"),
      Self.exactHolds(scene.control.exact,control.exact),
      let value = attr(scene.slider,kAXValueAttribute), CFGetTypeID(value) == CFNumberGetTypeID(),
      let position = (value as? NSNumber)?.doubleValue, position.isFinite, position < scene.duration,
      pause ? position >= scene.position : position == scene.position else { return false }
    let state = latch.state()
    return control.readable && !control.secure && control.role == "AXButton" && control.exact.enabled == true
      && Player.pauseLabel(String(decoding:control.exact.label,as:UTF16.self)) == pause
      && state.0 == scene.epoch && !state.1 && state.2
  }

  private func readPlayer(_ t: WindowTarget, exempt: [CGRect], pause: Bool = true) -> (Player,LiveProjector.Read)? {
    let state = latch.state()
    guard !state.1, state.2, t.app.isActive, !t.app.isTerminated, let launch = t.launch,
      t.app.launchDate == launch, ax.browser(t.app), rect(t.window) == t.frame,
      string(t.window,kAXSubroleAttribute) == "AXStandardWindow",
      let title = string(t.window,kAXTitleAttribute), title.utf16.elementsEqual(t.title.utf16),
      let focus = focusedElement(t), let document = pageInfo(t).1 else { return nil }
    let read = projector.read(window:t.window,windowID:t.windowID,frame:t.frame,checkImage:true,requireWebArea:true)
    guard read.ax.frame == t.frame, let (player,button) = Player.read(read,document:document,window:t.window,
      focus:focus,epoch:state.0,pause:pause), ownsPlayer(player,window:t,exempt:exempt,pause:pause) else { return nil }
    return (player,LiveProjector.Read(nodes:[button],ax:read.ax,imageSafe:true))
  }

  private func observePlayer(_ t: WindowTarget, view: UInt64, from: UInt64?, exempt: [CGRect],
    previous: PlayerView?, pause: Bool, exposed: Bool) throws -> (String,[String:Any])? {
    guard let capture, let (player,read) = readPlayer(t,exempt:exempt,pause:pause) else { return nil }
    if exposed {
      guard !pause, let previous, previous.exposed, !previous.pause, previous.view < view,
        previous.scene.stationary(player), previous.start == player.position,
        Input.idlePointer(player.buttonPoint) else { throw Refusal("stale") }
    }
    if let from {
      guard let previous, previous.view == from, previous.exposed == exposed, previous.pause == pause, previous.scene.matches(player,advance:false),
        previous.scene.control == player.control, pause || player.position == previous.start
        else { throw Refusal("stale") }
    }
    var fresh = ViewTable<AXUIElement>()
    let observation = try projector.project(view:view,scene:capture.revisions.scene,app:appName,title:t.title,
      read:read,frozen:nil,wantImage:false,withheld:nil,table:&fresh)
    guard observation.elements.count == 1, let button = observation.elements.first, button.role == "AXButton",
      button.enabled, try fresh.resolve(ref:button.ref,view:view).handle == player.button,
      let projection = try JSONSerialization.jsonObject(with:JSONEncoder().encode(observation)) as? [String:Any]
      else { return nil }
    table = fresh
    frozen = nil
    resolved = nil
    observedWindowFrame = t.frame
    observedFocus = nil
    searchBinding = nil
    nativePlayer = (view,player,from == nil ? player.position : previous?.start ?? player.position,exempt,pause,exposed)
    return (button.ref,projection)
  }

  /// Some players stop updating the accessible position while their controls
  /// are hidden. Hover is part of the already approved click. Never send a
  /// down event unless that exact player has advanced (Pause) or held the
  /// verified stationary position with a pinned Play control (Resume).
  private func checkPlayer(_ t: WindowTarget, view: UInt64, exempt: [CGRect], afterHover: Bool,
    open: () -> Bool = { true }) throws {
    guard let approved = nativePlayer else { return }
    guard approved.view == view else { throw Refusal("stale") }
    func read() -> Player? {
      guard let fresh = readPlayer(t,exempt:exempt,pause:approved.pause)?.0,
        !approved.exposed || (Input.idlePointer(fresh.buttonPoint) && approved.scene.stationary(fresh))
      else { return nil }
      return fresh
    }
    let next: Player?
    if !afterHover { next = read() }
    else if approved.pause { next = approved.scene.waitForMotion(since:approved.start,open:open,read:read) }
    else { next = approved.scene.paused(since:approved.start,open:open,read:read) }
    guard let now = next, approved.scene.matches(now,advance:false),
      approved.scene.control.holds(now.control,pause:approved.pause,afterHover:afterHover),
      approved.pause || afterHover || now.position == approved.start
    else { throw Refusal("target_changed") }
    nativePlayer = (view,now,approved.pause ? approved.start : now.position,exempt,approved.pause,approved.exposed)
  }

  /// A pointer move is its own effect. Once attempted, failure is
  /// uncertain. The only resulting state eligible for another observation
  /// is the same exposed player, with an unchanged clock under the pointer.
  private func revealPlayer(_ ref: String, view: UInt64, id: String,
    checkDelivery: (Bool) throws -> Void) throws -> Bool? {
    guard let t = target, let approved = nativePlayer, approved.view == view, playerNeedsReveal,
      let resolved, resolved.ref == ref, resolved.view == view,
      let entry = try? table.resolve(ref:ref,view:view), entry.handle == approved.scene.button,
      entry.recognized == nil, resolved.point == approved.scene.buttonPoint
    else { throw LiveNotDelivered(code:"target_changed") }
    let point = resolved.point
    self.resolved = nil
    nativePlayer = nil
    let input = Input(ax:ax,latch:latch,fullAccess:false)
    var sent = false
    latch.beginAction(id)
    defer { latch.endAction(id) }
    func gate(posting: Bool = false) throws {
      try Input.commitPointer(idle:{ Input.idlePointer(sent ? point : nil) },finalCheck:{
        try Self.lastCheck(.foreground,stillOpen:{
          try checkDelivery(sent)
          try self.latch.check(id,epoch:approved.scene.epoch)
        },targetInFront:{ NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier })
      },willSend:{ if posting { sent = true } })
    }
    func read() -> Player? {
      guard (try? gate()) != nil else { return nil }
      return readPlayer(t,exempt:approved.exempt,pause:false)?.0
    }
    do {
      try gate()
      guard let before = read(), approved.scene.stationary(before) else { throw Refusal("target_changed") }
      try input.revealPlayer(at:point,target:t,id:id) {
        try gate()
        guard self.ownsPlayer(before,window:t,exempt:approved.exempt,pause:false),
          LiveNativePointer.owns(point,in:t), same(self.hitElement(point,pid:t.app.processIdentifier),before.button)
        else { throw Refusal("target_changed") }
        try gate(posting:true)
      }
      guard let pin = before.revealed(open:{ (try? gate()) != nil },read:read),
        ownsPlayer(pin,window:t,exempt:approved.exempt,pause:false) else { throw Refusal("target_changed") }
      try gate()
      nativePlayer = (view,pin,pin.position,approved.exempt,false,true)
      return true
    } catch { throw Self.settled(error,sent:sent,acting:false) }
  }

  func observeNative(view: UInt64, kind requested: String, from: UInt64?, exempt: [CGRect]) throws -> (String, [String:Any])? {
    // Never retry a failed local document read as typing. The target
    // selects one route before the first AX read, bound on refresh.
    let kind = requested == "focused_cursor"
      ? (target.map { ElectronAccess.bundled($0.app) } == true ? "draft_cursor" : "document") : requested
    let source = searchSource
    let priorSearch = nativeSearch
    let priorQuery = nativeQuery
    searchSource = nil
    nativeSearch = nil
    nativeResult = nil
    nativeQuery = nil
    submittedResults = nil
    nativeTab = nil
    nativeAddress = nil
    stagedAddress = nil
    nativeItem = nil
    webView = nil
    matchedTitle = nil
    let previous = nativeEdit
    let priorPlayer = nativePlayer
    if kind != "document" || from == nil || documentMenu?.view != from { documentMenu = nil }
    nativePlayer = nil
    nativeEdit = nil
    if kind == "result_query" || kind == "home_query" {
      return try observeQuery(view:view,home:kind == "home_query",from:from,previous:priorQuery,exempt:exempt)
    }
    if kind == "search_submit" {
      return try observeSearch(view:view,from:from,source:source,previous:priorSearch,exempt:exempt)
    }
    if kind == "pause" || kind == "resume" || kind == "resume_revealed" {
      guard let t = target, captureStarted else { return nil }
      return try observePlayer(t,view:view,from:from,exempt:exempt,previous:priorPlayer,pause:kind == "pause",
        exposed:kind == "resume_revealed")
    }
    guard let t = target, let capture, captureStarted,
      let first = readEditor(t,kind:kind,exempt:exempt) else { return nil }
    var (scene,read,focus) = first
    if let from {
      guard let previous, previous.view == from, previous.kind == kind, previous.scene.matches(scene,same:Self.identical)
        else { throw Refusal("stale") }
    } else {
      guard let initial = EditScene.initial(first,scene: { $0.0 }, read: {
        self.readEditor(t,kind:kind,exempt:exempt)
      }, same:Self.identical) else { throw Refusal("stale") }
      (scene,read,focus) = initial
    }
    var fresh = ViewTable<AXUIElement>()
    let projectionRead = LiveProjector.Read(nodes:scene.exposedNodes,ax:read.ax,imageSafe:read.imageSafe)
    let observation = try projector.project(view:view, scene:capture.revisions.scene, app:appName,
      title:scene.binding == nil ? t.title : "", read:projectionRead, frozen:nil, wantImage:false, withheld:nil, table:&fresh)
    guard observation.elements.count == projectionRead.nodes.count,
      let field = observation.elements.first(where:{ ActionCheck.textRoles.contains($0.role) }),
      field.value != nil, field.enabled,
      CFEqual(try fresh.resolve(ref:field.ref,view:view).handle,scene.field.handle),
      let projection = try JSONSerialization.jsonObject(with:JSONEncoder().encode(observation)) as? [String:Any]
    else { return nil }
    table = fresh
    frozen = nil
    resolved = nil
    observedWindowFrame = scene.frame
    observedFocus = (view,scene.field.handle,focus)
    searchBinding = LiveSearchBinding(observation)
    nativeEdit = (view,scene,kind,exempt)
    return (field.ref,projection)
  }

  private func revalidateEditor(view: UInt64, window t: WindowTarget, exempt: [CGRect]) throws {
    guard let edit = nativeEdit else { return }
    guard edit.view == view, let (now,_,_) = readEditor(t,kind:edit.kind,exempt:exempt),
      edit.scene.matches(now,same:Self.identical) else { throw Refusal("content_changed") }
    nativeEdit = (view,now,edit.kind,exempt)
  }

  func observe(view: UInt64, detail: String, crop: [Int]?, exempt: [CGRect]) throws -> [String: Any] {
    searchSource = nil
    nativeSearch = nil
    nativeResult = nil
    nativeQuery = nil
    submittedResults = nil
    nativeTab = nil
    nativeAddress = nil
    stagedAddress = nil
    nativeItem = nil
    nativeEdit = nil
    documentMenu = nil
    nativePlayer = nil
    webView = nil
    matchedTitle = nil
    guard var t = target, let capture else { throw Refusal("target_unavailable") }
    self.frozen = nil
    lastImageSkip = nil
    let (wantImage, budget) = Self.observationOptions(detail: detail)
    let state = windowState(t.windowID)
    let live = !t.app.isTerminated && windowNumber(t.window) == t.windowID && rect(t.window) != nil
    var withheld: LiveWithheld?
    var read: LiveProjector.Read
    var frozen: FrozenSample?
    var visual: LiveObservationTiming.Input?
    var skipReason: LiveProjector.ImageSkipReason?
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
      // ElectronAccess may have found a page in a different window of this app.
      // A toolbar alone cannot rule out a password field on our page.
      let wantOCR = Self.readsText && captureStarted
      let checkPixels = wantImage || wantOCR
      let needsPage = ElectronAccess.bundled(t.app)
      read = projector.read(window: t.window, windowID: t.windowID, frame: frame,
        budget: budget, checkImage: checkPixels, requireWebArea: needsPage, scrollTarget: t)
      func checkSample(_ sampleFrame: CGRect, budget: Double) -> LiveProjector.PixelCheck {
        let after = projector.read(window: t.window, windowID: t.windowID, frame: frame,
          budget: budget, checkImage: true, requireWebArea: needsPage, includeMetadata: false)
        let current = windowState(t.windowID)
        guard windowNumber(t.window) == t.windowID, current.onScreen else { return .withheld(.targetGone) }
        guard !windowFullyCovered(t.windowID) else { return .withheld(.occluded) }
        if after.timedOut {
          // The expired walk couldn't read the window's final frame or child surfaces.
          if ax.withDeadline(0.1, { LiveProjector.childSurfaces(t.window) }) > read.ax.childSurfaces {
            return .withheld(.modalInserted)
          }
          guard let bounds = current.bounds, Self.near(bounds, frame) else { return .withheld(.incoherent) }
        }
        return read.pixelCheck(sampleWindowFrame: sampleFrame, after: after)
      }
      if read.ax.elements.count != lastElementCount, lastElementCount >= 0 { capture.noteScene(.axStructure) }
      lastElementCount = read.ax.elements.count
      if windowFullyCovered(t.windowID) {
        withheld = .occluded
      } else if wantImage {
        // Never publish the cached stream buffer. It may predate the first AX
        // check or contain child windows. Capture only the bound window now.
        @available(macOS 14.0, *)
        func freshWindow() -> CGImage? {
          let requested = ProcessInfo.processInfo.systemUptime
          guard let image = capture.captureRegion(CGRect(origin: .zero, size: frame.size),
            windowSize: frame.size, timeout: 1, maxEdge: LiveProjector.longEdge) else { return nil }
          visual = .window(request: requested, completion: ProcessInfo.processInfo.systemUptime)
          return image
        }
        let stamp = capture.currentStamp
        if !read.imageSafe {
          skipReason = read.imageSkipReason ?? .incompleteAX
        } else if !captureStarted {
          skipReason = CGPreflightScreenCaptureAccess() ? .captureNotStarted : .screenRecordingOff
        } else if BackgroundSupport.isMinimized(t.window) {
          skipReason = .minimized
        } else if #available(macOS 14.0, *) {
          if let image = freshWindow() {
            switch checkSample(state.bounds ?? frame, budget: 2.0) {
            case .withheld(let why): withheld = why
            case .textOnly(let reason): skipReason = reason
            case .safe:
              let revisions = capture.revisions
              frozen = FrozenSample(image: image, windowFrame: frame, scale: CGFloat(image.width) / frame.width,
                sample: revisions.sample, scene: revisions.scene)
              if wantOCR && read.nodes.count < LiveObservationBuilder.maxElements {
                let found = LiveTextRecognizer.start(image, budget: 0.7)
                read = withText(read, width: image.width, height: image.height, windowFrame: frame, window: t, exempt: exempt) {
                  let result = found()
                  if case .success(let lines) = result {
                    words.keep(lines, stamp: stamp, frame: frame, at: ProcessInfo.processInfo.systemUptime)
                  }
                  return result
                }
              }
            }
          } else {
            skipReason = .captureFailed
          }
        } else {
          skipReason = .osUnsupported
        }
      }
      // An AX-only request or unavailable capture can still use stream OCR.
      // A rejected privacy check must never fall back to another source of pixels.
      if wantOCR, withheld == nil, read.canTryStreamOCR(wantImage: wantImage, skipped: skipReason),
        !BackgroundSupport.isMinimized(t.window) {
        capture.noteWindow(frame: state.bounds ?? frame, visible: state.onScreen)
        let stamp = capture.currentStamp
        if let shot = capture.freezeWithPixels() {
          if checkSample(shot.sample.windowFrame, budget: 1.5) == .safe {
            read = withText(read, width: CVPixelBufferGetWidth(shot.pixels), height: CVPixelBufferGetHeight(shot.pixels),
              windowFrame: shot.sample.windowFrame, window: t, exempt: exempt) {
                let now = ProcessInfo.processInfo.systemUptime, place = shot.sample.windowFrame
                let known = words.lines(stamp: stamp, frame: place, at: now)
                let result = known.map { .success($0) } ?? LiveTextRecognizer.recognize(shot.pixels, budget: 0.7)
                if case .success(let lines) = result {
                  visual = shot.timing.map(LiveObservationTiming.Input.ocr)
                  if known == nil { words.keep(lines, stamp: stamp, frame: place, at: now) }
                }
                return result
              }
          }
        }
      }
    }
    let scene = capture.revisions.scene
    // Read once, so what the look says about the keyboard is exactly what a key sent on it is held to.
    let focus = focusedElement(t), held = focus.flatMap { focusState($0, in: t) }, cursor = caret(focus, held)
    read.nodes = LiveObservationBuilder.placed(read.nodes, focus: focus, caret: cursor?.at,
      lines: cursor?.lines == true, same: Self.identical)
    let observation = try projector.project(view: view, scene: scene, app: appName, title: LiveText.clean(t.title), read: read,
      frozen: frozen, wantImage: wantImage, withheld: withheld, density: capture.density, table: &table)
    if wantImage, observation.withheld == nil, observation.image == nil {
      let resolvedReason = skipReason ?? (frozen != nil ? .jpegEncodeFailed : .incompleteAX)
      lastImageSkip = (view, resolvedReason)
    }
    searchBinding = LiveSearchBinding(observation)
    if observation.withheld == nil { webView = observeWeb(t,view:view,read:read) }
    resolved = nil
    observedFocus = (view, focus, held)
    if let frozen, observation.image != nil { self.frozen = (view, frozen) }
    guard let data = try? JSONEncoder().encode(observation),
      let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { throw Refusal("capture_unavailable") }
    // Recognition may succeed but contribute nothing after hit testing,
    // merging and element limits. Only count refs in the final projection.
    var projectedOCR = false
    if case .ocr = visual {
      projectedOCR = observation.elements.contains { element in
        (try? table.resolve(ref:element.ref, view:view))?.recognized != nil
      }
    }
    timing.record(visual, view:view, hasImage:observation.image != nil, withheld:observation.withheld != nil,
      projectedOCR:projectedOCR, now:ProcessInfo.processInfo.systemUptime)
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
  private func withText(_ read: LiveProjector.Read, width: Int, height: Int, windowFrame: CGRect, window t: WindowTarget,
    exempt: [CGRect], recognize: () -> Result<[RecognizedLine], RecognizeError>) -> LiveProjector.Read {
    let room = LiveObservationBuilder.maxElements - read.nodes.count
    guard room > 0, windowFrame.width >= 1, windowFrame.height >= 1, width >= 1, height >= 1 else { return read }
    let aspect = Double(windowFrame.width / windowFrame.height)
    guard abs(Double(width) / Double(height) - aspect) <= 0.02 * aspect,
      case .success(let found) = recognize() else { return read }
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
          text: LiveTextMerge.key(line.text), backingRole: backed.role, backingFrame: backed.frame, backingSignature: backed.signature,
          backingExact: backed.exact)
        nodes.append(node)
      }
    }
    var merged = read
    merged.nodes = nodes
    return merged
  }

  /// The element under the line's centre, when it belongs to the bound window, holds that point, and is
  /// neither protected nor secure.
  private func backing(_ line: LiveTextLine, root: AXUIElement, window: AXUIElement)
    -> (element: AXUIElement, role: String, frame: CGRect, signature: String, exact: LiveExact)? {
    try? elementUnder(CGPoint(x: line.box.midX, y: line.box.midY), root: root, window: window)
  }

  /// Pid-rooted hit test (the root is the app, so our own cursor overlay can never be what is found). The element
  /// must belong to `window`, hold the point, and be neither protected nor secure. Fails closed on an AX timeout.
  private func elementUnder(_ point: CGPoint, root: AXUIElement, window: AXUIElement) throws
    -> (element: AXUIElement, role: String, frame: CGRect, signature: String, exact: LiveExact) {
    var found: AXUIElement?
    AXUIElementSetMessagingTimeout(root, 0.1)
    guard AXUIElementCopyElementAtPosition(root, Float(point.x), Float(point.y), &found) == .success, let e = found,
      let frame = rect(e), frame.insetBy(dx: -1, dy: -1).contains(point) else { throw Refusal("hit_test_failed") }
    let live = Self.liveRead(e, in: target)
    try LiveClickAt.admit(LiveClickAt.Hit(inBoundWindow: belongs(e, to: window), role: live.rawRole, subrole: live.subrole,
      secure: live.secure))
    return (e, live.role, frame, live.signature, live.exact)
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

  /// Role, enabled state and signature of a live element, exactly as `revalidate` compares them. `readable` is false
  /// when its role or subrole can't be read: then nothing else read here is evidence (primitive review of 0a262acf: failed reads
  /// became empty values and an assumed "enabled", and that difference passed as a click's effect).
  /// `exact` is the whole read (`LiveExact`), the enabled state as read and never assumed (primitive review of the
  /// ab9f59fb candidate); `enabled` keeps the projection's display default.
  static func buildLiveRead(
    readRole: String?,
    subrole: String?,
    enabledRead: Bool?,
    readTitle: () -> String?,
    readDescription: () -> String?,
    readPlaceholder: () -> String?,
    readValue: () -> String?
  ) -> (role: String, rawRole: String, subrole: String, subroleReadable: Bool, enabled: Bool, secure: Bool,
    signature: String, readable: Bool, exact: LiveExact) {
    let rawRole = readRole ?? ""
    let subroleReadable = subrole != nil
    let subroleValue = subrole ?? ""
    let enabled = enabledRead ?? true
    let secure = !subroleReadable || Policy.protectedRole(rawRole, subroleValue)
    let title = readTitle(), description = readDescription()
    let label = LiveProjector.label(role: rawRole, subrole: subrole, title: title, description: description,
      placeholder: readPlaceholder)
    let value = LiveProjector.displayValue(role: rawRole, subrole: subrole, read: readValue)
    let signature = LiveEntry<AXUIElement>.signature(label: label, value: value, enabled: enabled, secure: secure)
    return (rawRole == "AXSecureTextField" ? "AXTextField" : rawRole, rawRole, subroleValue, subroleReadable,
      enabled, secure, signature, subroleReadable && !rawRole.isEmpty,
      LiveExact(role: rawRole, subrole: subroleValue, label: label, value: value, enabled: enabledRead,
        title: title, description: description, subroleReadable: subroleReadable))
  }

  /// Only a failed subrole on a known non-text control needs this extra check. Re-establish the
  /// native ancestry now, since the element may have moved under a web area since the observation.
  private static func controlSubrole(_ e: AXUIElement, role: String?, in target: WindowTarget?) -> String? {
    LiveProjector.readSubrole(e, role: role ?? "") {
      guard let target, pid(e) == target.app.processIdentifier, !ElectronAccess.bundled(target.app),
        nativeAncestors(e, window: target.window, role: { string($0, kAXRoleAttribute) },
          parent: { element($0, kAXParentAttribute) }, same: { CFEqual($0, $1) }) else { return false }
      var writable: DarwinBoolean = false
      let status = AXUIElementIsAttributeSettable(e, kAXSelectedTextAttribute as CFString, &writable)
      return selectedTextReadOnly(status, writable: writable.boolValue)
    }
  }

  static func selectedTextReadOnly(_ status: AXError, writable: Bool) -> Bool {
    status == .attributeUnsupported || (status == .success && !writable)
  }

  static func liveRead(_ e: AXUIElement, in target: WindowTarget? = nil) -> (role: String, rawRole: String, subrole: String, subroleReadable: Bool,
    enabled: Bool, secure: Bool, signature: String, readable: Bool, exact: LiveExact) {
    let readRole = string(e, kAXRoleAttribute)
    let subrole = controlSubrole(e, role: readRole, in: target)
    let enabledRead = attr(e, kAXEnabledAttribute) as? Bool
    return buildLiveRead(
      readRole: readRole,
      subrole: subrole,
      enabledRead: enabledRead,
      readTitle: { string(e, kAXTitleAttribute) },
      readDescription: { string(e, kAXDescriptionAttribute) },
      readPlaceholder: { string(e, kAXPlaceholderValueAttribute) },
      readValue: { LiveProjector.valueText(e) }
    )
  }

  /// The element reads now exactly as it was approved (`LiveExact`), its role readable and not disabled. Nothing
  /// approved, or nothing readable now, never holds.
  static func exactHolds(_ approved: LiveExact?, _ now: LiveExact?) -> Bool {
    guard let approved, let now, !now.role.isEmpty, approved.subroleReadable, now.subroleReadable else { return false }
    return now == approved && LiveExact.enabledHolds(approved.enabled, now.enabled)
  }

  static func buildLiveState(
    readRole: String?,
    subrole: String?,
    readTitle: () -> String?,
    readDescription: () -> String?,
    readValue: () -> String?,
    readEnabled: () -> Bool?
  ) -> [String?]? {
    guard let role = readRole, !role.isEmpty, let subrole else { return nil }
    let value = LiveProjector.displayValue(role: role, subrole: subrole, read: readValue)
    let enabled = readEnabled().map { $0 ? "1" : "0" }
    return [role, subrole.isEmpty ? nil : subrole, readTitle(), readDescription(), value, enabled]
  }

  /// The element's own attributes for a click's proof (`ActionCheck.targetChanged`), one reading each: role, subrole,
  /// title, description, value (whole, never cleaned or cut) and enabled. nil when its role or subrole can't be read.
  static func liveState(_ e: AXUIElement, in target: WindowTarget? = nil) -> [String?]? {
    let role = string(e, kAXRoleAttribute)
    return buildLiveState(
      readRole: role,
      subrole: controlSubrole(e, role: role, in: target),
      readTitle: { string(e, kAXTitleAttribute) },
      readDescription: { string(e, kAXDescriptionAttribute) },
      readValue: { LiveProjector.valueText(e) },
      readEnabled: { attr(e, kAXEnabledAttribute) as? Bool }
    )
  }

  /// The element's whole value, UTF-16 unit by unit (as `LiveEntry.value`), or nil if it can't be read.
  static func valueUnits(_ e: AXUIElement) -> [UInt16]? { LiveProjector.valueText(e).map { Array($0.utf16) } }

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

  // MARK: primitive proofs (primitive review of c83f2a78)

  /// A scroller a wheel event is consumed by. A list or table may sit inside a page without scrolling it, so routes
  /// that name no container bind to the nearest true scroll area.
  static let wheelOwnerRoles: Set<String> = ["AXScrollArea"]
  static let containerRoles: Set<String> = ["AXScrollArea", "AXList", "AXTable", "AXOutline"]

  /// The first element from `hit` upward whose role is one of `roles`, within 64 levels (web pages run deep).
  static func scrollOwner<E>(from hit: E?, roles: Set<String>, role: (E) -> String?, parent: (E) -> E?) -> E? {
    var current = hit
    for _ in 0..<64 {
      guard let node = current else { return nil }
      if let r = role(node), roles.contains(r) { return node }
      current = parent(node)
    }
    return nil
  }

  /// Before every wheel event: the scroller under the pointer is the one captured before the pointer moved. For a
  /// named container, that container is the first scroller above the hit (a nested list or editor takes the wheel
  /// first, so it refuses); for any other route, the nearest scroll area is the same one.
  /// Anything that can take a wheel event before the owner: a scroller, a list, an editor. A text area directly inside a
  /// scroll area is that area's document and never scrolls itself (live on 2026-12-22: a TextEdit note never scrolled).
  static let wheelConsumerRoles: Set<String> = containerRoles.union(["AXTextArea", "AXSecureTextField"])

  /// `chain` is the path from the element under the pointer up to the owner, read before the pointer moved: those
  /// were there when the scroll was aimed. Any other potential consumer now between the pointer and the owner refuses
  /// (primitive review of 9b2760b5: an editor or list that appeared under the pointer took the later wheel events).
  /// A named container passes no chain: nothing nested in it may sit between.
  /// The owner must still read as the role it had when the scroll was aimed, and every element between the pointer
  /// and it must have a readable role (primitive review of 0a262acf: an owner that lost its role or became an editor,
  /// and a child whose role couldn't be read, still took the later wheel events).
  /// An element on that path must still read as the role it had then (primitive review of the ab9f59fb candidate: a
  /// button on the path that became an editor or a list took the later wheel events).
  static func wheelOwnerHolds<E>(owner: E, ownerRole: String, container: Bool, chain: [(E, String)] = [], hit: E?,
    role: (E) -> String?, parent: (E) -> E?, same: (E, E) -> Bool) -> Bool {
    var current = hit
    for _ in 0..<64 {
      guard let node = current, let r = role(node), !r.isEmpty else { return false }
      if same(node, owner) { return r == ownerRole }
      if let held = chain.first(where: { same($0.0, node) }) {
        if held.1 != r { return false }
      } else if wheelConsumerRoles.contains(r) {
        guard container, ownerRole == "AXScrollArea", r == "AXTextArea", let up = parent(node), same(up, owner) else { return false }
      }
      current = parent(node)
    }
    return false
  }

  /// Before every wheel event: the scroll owner still reads as it was bound, apart from its value (its contents and
  /// scroll position are free to move): role, subrole, label, title, description and enabled state each as read then,
  /// never disabled. Nothing bound, or nothing readable now, never holds.
  static func ownerHolds(_ bound: LiveExact?, now: LiveExact?) -> Bool {
    guard let bound, let now, !now.role.isEmpty else { return false }
    return now.sameKind(bound) && LiveExact.enabledHolds(bound.enabled, now.enabled)
  }

  /// The nearest scroll area above `owner` (never `owner` itself), every role on the way up read. None is known only
  /// once the walk reaches `top`, the window the view was read from (where `LiveArea.outside` starts). A parent that
  /// doesn't read, a role that doesn't read, a path that ends anywhere else or runs past 64 levels is unknown: a failed
  /// or timed-out AXParent read comes back nil, and a list moved into area B whose parent stopped reading took all three
  /// wheel events as "still in no area" (primitive review of c2429927). The area's state is left for `areaHolds`.
  static func areaAbove<E>(_ owner: E, top: E, role: (E) -> String?, parent: (E) -> E?,
    same: (E, E) -> Bool) -> (handle: E?, known: Bool) {
    var current = parent(owner)
    for _ in 0..<64 {
      guard let node = current, let r = role(node), !r.isEmpty else { return (nil, false) }
      if same(node, top) { return (nil, true) }
      if r == "AXScrollArea" { return (node, true) }
      current = parent(node)
    }
    return (nil, false)
  }

  /// A named list, table or outline sits in a scroll area that is a separate element: that area takes the wheel events
  /// and owns the bar the proof reads, so it is bound with the owner (primitive review of fdd8a5af). The binding is the
  /// area the view recorded (`LiveEntry.area`), never one found later (primitive review of 6359e2bc: the list moved from
  /// "Conversation A" to "Conversation B" between the look and the scroll, and B was bound). Holds only while the
  /// nearest scroll area above the owner (`areaAbove`) is still that one and reads as it was then (`ownerHolds`: whole
  /// name, role, enabled state); recorded with none above it, the walk up must still reach the window without one.
  /// Unknown never holds.
  static func areaHolds<E>(bound: LiveArea<E>, now: (handle: E?, known: Bool), read: (E) -> LiveExact?,
    same: (E, E) -> Bool) -> Bool {
    guard now.known else { return false }
    switch bound {
    case .outside: return now.handle == nil
    case .area(let handle, let exact):
      guard let found = now.handle, same(found, handle) else { return false }
      return ownerHolds(exact, now: read(found))
    case .unknown: return false
    }
  }

  /// When a named list, table or outline is aimed at: the area the view recorded for it (`LiveEntry.area`) must be
  /// known, readable and not disabled now, and still be the one it sits in (`areaHolds`). Returns it as the binding
  /// every wheel event and every bar sample then checks.
  static func bindArea<E>(recorded: LiveArea<E>?, owner: E, top: E, role: (E) -> String?, parent: (E) -> E?,
    read: (E) -> LiveExact?, same: (E, E) -> Bool) throws -> LiveArea<E> {
    guard let recorded else { throw LiveNotDelivered(code: "scroll_owner_unknown") }
    switch recorded {
    case .unknown: throw LiveNotDelivered(code: "scroll_owner_unknown")
    case .outside: break
    case .area(let handle, _):
      guard let now = read(handle), !now.role.isEmpty else { throw LiveNotDelivered(code: "scroll_owner_unknown") }
      guard now.enabled != false else { throw LiveNotDelivered(code: "disabled") }
    }
    guard areaHolds(bound: recorded, now: areaAbove(owner, top: top, role: role, parent: parent, same: same), read: read,
      same: same)
    else { throw LiveNotDelivered(code: "target_changed") }
    return recorded
  }

  /// A scroll's proof sample: where the bound bar stands, read only while the owner reads as it was bound
  /// (`ownerHolds`) both right before and right after the read. A list switched from "Conversation A" to
  /// "Conversation B" right after the last wheel event, with the same area and bar moving, proved the earlier
  /// conversation's scroll (primitive review of 94d1cfe1); an owner that changed or stopped reading gives no sample.
  static func ownedPosition(holds: () -> Bool, read: () -> Double?) -> Double? {
    guard holds(), let value = read(), holds() else { return nil }
    return value
  }

  /// The path from `hit` up to and including `owner` (empty if `owner` is not above it).
  static func wheelChain<E>(from hit: E?, to owner: E, parent: (E) -> E?, same: (E, E) -> Bool) -> [E] {
    var chain = [E]()
    var current = hit
    for _ in 0..<64 {
      guard let node = current else { return [] }
      chain.append(node)
      if same(node, owner) { return chain }
      current = parent(node)
    }
    return []
  }

  /// At mouse-down: the element under the pointer is the target itself or a passive part of it (its label, an
  /// image), never another control nested in it or laid over it. A part whose role can't be read could be anything,
  /// so it refuses too (primitive review of 0a262acf: an unreadable child over the button took the press).
  static func pressLandsOn<E>(_ target: E, hit: E?, role: (E) -> String?, parent: (E) -> E?, same: (E, E) -> Bool) -> Bool {
    var current = hit
    for _ in 0..<64 {
      guard let node = current else { return false }
      if same(node, target) { return true }
      guard let r = role(node), !r.isEmpty, !LiveObservationBuilder.actionableRoles.contains(r), r != "AXSecureTextField"
      else { return false }
      current = parent(node)
    }
    return false
  }

  /// A Return that names no field (`press_key`). Never a downgrade: right after an edit it must pass that edit's own
  /// record (`returnMayGo`), so `edited` is checked by the caller first. Otherwise it goes only while the element that
  /// held focus when the screen was observed still holds it, in the bound window, unprotected. A focus the app
  /// doesn't report is not one the Return can be bound to. Returns a refusal code, or nil to let it go.
  /// Focus is read again after the slower window and role reads, and must still be that element (primitive review of
  /// 9b2760b5: focus moved to a password field during them and the Return followed it).
  /// The same rule binds every key that names no field (primitive review of 0a262acf: a minus went to another field,
  /// a password field or nowhere known after approval), and the element must still read as it did when observed:
  /// role, label, value, enabled and selection (`unchanged`; a draft that replaced the text, a relabelled control or a
  /// new role after the look stops it).
  static func standaloneReturnRefusal<E>(observed: E?, focused: () -> E?, same: (E, E) -> Bool, protected: (E) -> Bool,
    inWindow: (E) -> Bool, unchanged: (E) -> Bool) -> String? {
    guard let observed, let first = focused() else { return "focus_unknown" }
    guard same(observed, first), inWindow(first) else { return "field_focus_changed" }
    if protected(first) { return "protected_field" }
    guard unchanged(first) else { return "field_value_changed" }
    guard let again = focused(), same(again, observed) else { return "field_focus_changed" }
    return nil
  }

  /// What the focused element read as when the screen was observed: the drift check for keys that name no field.
  /// `value` is the whole value, UTF-16 unit by unit, never the signature's cleaned first 120 characters (primitive
  /// review of the 0a262acf candidate: a draft whose end changed, or whose line break moved, still matched).
  /// `exact` holds the whole label and value and the enabled state as read (primitive review of the ab9f59fb candidate).
  struct FocusState: Equatable {
    let exact: LiveExact
    let selection: [Int]?
    let editable: Bool
  }

  /// The focused element's state now, or nil if its role can't be read (then nothing about it is known).
  private func focusState(_ e: AXUIElement, in target: WindowTarget? = nil) -> FocusState? {
    let live = Self.liveRead(e, in: target)
    guard live.readable else { return nil }
    let selection = selectedRange(e).map { [$0.location, $0.length] }
    return FocusState(exact: live.exact, selection: selection, editable: editable(e))
  }

  /// Where the cursor is, and whether a line break can go in there as text. Nothing for a place that takes no text, or whose
  /// text or selection can't be read.
  private func caret(_ e: AXUIElement?, _ state: FocusState?) -> (at: LiveCaret, lines: Bool)? {
    guard let e, let state else { return nil }
    return Self.caret(role: string(e, kAXRoleAttribute) ?? "", state: state,
      places: (attr(e, kAXSelectedTextRangesAttribute) as? [AnyObject])?.count, insertable: { self.selectedTextSettable(e) })
  }

  static func caret(role: String, state: FocusState, places: Int?, insertable: () -> Bool) -> (at: LiveCaret, lines: Bool)? {
    guard state.editable, state.exact.enabled != false, let value = state.exact.value, let selection = state.selection,
      let at = LiveCaret(at: selection, count: value.count, places: places) else { return nil }
    return (at, role == "AXTextArea" && at != .selection && at != .all && insertable())
  }

  /// `e` reads exactly as `observed` did. Nothing observed, or nothing readable now, is never unchanged; nor is a field
  /// that takes text whose value couldn't be read (a missing value is not an empty draft).
  private func focusUnchanged(_ e: AXUIElement, _ observed: FocusState?, in target: WindowTarget? = nil) -> Bool {
    guard let observed, let now = focusState(e, in: target) else { return false }
    return Self.focusSame(observed, now)
  }

  static func focusSame(_ observed: FocusState, _ now: FocusState) -> Bool {
    observed.exact.subroleReadable && now == observed && (!observed.editable || observed.exact.value != nil)
      && LiveExact.enabledHolds(observed.exact.enabled, now.exact.enabled)
  }

  /// A typing batch's destination, read right before the batch: the field exactly (`LiveExact`, its value included)
  /// and its selection.
  struct BatchState: Equatable {
    let exact: LiveExact
    let selection: [Int]?
  }

  /// A native insertion must not adopt a new selection while checking
  /// ownership. Only the approved selection, then the exact inserted prefix
  /// with a collapsed caret, is eligible for the next key.
  static func nativeBatchHolds(_ approved: BatchState, _ now: BatchState, sent: [UInt16]) -> Bool {
    guard let value = approved.exact.value, let selection = approved.selection, selection.count == 2,
      selection[0] >= 0, selection[1] >= 0, selection[0] <= value.count,
      selection[1] <= value.count - selection[0], approved.exact.enabled != false else { return false }
    if sent.isEmpty { return approved == now }
    return now.exact.enabled == approved.exact.enabled && now.selection == [selection[0] + sent.count, 0]
      && batchHolds(approved,now,sent:sent)
  }

  /// Before every typing batch after the first (primitive review of the ab9f59fb candidate: a draft or a selection the
  /// app put in place after the first batch, a disabled field and a relabelled one all took the rest of the text): the
  /// field is still the kind it was before the first batch (role, subrole, whole label, enabled state as read, never
  /// disabled) and holds what that batch's text left there. With the caret known, the text before the caret is
  /// exactly what was there plus what went out, the caret sits right after it, and the text after any selection the
  /// app made from the caret (an inline completion, which the next batch replaces) is exactly what came after the
  /// first batch's selection. With no caret known, only that text added at the end. A value that stopped reading never
  /// holds; one that never read leaves only the field's kind to check.
  static func batchHolds(_ base: BatchState, _ now: BatchState, sent: [UInt16]) -> Bool {
    guard !now.exact.role.isEmpty, now.exact.sameKind(base.exact),
      LiveExact.enabledHolds(base.exact.enabled, now.exact.enabled) else { return false }
    guard let was = base.exact.value else { return true }
    guard let text = now.exact.value else { return false }
    guard let sel = base.selection else {
      return text == was + sent && (now.selection == nil || now.selection == [text.count, 0])
    }
    guard sel.count == 2, sel[0] >= 0, sel[1] >= 0, sel[0] + sel[1] <= was.count,
      let at = now.selection, at.count == 2 else { return false }
    let caret = sel[0] + sent.count
    guard at[0] == caret, at[1] >= 0, caret + at[1] <= text.count else { return false }
    return Array(text[..<caret]) == Array(was[..<sel[0]]) + sent
      && Array(text[(caret + at[1])...]) == Array(was[(sel[0] + sel[1])...])
  }

  /// `e` right before a typing batch, or nil if its role can't be read.
  private func batchState(_ e: AXUIElement) -> BatchState? {
    let live = Self.liveRead(e)
    guard live.readable else { return nil }
    return BatchState(exact: live.exact, selection: selectedRange(e).map { [$0.location, $0.length] })
  }

  /// What kind of effect an act's verification must find (`ActionCheck.confirmed`).
  static func effectKind(_ act: LiveAct) -> ActionCheck.EffectKind {
    switch act {
    case .click, .clickAt, .tab, .item, .reveal: return .click
    case .scroll, .scrollAt: return .scroll
    case .replace, .typeText, .typeTextAt, .document: return .text
    case .pressKey, .pressKeyIn: return .key
    }
  }

  private func protectedElement(_ e: AXUIElement, in target: WindowTarget? = nil) -> Bool {
    guard let role = string(e, kAXRoleAttribute),
      let subrole = Self.controlSubrole(e, role: role, in: target) else { return true }
    return Policy.protectedRole(role, subrole)
  }

  private func hitElement(_ point: CGPoint, pid: pid_t) -> AXUIElement? {
    var found: AXUIElement?
    let root = AXUIElementCreateApplication(pid)
    AXUIElementSetMessagingTimeout(root, 0.1)
    guard AXUIElementCopyElementAtPosition(root, Float(point.x), Float(point.y), &found) == .success else { return nil }
    return found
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
      if current == "AXTextArea", let owner = parent(node), same(owner, expected), role(owner) == "AXScrollArea" {
        // The area's own document (`wheelConsumerRoles`): the area scrolls it.
        candidate = owner
        continue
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

  enum LinkHit { case exact, backdrop, blocked }

  /// A passive container can be returned while AX resolves a web hit asynchronously.
  /// It can only schedule a second read, never authorize a press.
  static func linkHit<E>(_ target: E, hit: E?, passiveRole: (E) -> String?,
    parent: (E) -> E?, same: (E, E) -> Bool) -> LinkHit {
    guard let hit else { return .blocked }
    var node = hit, seen = [E]()
    for _ in 0..<8 {
      if same(node, target) { return .exact }
      guard !seen.contains(where: { same($0, node) }), let role = passiveRole(node) else { return .blocked }
      seen.append(node)
      guard let next = parent(node) else { return .blocked }
      if seen.count == 1 && role == "AXGroup" && !same(next, target) && !same(node, next) {
        return .backdrop
      }
      node = next
    }
    return .blocked
  }

  static func passiveLinkPart(role: String?, actions: [String]?) -> String? {
    guard let role, ["AXGroup", "AXStaticText", "AXImage"].contains(role),
      let actions, actions.allSatisfy({ $0 == "AXShowMenu" || $0 == "AXScrollToVisible" })
    else { return nil }
    return role
  }

  private func linkHit(_ target: AXUIElement, at point: CGPoint, in t: WindowTarget) -> LinkHit {
    let hit = hitElement(point, pid: t.app.processIdentifier)
    guard let hit, belongs(hit, to: t.window), belongs(target, to: t.window) else { return .blocked }
    return Self.linkHit(target, hit: hit, passiveRole: { node in
      var actions: CFArray?
      guard let bounds = rect(node), !bounds.isEmpty, !bounds.isInfinite, bounds.contains(point),
        !self.protectedElement(node), AXUIElementCopyActionNames(node, &actions) == .success else { return nil }
      return Self.passiveLinkPart(role: string(node, kAXRoleAttribute), actions: actions as? [String])
    }, parent: { element($0, kAXParentAttribute) }, same: { CFEqual($0, $1) })
  }

  static func confirmLink(read: () -> LinkHit, settle: () -> Void, validate: () throws -> Void) throws {
    switch read() {
    case .blocked: throw Refusal("occluded")
    case .backdrop:
      settle()
      guard read() == .exact else { throw Refusal("occluded") }
    case .exact: break
    }
    try validate()
    guard read() == .exact else { throw Refusal("occluded") }
  }

  func revalidateClick(view: UInt64, ref: String, exempt: [CGRect]) throws {
    let entry = try table.resolve(ref: ref, view: view)
    if let player = nativePlayer {
      guard let t = target, entry.role == "AXButton", entry.handle == player.scene.button,
        entry.recognized == nil else { throw Refusal("stale") }
      try checkPlayer(t,view:view,exempt:exempt,afterHover:false)
    }
    guard entry.role == "AXLink", entry.recognized == nil else {
      return try revalidate(view: view, ref: ref, exempt: exempt)
    }
    guard let t = target, !t.app.isTerminated, let frame = rect(entry.handle),
      frame == entry.frame, string(entry.handle, kAXRoleAttribute) == "AXLink"
    else { throw Refusal("moved") }
    let point = CGPoint(x: frame.midX, y: frame.midY)
    try Self.confirmLink(read: { self.linkHit(entry.handle, at: point, in: t) },
      settle: { Thread.sleep(forTimeInterval: 0.06) }, validate: {
        try self.revalidate(view: view, ref: ref, exempt: exempt)
        guard self.resolved?.point == point, rect(entry.handle) == frame else { throw Refusal("moved") }
      })
  }

  private func fieldHit(_ binding: LiveWebField, in t: WindowTarget, at frame: CGRect? = nil) -> LiveWebField.Hit {
    let aim = frame ?? binding.frame
    let point = CGPoint(x:aim.midX,y:aim.midY)
    guard LiveNativePointer.owns(point,in:t), let hit = hitElement(point,pid:t.app.processIdentifier),
      belongs(hit,to:t.window), belongs(binding.field,to:t.window),
      !protectedElement(hit), let bounds = rect(hit), !bounds.isInfinite, bounds.contains(point)
    else { return .blocked }
    if CFEqual(hit,binding.field) { return .field }
    guard binding.groups.contains(hit), string(hit,kAXRoleAttribute) == "AXGroup",
      bounds.contains(aim) else { return .blocked }
    return .ancestor
  }

  func revalidateReplacement(view: UInt64, ref: String, exempt: [CGRect], check: () throws -> Void) throws {
    let entry = try table.resolve(ref:ref,view:view)
    guard let t = target else { throw Refusal("target_gone") }
    guard ax.browser(t.app) else {
      return try revalidate(view:view,ref:ref,exempt:exempt)
    }
    // The browser's own box has no document to be held to. Everything else a box in any other app is held to applies.
    if browserOwn(entry.handle,in:t) {
      try check()
      try revalidate(view:view,ref:ref,exempt:exempt,uncovered:!ownFocus(entry.handle,in:t))
      guard browserOwn(entry.handle,in:t) else { throw Refusal("element_changed") }
      return try check()
    }
    // A missing document, ambiguous field or mismatch must not downgrade
    // a browser edit to the generic replacement path.
    // Not a window that changed: trying the same box again can't help.
    guard entry.recognized == nil, let web = webView, let binding = web.fields[entry.handle] else { throw Refusal("field_not_readable") }
    guard CFEqual(binding.field,entry.handle), web.view == view, belongs(binding.responder,to:t.window),
      !protectedElement(binding.responder),
      entry.frame == binding.frame, entry.exact?.value != nil else { throw Refusal("stale") }
    func open() throws {
      try check()
      guard !t.app.isTerminated, t.app.isActive, t.app.launchDate == t.launch,
        same(element(AXUIElementCreateApplication(t.app.processIdentifier),kAXFocusedWindowAttribute),t.window),
        same(focusedElement(t),binding.responder)
      else { throw Refusal("target_gone") }
    }
    guard binding.holds(web.document,beforeFocus:true) else { throw Refusal("content_changed") }
    try LiveWebField.confirm(read:{ self.fieldHit(binding,in:t) }, check:open,
      pause:{ Thread.sleep(forTimeInterval:0.06) }, validate:{
        try self.revalidate(view:view,ref:ref,exempt:exempt)
        guard let fresh = self.pageInfo(t).1, web.document.matches(fresh),
          binding.holds(fresh,beforeFocus:true) else { throw Refusal("content_changed") }
      })
  }

  /// A text box of the browser itself, such as its address bar, never one in a page: every parent reads, up to exactly
  /// this window, and none is a web area. A failed read is never that proof.
  static func outsidePage<E>(_ box: E, window: E, role: (E) -> String?, parent: (E) -> E?, same: (E, E) -> Bool) -> Bool {
    guard let own = role(box), ActionCheck.textRoles.contains(own) else { return false }
    return nativeAncestors(box, window: window, role: role, parent: parent, same: same)
  }

  static func nativeAncestors<E>(_ box: E, window: E, role: (E) -> String?, parent: (E) -> E?, same: (E, E) -> Bool) -> Bool {
    var node = box
    for _ in 0..<Policy.maxAncestry {
      guard let up = parent(node) else { return false }
      if same(up, window) { return true }
      guard let kind = role(up), LiveProjector.nativeAncestor(kind) else { return false }
      node = up
    }
    return false
  }

  private func browserOwn(_ box: AXUIElement, in t: WindowTarget) -> Bool {
    Self.outsidePage(box, window: t.window, role: { string($0, kAXRoleAttribute) },
      parent: { element($0, kAXParentAttribute) }, same: { CFEqual($0, $1) })
  }

  /// A box of the browser itself that holds focus. Its own list of suggestions then lies over it, which matters to a
  /// click and to nothing else: text and keys go by focus, checked again right before each of them.
  private func ownFocus(_ box: AXUIElement, in t: WindowTarget) -> Bool {
    ax.browser(t.app) && same(focusedElement(t), box) && browserOwn(box, in: t)
  }

  func revalidateReturn(view: UInt64, ref: String, exempt: [CGRect]) throws {
    let entry = try table.resolve(ref: ref, view: view)
    var uncovered = true
    if let t = target, case .record(let edit) = lastEdit, edit.windowID == t.windowID, CFEqual(edit.field, entry.handle) {
      uncovered = !ownFocus(entry.handle, in: t)
    }
    try revalidate(view: view, ref: ref, exempt: exempt, uncovered: uncovered)
  }

  func revalidate(view: UInt64, ref: String, exempt: [CGRect]) throws {
    try revalidate(view:view,ref:ref,exempt:exempt,uncovered:true)
  }

  func stillReads(view: UInt64, ref: String) -> Bool {
    // Words read off the picture can't be read again this quickly, so they never vouch for a changed one.
    guard let entry = try? table.resolve(ref: ref, view: view), entry.recognized == nil else { return false }
    let live = Self.liveRead(entry.handle, in: target)
    return live.readable && live.role == entry.role && Self.exactHolds(entry.exact, live.exact)
      && rect(entry.handle).map { Self.near($0, entry.frame) } == true
  }

  private func revalidate(view: UInt64, ref: String, exempt: [CGRect], uncovered: Bool) throws {
    guard let t = target, !t.app.isTerminated, windowNumber(t.window) == t.windowID, let windowFrame = rect(t.window)
    else { throw Refusal("target_gone") }
    guard Self.near(windowFrame, observedWindowFrame) else { throw Refusal("moved") }
    try revalidateEditor(view:view,window:t,exempt:exempt)
    let entry = try table.resolve(ref: ref, view: view)
    let live = Self.liveRead(entry.handle, in: t)
    guard !live.secure else { throw Refusal("protected_field") }
    let read = LiveElementRead(handle: entry.handle, role: live.role, enabled: live.enabled, frame: rect(entry.handle),
      windowFrame: windowFrame, signature: live.signature)
    switch LiveVerifier.revalidate(entry, live: read, exempt: exempt, same: Self.identical) {
    case .failure(let refusal): throw refusal
    case .success(let ok):
      // Exactly as projected, not just the signature's cleaned first 120 characters (primitive review of the ab9f59fb
      // candidate: a draft's end or line break changed, or its enabled state stopped reading, and it still passed).
      guard live.readable, Self.exactHolds(entry.exact, live.exact) else { throw Refusal("content_changed") }
      // Hit-test: the point we would click must still land on this element, not on something over it.
      guard !uncovered || hit(ok.point, is: entry.handle, pid: t.app.processIdentifier) else { throw Refusal("occluded") }
      if let rec = entry.recognized { try recheck(rec, windowFrame: windowFrame) }
      resolved = (view, ref, ok.point, nil)
    }
  }

  /// For acts that name no element: the bound window is alive, unmoved and the same one observed.
  func revalidateWindow(view: UInt64, exempt: [CGRect]) throws {
    guard let t = target, !t.app.isTerminated, windowNumber(t.window) == t.windowID, let windowFrame = rect(t.window)
    else { throw Refusal("target_gone") }
    guard Self.near(windowFrame, observedWindowFrame) else { throw Refusal("moved") }
    try revalidateEditor(view:view,window:t,exempt:exempt)
    if var address = nativeAddress {
      guard address.refreshed, address.view == view, address.checkedExempt == nil,
        address.stamp.sameStream(as:captureFrame), address.epoch == latch.state().0,
        !exempt.contains(where:{ $0.intersects(address.bar.frame) || $0.intersects(address.chrome.button.frame) })
      else { throw Refusal("stale") }
      address.checkedExempt = address.exempt + exempt
      nativeAddress = address
    }
    if var candidate = nativeItem {
      nativeItem = nil
      guard candidate.refreshed, candidate.view == view, !candidate.checked,
        candidate.capture.sameStream(as:captureFrame), candidate.epoch == latch.state().0,
        candidate.list.permitsCreation(candidate.request) || candidate.list.target(candidate.request) != nil,
        !exempt.contains(where:{ $0.intersects(candidate.field) }) else { throw Refusal("stale") }
      candidate.exempt += exempt
      candidate.checked = true
      nativeItem = candidate
    }
    resolved = nil
  }

  func revalidateDocumentReturn(view: UInt64, exempt: [CGRect]) throws {
    guard let edit = nativeEdit, edit.view == view, edit.kind == "newline",
      edit.scene.document != nil, edit.scene.field.focused, edit.scene.selection.length == 0
    else { throw Refusal("stale") }
    try revalidateWindow(view:view,exempt:exempt)
  }

  /// Checking the image alone never prepares an action. Only the exact
  /// original Accessibility recipient can supply a dispatchable entry.
  func checkPixel(view: UInt64, at: [Int], exempt: [CGRect]) throws -> CGPoint {
    resolved = nil
    guard let t = target, !t.app.isTerminated, windowNumber(t.window) == t.windowID, let windowFrame = rect(t.window)
    else { throw Refusal("target_gone") }
    guard Self.near(windowFrame, observedWindowFrame) else { throw Refusal("moved") }
    guard let shot = frozen else { throw Refusal("no_screenshot") }
    guard shot.view == view, table.view == view, let geometry = table.geometry else { throw Refusal("stale") }
    let point = try LiveClickAt.map(at, geometry: geometry, view: view, window: windowFrame, exempt: exempt)
    _ = try elementUnder(point, root: AXUIElementCreateApplication(t.app.processIdentifier), window: t.window)
    guard #available(macOS 14.0, *), let capture else { throw Refusal("capture_unavailable") }
    try LiveClickAt.recheck(frozen: shot.sample.image, geometry: geometry, point: point, view: view,
      capture: { global in
        capture.captureRegion(global.offsetBy(dx: -geometry.windowFrame.minX, dy: -geometry.windowFrame.minY),
          windowSize: geometry.windowFrame.size, timeout: 0.5)
      },
      pause: { Thread.sleep(forTimeInterval: $0) })
    return point
  }

  static func pixelRecipient<H>(_ entry: LiveEntry<H>, point: CGPoint, hit: H?, frame: CGRect,
    role: String, signature: String, exact: LiveExact?, same: (H,H) -> Bool) -> Bool {
    guard let hit, entry.recognized == nil, same(entry.handle,hit),
      frame == entry.frame, frame.contains(point), role == entry.role,
      entry.signature == signature, exactHolds(entry.exact,exact) else { return false }
    return true
  }

  private func checkRecipient(_ entry: LiveEntry<AXUIElement>, point: CGPoint, in t: WindowTarget) throws {
    let pid = t.app.processIdentifier
    let hit = try elementUnder(point,root:AXUIElementCreateApplication(pid),window:t.window)
    guard Self.pixelRecipient(entry,point:point,hit:hit.element,frame:hit.frame,
      role:hit.role,signature:hit.signature,exact:hit.exact,same:Self.identical),
      let final = hitElement(point,pid:pid), CFEqual(final,entry.handle)
    else { throw Refusal("target_changed") }
  }

  func revalidateAt(view: UInt64, at: [Int], ref: String, exempt: [CGRect]) throws {
    resolved = nil
    let entry = try table.resolve(ref:ref,view:view)
    let point = try checkPixel(view:view,at:at,exempt:exempt)
    guard let t = target else { throw Refusal("target_gone") }
    try checkRecipient(entry,point:point,in:t)
    resolved = (view, LiveClickAt.pseudoRef(at), point, entry)
  }

  /// The pixels around `point` still match the screenshot the model was shown for `view`.
  private func pixelsStill(view: UInt64, point: CGPoint) throws {
    guard let shot = frozen, shot.view == view, table.view == view, let geometry = table.geometry else { throw Refusal("stale") }
    guard #available(macOS 14.0, *), let capture else { throw Refusal("capture_unavailable") }
    try LiveClickAt.recheck(frozen: shot.sample.image, geometry: geometry, point: point, view: view,
      capture: { global in
        capture.captureRegion(global.offsetBy(dx: -geometry.windowFrame.minX, dy: -geometry.windowFrame.minY),
          windowSize: geometry.windowFrame.size, timeout: 0.5)
      },
      pause: { Thread.sleep(forTimeInterval: $0) })
  }

  /// What `deliver` acts on: the table's entry for a ref, the synthetic entry `revalidateAt` stored for a pixel
  /// (never a table lookup), nothing for a keyboard act. A mismatch with what was just revalidated is `stale`.
  static func spot(for act: LiveAct, view: UInt64, resolved: (view: UInt64, ref: String, point: CGPoint, entry: LiveEntry<AXUIElement>?)?,
    lookup: (String) throws -> LiveEntry<AXUIElement>) throws -> (entry: LiveEntry<AXUIElement>?, point: CGPoint) {
    if let ref = act.ref {
      guard let r = resolved, r.view == view, r.ref == ref else { throw LiveNotDelivered(code: "stale") }
      return (try lookup(ref), r.point)
    }
    if let at = act.at {
      guard let r = resolved, r.view == view, r.ref == LiveClickAt.pseudoRef(at), let entry = r.entry
      else { throw LiveNotDelivered(code: "stale") }
      return (entry, r.point)
    }
    guard resolved == nil else { throw LiveNotDelivered(code: "stale") }
    return (nil, .zero)
  }

  // MARK: deliver

  /// Codes `Input` throws before posting anything. Everything else thrown inside an input call may
  /// follow a posted event, so it stays `uncertain`.
  private static let beforePosting = ["point_outside_window", "invalid_arguments", "target_changed", "window_moved_or_closed",
    "app_would_not_come_forward", "point_on_computer_use_prompt", "event_creation_failed"]
  /// A scroll's steps as turns of the wheel. A long one goes in bigger turns, so it is over in the same half second.
  static func wheel(steps: Int) -> (turns: Int, lines: Int32) {
    steps <= 5 ? (steps, 3) : ((steps + 4) / 5, 15)
  }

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

  func deliver(_ act: LiveAct, view: UInt64, id: String, checkDelivery: (_ sent: Bool) throws -> Void) throws -> Bool? {
    stagedAddress = nil
    let resultQuery = nativeQuery
    let resultClick = nativeResult
    let nativeSubmit = nativeSearch
    nativeSearch = nil
    nativeResult = nil
    nativeQuery = nil
    submittedResults = nil
    searchSource = nil
    let edit = lastEdit
    lastEdit = nil
    let web = webView
    webView = nil
    matchedTitle = nil
    if case .tab(let title) = act {
      return try switchTab(title,view:view,id:id,checkDelivery:checkDelivery)
    }
    nativeAddress = nil
    if case .document(let operation) = act {
      return try applyDocument(operation,view:view,id:id,checkDelivery:checkDelivery)
    }
    if case .item(let item) = act {
      return try applyItem(item,view:view,id:id,checkDelivery:checkDelivery)
    }
    if case .reveal(let ref) = act {
      return try revealPlayer(ref,view:view,id:id,checkDelivery:checkDelivery)
    }
    guard !playerNeedsReveal else { throw LiveNotDelivered(code:"target_changed") }
    guard let t = target else { throw LiveNotDelivered(code: "stale") }
    // Keyboard acts may name no element; everything else (and a targeted type_text) needs the
    // ref `revalidate` just resolved, in this view.
    let (entry, point) = try Self.spot(for: act, view: view, resolved: resolved) { try self.table.resolve(ref: $0, view: view) }
    let webField: LiveWebField? = {
      guard case .replace = act, let entry, let web, web.view == view, let binding = web.fields[entry.handle],
        CFEqual(binding.field,entry.handle) else { return nil }
      return binding
    }()
    if let pin = resultQuery {
      guard pin.checked, pin.refreshed, pin.view == view,
        case .replace(let ref,let text) = act, ref == pin.ref, !text.isEmpty, text.utf16.count <= 120,
        LiveText.clean(text).utf16.elementsEqual(text.utf16),
        let field = webField, field.field == pin.source.form.field.handle, field.responder == pin.focus,
        let old = pin.source.form.field.exact.value, !text.utf16.elementsEqual(old),
        pin.matches(try queryTree(t,view:view,home:pin.source.tab != nil,refreshed:true,exempt:pin.exempt).pin)
      else { throw LiveNotDelivered(code:"search_changed") }
    }
    let ownBox: Bool = {
      guard case .replace = act, let entry, webField == nil, entry.recognized == nil, ax.browser(t.app) else { return false }
      return browserOwn(entry.handle,in:t)
    }()
    if case .replace = act, ax.browser(t.app), webField == nil, !ownBox {
      throw LiveNotDelivered(code:"target_changed")
    }
    var replacementPin: LiveWebField.Layout?
    var webLanding: LiveWebField.Layout?
    var webSelectionDeadline: Double?
    func checkedDocument(_ binding: LiveWebField, beforeFocus: Bool) -> LiveWebView.Document? {
      guard let web else { return nil }
      guard !t.app.isTerminated, t.app.isActive, t.app.launchDate == t.launch,
        windowNumber(t.window) == t.windowID, rect(t.window) == t.frame,
        let fresh = pageInfo(t).1, web.document.matches(fresh),
        same(element(AXUIElementCreateApplication(t.app.processIdentifier),kAXFocusedWindowAttribute),t.window),
        same(focusedElement(t),beforeFocus ? binding.responder : binding.field) else { return nil }
      return fresh
    }
    var priorQueryConsumed = false
    func verifyField(_ beforeFocus: Bool) throws {
      guard let webField else { return }
      if let pin = resultQuery {
        try self.latch.check(id,epoch:pin.epoch)
        guard pin.stamp.sameStream(as:self.captureFrame), pin.source.form.stillOwned(in:pin.document.area)
        else { throw LiveNotDelivered(code:"search_changed") }
        if !priorQueryConsumed {
          guard beforeFocus || replacementPin != nil,
            self.queryHolds(pin,in:t,focusedFrame:beforeFocus ? nil : replacementPin?.frame)
          else { throw LiveNotDelivered(code:"search_changed") }
          if !beforeFocus { priorQueryConsumed = true }
        }
      }
      guard beforeFocus == (replacementPin == nil),
        let fresh = checkedDocument(webField,beforeFocus:beforeFocus),
        webField.holds(fresh,beforeFocus:beforeFocus,pinned:replacementPin?.frame),
        fieldHit(webField,in:t,at:replacementPin?.frame) == .field,
        same(element(AXUIElementCreateApplication(t.app.processIdentifier),kAXFocusedWindowAttribute),t.window),
        same(focusedElement(t),beforeFocus ? webField.responder : webField.field)
      else { throw LiveNotDelivered(code:"target_changed") }
    }
    // Browsers can acknowledge AXFocused while the page still owns
    // focus. Wait once, only for that exact page to yield this field.
    func awaitWebField(_ began: Double, _ check: () throws -> Void) throws {
      guard let webField, let web, let approved = entry?.exact, let units = approved.value
      else { throw Refusal("field_changed") }
      webSelectionDeadline = began + 0.4
      guard webField.allowsWait(in:web.document) else { return }
      let f = webField.field
      let limit = began + 0.10
      try self.ax.withDeadline(max(0,limit - ProcessInfo.processInfo.systemUptime)) {
        webLanding = try webField.awaitFocus(in:web.document,window:t,units:units,until:limit,approved:{
          self.belongs(f,to:t.window) && self.belongs(web.document.area,to:t.window)
            && self.fieldHolds(f,approved,value:true)
        },check:check)
      }
    }
    let proof: LiveWebProof? = {
      guard case .click(let ref) = act, let web, web.view == view, let entry, entry.recognized == nil else { return nil }
      if entry.role == "AXLink" { return web.links[entry.handle] }
      guard let pair = searchBinding, pair.view == view, pair.button == ref else { return nil }
      return LiveWebProof(origin:web.document.page,query:pair.query)
    }()
    let webStamp = proof == nil ? nil : captureFrame
    if let pin = resultClick {
      guard pin.checked, pin.refreshed, pin.view == view, case .click(let ref) = act,
        pin.ref == ref, let entry, entry.handle == pin.handle, proof?.target != nil,
        pin.stamp.sameStream(as:webStamp) else { throw LiveNotDelivered(code:"target_changed") }
    }
    if let nativeSubmit {
      guard nativeSubmit.view == view, nativeSubmit.refreshed, case .click(let ref) = act,
        nativeSubmit.button == ref, let query = proof?.query,
        nativeSubmit.source.query.utf16.elementsEqual(query.utf16)
      else { throw LiveNotDelivered(code:"target_changed") }
    }
    if let proof {
      guard let web, let entry, let current = pageInfo(t).1, proof.stillAtOrigin(current.page),
        CFEqual(current.area,web.document.area), web.holds(entry.handle,proof:proof)
      else { throw LiveNotDelivered(code:"target_changed") }
    }
    // A screenshot pixel: window z-order must hand the point to the bound window before every press.
    let pixel: CGPoint? = act.at == nil ? nil : point
    let delivery = DeliveryMode.foreground
    let input = Input(ax: ax, latch: latch, fullAccess: false)
    input.route = { try self.keyRoute(t) }
    var watch: AXChangeWatch?
    defer { watch?.stop(); CursorOverlayIntegration.hideAfterAction() }
    var acting = false
    // Even a preparatory click or pointer move can affect the app. From then on nothing
    // thrown is "not delivered" (`settled`).
    let exposed = nativePlayer?.exposed == true
    let documentReturn = nativeEdit?.kind == "newline"
    let conditionalDraft = nativeEdit?.scene.binding != nil
    var sent = false
    var dispatchedAt: Double?
    func guardOpen() throws {
      // A move spends retry eligibility but does not authorize the down.
      // Keep checking the original picture until the actual button press.
      switch act {
      case .click, .clickAt: try checkDelivery(dispatchedAt != nil)
      default: try checkDelivery(sent)
      }
    }
    // Visual evidence starts only at the requested press, wheel, key or write, after preparation.
    func markDispatch() {
      if dispatchedAt == nil { dispatchedAt = ProcessInfo.processInfo.systemUptime }
    }
    // Where a type_text with a ref must type, fixed when its field took focus.
    var keyTarget: KeyTarget<AXUIElement>?
    // The element a type_text's keys were checked against, once they went.
    var typedInto: AXUIElement?
    // The field an edit or a key goes into and what it was (`FieldKind`), read before its first event and before the
    // checks that hold it to what was approved: the only baseline a Return after it is checked against. What it reads
    // afterwards never becomes that baseline (primitive review of 9c8bb0f3: "To Amber" became "To Blue" on the last
    // text event, the key or the click, and the record taken afterwards held "To Blue", so the Return went there).
    var destination: (element: AXUIElement, kind: FieldKind)?
    // The text a typing act must leave in place of the selection (`ActionCheck.typedExactly`).
    let typed: String? = {
      switch act {
      case .replace(_, let text), .typeText(_, let text), .typeTextAt(_, let text): return text
      default: return nil
      }
    }()
    // A key with no modifier that types a character: its edit is exactly that character (primitive review of
    // 0a262acf: an unrelated draft replacing the field counted as the minus key's edit and armed the Return).
    let keyChar: String? = {
      if case .pressKey("return") = act, nativeEdit?.kind == "newline" { return "\n" }
      if case .pressKey(let keys) = act, !LiveSession.isReturn(keys) { return LiveKeys.typedCharacter(keys) }
      return nil
    }()
    let expected = typed ?? keyChar
    // What held focus when this view was observed, and how it read then.
    let observed = observedFocus.flatMap { $0.view == view ? $0 : nil }
    // The same bound native controls as the observation. Typing and a Return after an edit
    // still require the field's own strict subrole read.
    func verifyStandalone() throws {
      if let code = Self.standaloneReturnRefusal(observed: observed?.element, focused: { self.focusedElement(t) },
        same: { CFEqual($0, $1) }, protected: { self.protectedElement($0, in: t) },
        inWindow: { self.belongs($0, to: t.window) },
        unchanged: { self.focusUnchanged($0, observed?.state, in: t) }) { throw LiveNotDelivered(code: code) }
    }
    // Stop, a takeover or the input latch. Checked on every pass of a wait.
    func stillOpen() throws {
      try guardOpen()
      try latch.check(id)
      // The hover or a previous wheel event may have put a different list
      // under the pointer. Check before moving and again before every wheel.
      if case .scroll = act, let entry, Self.scrollRoles.contains(entry.role) {
        var hit: AXUIElement?
        let root = AXUIElementCreateApplication(t.app.processIdentifier)
        // An enabled state read when the list was projected must still read (primitive review of the ab9f59fb
        // candidate: losing it is never permission).
        guard let frame = rect(entry.handle), Self.near(frame, entry.frame),
          LiveExact.enabledHolds(entry.exact?.enabled, attr(entry.handle, kAXEnabledAttribute) as? Bool),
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
        // Both exactly as projected: whole label and value, enabled state as read (primitive review of the ab9f59fb
        // candidate: the signature's first 120 characters and an assumed "enabled" let a changed control pass).
        let control = Self.liveRead(button.handle)
        let live = Self.liveRead(field.handle)
        guard control.readable, control.role == button.role, Self.exactHolds(button.exact, control.exact),
              live.readable, !live.secure, !Policy.protectedRole(live.rawRole, live.subrole),
              live.role == field.role, Self.exactHolds(field.exact, live.exact) else { return nil }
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
      markDispatch()
    }
    // `goingOut` for every click or wheel event, including a click made only to focus a field: in the foreground
    // (and always on a screenshot pixel) the first window at the point, past our cursor overlay, must be the bound
    // window, so a floating window over it never takes the press. The window list read can be slow, so Stop, a
    // takeover and the latch are checked again after it (review of 7c911d70). Refusing here, before `sent`, posts nothing.
    // `hold` is the act's fast target proof (a hit test), run once more last, after the window list read: a control can
    // take the point during any slower read (primitive review of 0a262acf).
    var pointerPermit: LiveNativePointer.Permit?
    let pointerEpoch = resultClick?.epoch ?? nativeSubmit?.source.epoch ?? nativePlayer?.scene.epoch ?? latch.state().0
    func finalRecipient() throws {
      guard let permit = pointerPermit else { return }
      try Self.finalRecipient(permit,id:id,latch:latch,epoch:pointerEpoch,open:guardOpen,
        front:{ NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier },
        source:{
          if let submit = nativeSubmit, let edited = submit.source.original {
            return self.ax.withDeadline(0.10) {
              let field = submit.form.field.handle
              guard let doc = self.pageInfo(t,strictSurface:true).1, doc.matches(submit.source.document),
                submit.source.stamp.sameStream(as:self.captureFrame), submit.form == edited.form,
                submit.form.stillOwned(in:doc.area), same(self.focusedElement(t),field),
                rect(field) == edited.form.field.frame, rect(submit.form.button.handle) == edited.form.button.frame,
                self.hit(point,is:submit.form.button.handle,pid:t.app.processIdentifier),
                Self.exactHolds(submit.form.button.exact,Self.liveRead(submit.form.button.handle).exact),
                let snapshot = LiveFocusedEdit.read(field), snapshot.matches(submit.source.query,edited.selection),
                same(self.focusedElement(t),field) else { return false }
              return edited.current(in:t)
            }
          }
          guard let pin = resultClick else { return true }
          return self.ax.withDeadline(0.10) {
            guard let web, let proof, pin.prefix.holds(read:{
              LiveResultPrefix.read($0,owner:t.app.processIdentifier)
            }), let current = self.pageInfo(t,strictSurface:true).1, current.matches(pin.document),
              pin.submission?.holds(t,doc:current,rows:pin.results,epoch:pointerEpoch,stamp:self.captureFrame) != false,
              web.holds(pin.handle,proof:proof), same(self.focusedElement(t),pin.focus),
              pin.stamp.sameStream(as:self.captureFrame), self.linkHit(pin.handle,at:point,in:t) == .exact
            else { return false }
            return pin.results.inventory.current()
          }
        })
    }
    func goingPress(_ mode: DeliveryMode, at spot: CGPoint, aim: () throws -> Void, hold: () throws -> Void) throws {
      pointerPermit = nil
      // The act's own target proof first (slow AX and pixel reads), then the usual last checks after it.
      try aim()
      try Self.lastCheck(mode, stillOpen: stillOpen,
        targetInFront: { NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier })
      if mode == .foreground || pixel != nil {
        if mode == .foreground {
          if case .click = act, pixel == nil, let entry, entry.recognized == nil,
            nativeSubmit != nil || nativePlayer != nil || proof?.target != nil {
            // For a positional result, acquire the short-lived routing
            // permit after the slower document and hover checks below.
            if resultClick == nil && nativeSubmit?.source.original == nil {
              guard let permit = LiveNativePointer.permit(spot,in:t) else { throw LiveNotDelivered(code:"window_covered") }
              pointerPermit = permit
            }
          } else {
            guard let top = LiveForeground.owner(at:pixel ?? spot),
              top.number == Int(t.windowID), top.pid == t.app.processIdentifier
            else { throw LiveNotDelivered(code:"window_covered") }
          }
        } else {
          do { try Input.requireTopWindow(at: pixel ?? spot, windowID: t.windowID) } catch { throw LiveNotDelivered(code: Self.shortCode(error)) }
        }
        try stillOpen()
      }
      try hold()
      if let pin = resultClick {
        guard mode == .foreground, self.resultHolds(pin,in:t),
          let permit = LiveNativePointer.permit(spot,in:t)
        else { throw LiveNotDelivered(code:"target_changed") }
        pointerPermit = permit
      } else if let submit = nativeSubmit, submit.source.original != nil {
        guard mode == .foreground, self.searchHolds(submit.source,form:submit.form,in:t,exempt:submit.exempt),
          let permit = LiveNativePointer.permit(spot,in:t) else { throw LiveNotDelivered(code:"search_changed") }
        pointerPermit = permit
      }
      // Hover, a new child, or a changed responder can invalidate the
      // target during the earlier image and window checks.
      if let pixel {
        guard let entry else { throw LiveNotDelivered(code:"target_changed") }
        do { try self.checkRecipient(entry,point:pixel,in:t) }
        catch { throw LiveNotDelivered(code:"target_changed") }
        if mode == .foreground {
          guard let proof = LiveNativePointer.strictPermit(pixel,in:t,matching:entry.handle)
          else { throw LiveNotDelivered(code:"window_covered") }
          pointerPermit = proof
        } else {
          do { try Input.requireTopWindow(at:pixel,windowID:t.windowID) }
          catch { throw LiveNotDelivered(code:Self.shortCode(error)) }
        }
      }
      // The window list and hit reads are slow: the front app is read again after them, with Stop and a takeover
      // around it (primitive review of the 0a262acf candidate: another app came forward during the window read).
      try Self.lastCheck(mode, stillOpen: stillOpen,
        targetInFront: { NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier })
      try finalRecipient()
      // An exposed player has no preparatory move. Only the actual down
      // can spend its press authorization, after the final pointer read.
      if !exposed { sent = true }
    }
    let pid = t.app.processIdentifier
    let role: (AXUIElement) -> String? = { string($0, kAXRoleAttribute) }
    let parent: (AXUIElement) -> AXUIElement? = { element($0, kAXParentAttribute) }
    // At mouse-down (after the pointer moved and hovered): the exact control approved is under the pointer, reading
    // as it did, and for a screenshot pixel the pixels there still match (primitive review of c83f2a78: a swapped,
    // relabelled, disabled or nested button, or a protected field under a pixel, still got mouse-down).
    // The approved control (or a passive part of it) is what the pointer is over now.
    var pressState: [String?]?
    func landed() throws {
      guard let entry else { throw LiveNotDelivered(code: "stale") }
      if let player = self.nativePlayer {
        guard case .click = act, entry.handle == player.scene.button,
          self.ownsPlayer(player.scene,window:t,exempt:player.exempt,pause:player.pause),
          Self.exactHolds(player.scene.control.exact,Self.liveRead(entry.handle).exact),
          same(self.hitElement(point,pid:pid),entry.handle),
          let baseline = player.scene.control.pressBaseline(Self.liveState(entry.handle))
        else { throw LiveNotDelivered(code:"target_changed") }
        pressState = baseline
        return
      }
      if let proof {
        guard let web, let current = self.pageInfo(t).1, proof.stillAtOrigin(current.page),
          current.bounds == web.document.bounds, CFEqual(current.area,web.document.area),
          web.holds(entry.handle,proof:proof) else { throw LiveNotDelivered(code:"target_changed") }
        try stillOpen()
      }
      if case .click = act, entry.role == "AXLink", entry.recognized == nil {
        guard let window = rect(t.window), Self.near(window, observedWindowFrame),
          rect(entry.handle) == entry.frame, self.linkHit(entry.handle, at: point, in: t) == .exact
        else { throw LiveNotDelivered(code: "target_changed") }
        return
      }
      guard Self.pressLandsOn(entry.handle, hit: self.hitElement(point, pid: pid), role: role, parent: parent,
        same: { CFEqual($0, $1) }) else { throw LiveNotDelivered(code: "target_changed") }
    }
    // What the clicked control read as at mouse-down: the baseline its effect is judged from, never the state before
    // the pointer moved (primitive review of the ab9f59fb candidate: a hover that changed the label counted as the
    // click's effect).
    var playerChecks = 0
    func aimClick() throws {
      guard let entry else { throw LiveNotDelivered(code: "stale") }
      if let pin = resultClick {
        guard delivery == .foreground, entry.handle == pin.handle,
          let fresh = try? self.resultTree(t,view:view,position:pin.position,refreshed:true,
            exempt:pin.exempt,submission:pin.submission),
          pin.matches(fresh.pin) else { throw LiveNotDelivered(code:"target_changed") }
        try stillOpen()
      }
      if let submit = nativeSubmit {
        guard entry.handle == submit.form.button.handle,
          self.searchTree(submit.source,in:t,exempt:submit.exempt)?.0 == submit.form
        else { throw LiveNotDelivered(code:"search_changed") }
        try stillOpen()
      }
      if let player = self.nativePlayer {
        guard delivery == .foreground, playerChecks < 2, entry.handle == player.scene.button,
          Self.exactHolds(entry.exact,player.scene.control.exact)
        else { throw LiveNotDelivered(code:"target_changed") }
        do {
          try self.checkPlayer(t,view:view,exempt:player.exempt,afterHover:playerChecks == 1,
            open:{ (try? stillOpen()) != nil })
        }
        catch { throw LiveNotDelivered(code:"target_changed") }
        playerChecks += 1
        try stillOpen()
      }
      try landed()
      // Exactly as approved: role, subrole, whole label and value, and the enabled state as read (primitive review of
      // the ab9f59fb candidate: a label changed past its first 120 characters or in a line break, or an enabled state
      // that stopped reading, still got mouse-down).
      let live = Self.liveRead(entry.handle, in: t)
      guard live.readable, live.role == entry.role, !live.secure, !Policy.protectedRole(live.rawRole, live.subrole),
        Self.exactHolds(self.nativePlayer?.scene.control.exact ?? entry.exact, live.exact)
      else { throw LiveNotDelivered(code: "target_changed") }
      do {
        if act.at != nil { try self.pixelsStill(view: view, point: point) }
        else if let rec = entry.recognized, let frame = rect(t.window) { try self.recheck(rec, windowFrame: frame) }
      } catch let e as LiveNotDelivered { throw e } catch { throw LiveNotDelivered(code: Self.shortCode(error)) }
      // The reads above are slow; another control can take the point meanwhile (primitive review of 0a262acf).
      try landed()
      if self.nativePlayer == nil { pressState = Self.liveState(entry.handle, in: t) }
      guard pressState != nil else { throw LiveNotDelivered(code: "target_changed") }
    }
    // The scroller every wheel event must reach, fixed before the pointer moves (primitive review of c83f2a78: a
    // scroll at a button or a pixel reached a different list after the hover or the first wheel event).
    var wheelOwner: AXUIElement?
    // The owner's role when the scroll was aimed: it must still read so at every wheel event.
    var wheelOwnerRole = ""
    // The owner exactly as it read when the scroll was aimed, apart from its value (`ownerHolds`): role, subrole, whole
    // title, description and label, and an enabled state that read then must still read (primitive review of the
    // ab9f59fb candidate). A list renamed from "Conversation A" to "Conversation B" when the pointer moved or after the
    // first wheel event took the rest (primitive review of the 011479e5 candidate).
    var wheelOwnerExact: LiveExact?
    // The scroll area a named list, table or outline sat in when the view read it (`bindArea`, `areaHolds`). nil only
    // for an owner that is itself a scroll area.
    var wheelArea: LiveArea<AXUIElement>?
    // The path from the pointer up to the owner when the scroll was aimed, each element with its role then.
    var wheelPath = [(AXUIElement, String)]()
    // The scroll area, axis and scroll bar a scroll's proof reads, fixed before the first sample (primitive review of
    // the 0a262acf candidate: each sample found its own area and bar, so a list moved to another area, or bars swapped,
    // read as movement).
    var scrollBar: ScrollBar?
    // Where the bound bar stood right before the first wheel event (nil: not read, so no proof).
    var wheelBase: Double?
    let scrollDirection: String? = {
      switch act {
      case .scroll(_, let direction, _), .scrollAt(_, let direction, _): return direction
      default: return nil
      }
    }()
    let containerScroll: Bool = {
      if case .scroll = act, let entry, Self.containerRoles.contains(entry.role) { return true }
      if case .scrollAt = act, let entry, Self.containerRoles.contains(entry.role) { return true }
      return false
    }()
    // The one guard for delivery and proof: the owner reads as it was bound, and so does the area it sits in.
    func wheelBound() -> Bool {
      guard let owner = wheelOwner, Self.ownerHolds(wheelOwnerExact, now: Self.liveRead(owner, in: t).exact) else { return false }
      guard let bound = wheelArea else { return wheelOwnerExact?.role == "AXScrollArea" }
      return Self.areaHolds(bound: bound, now: Self.areaAbove(owner, top: t.window, role: role, parent: parent,
        same: { CFEqual($0, $1) }), read: { Self.liveRead($0, in: t).exact }, same: { CFEqual($0, $1) })
    }
    // The bound bar's position, only while the owner and its area still read as they were bound (`ownedPosition`).
    func boundPosition() -> Double? {
      guard let bound = scrollBar else { return nil }
      return Self.ownedPosition(holds: wheelBound, read: { self.scrollPosition(bound) })
    }
    func aimWheel() throws {
      guard let owner = wheelOwner else { throw LiveNotDelivered(code: "scroll_owner_unknown") }
      if pixel != nil, !sent { try self.pixelsStill(view:view,point:point) }
      guard Self.wheelOwnerHolds(owner: owner, ownerRole: wheelOwnerRole, container: containerScroll, chain: wheelPath,
        hit: self.hitElement(point, pid: pid), role: role, parent: parent, same: { CFEqual($0, $1) }),
        wheelBound()
      else { throw LiveNotDelivered(code: "target_changed") }
    }
    do {
      let (sampled, after, strayFront) = try ActionCheck.run(targetPID: t.app.processIdentifier, background: false,
        validate: {
          try guardOpen(); try self.latch.check(id); try self.ax.verify(t)
          if let entry { guard Self.near(rect(entry.handle) ?? .zero, entry.frame) else { throw Refusal("moved") } }
        },
        focus: {
          try guardOpen()
          try Self.focusForAction(passive:exposed || documentReturn || conditionalDraft || nativeSubmit != nil
            || resultClick != nil || resultQuery != nil,holds:{
            if let pin = resultQuery { return self.queryHolds(pin,in:t) }
            if conditionalDraft {
              guard let edit = self.nativeEdit, edit.view == view,
                edit.scene.field.focused || (edit.scene.awaitsDraftFocus && edit.scene.binding?.state.canFocus(from:edit.kind) == true)
              else { return false }
              return self.ownsEditor(edit.scene,window:t,exempt:edit.exempt)
            }
            if let pin = resultClick { return self.resultHolds(pin,in:t) }
            if let submit = nativeSubmit {
              return self.searchHolds(submit.source,form:submit.form,in:t,exempt:submit.exempt)
            }
            if documentReturn {
              guard let edit = self.nativeEdit, edit.kind == "newline", edit.view == view else { return false }
              return self.ownsEditor(edit.scene,window:t,exempt:edit.exempt)
                && self.sameFocusedDocument(edit.scene,in:t)
            }
            guard let player = self.nativePlayer, player.exposed else { return false }
            return self.ownsPlayer(player.scene,window:t,exempt:player.exempt,pause:false)
          },focus:{
            let wasFront = NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier
            try self.ax.focus(t)
            // Coming to the front repaints the title bar; that must not count as the action's effect.
            if !wasFront { Thread.sleep(forTimeInterval: 0.15) }
          })
        },
        front: {
          let app = NSWorkspace.shared.frontmostApplication
          return (app?.processIdentifier, app?.localizedName ?? "")
        },
        prepare: {
          try guardOpen()
          if case .replace = act, let entry {
            // Read before `focusField` holds it to the approved field, so this is what was approved.
            destination = self.fieldKind(entry.handle).flatMap { $0.agrees(entry.exact) ? (entry.handle, $0) : nil }
            try verifyField(true)
            try self.focusField(entry.handle, approved: entry.exact, window: t, stillOpen: stillOpen,
              browserField:webField != nil, afterFocus:{ began in
                try awaitWebField(began) {
                  try Self.lastCheck(.foreground,stillOpen:stillOpen,targetInFront:{
                    NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier
                  })
                }
              },
              preparing: { beforeFocus in
                if let binding = webField {
                  guard let approved = entry.exact, let value = approved.value, replacementPin == nil
                  else { throw Refusal("field_changed") }
                  if beforeFocus {
                    try verifyField(true)
                    guard self.fieldHolds(entry.handle,approved,value:true) else { throw Refusal("field_changed") }
                  } else {
                    // The sole call after focusField's successful AX focus
                    // write. No later batch can rebase this pinned geometry.
                    guard let deadline = webSelectionDeadline else { throw Refusal("field_focus_changed") }
                    replacementPin = try self.ax.withDeadline(deadline - ProcessInfo.processInfo.systemUptime) {
                      try LiveWebField.pinReplacement(
                        .init(frame:binding.frame,selection:binding.selection),approved:value,
                        transferred:!CFEqual(binding.responder,binding.field), read:{
                          guard let fresh = checkedDocument(binding,beforeFocus:false), let bounds = rect(binding.field),
                            binding.holds(fresh,beforeFocus:false,pinned:bounds),
                            self.fieldHolds(binding.field,approved,value:true),
                            let current = LiveFocusedEdit.read(binding.field), current.value.utf16.elementsEqual(value)
                          else { return nil }
                          return .init(frame:bounds,selection:current.selection)
                        }, direct:{ self.fieldHit(binding,in:t,at:$0) == .field },check:{
                          try Self.lastCheck(.foreground,stillOpen:stillOpen,targetInFront:{
                            NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier })
                        },pause:{ Thread.sleep(forTimeInterval:0.02) },deadline:deadline)
                    }
                    guard webLanding == nil || webLanding == replacementPin else { throw Refusal("field_changed") }
                    if let pin = resultQuery {
                      guard let layout = replacementPin, self.queryHolds(pin,in:t,focusedFrame:layout.frame),
                        let live = LiveFocusedEdit.read(binding.field),
                        live.matches(String(decoding:value,as:UTF16.self),layout.selection)
                      else { throw Refusal("field_changed") }
                    }
                  }
                }
                // Focus and selection are already effects, including for a
                // generic field that never receives any subsequent keys.
                try Self.lastCheck(.foreground,stillOpen:stillOpen,targetInFront:{ t.app.isActive })
                if let deadline = webSelectionDeadline, ProcessInfo.processInfo.systemUptime >= deadline {
                  throw Refusal("field_focus_changed")
                }
                sent = true
              })
          }
          if case .typeText(let ref, _) = act {
            keyTarget = try self.prepareTyping(entry: ref == nil ? nil : entry, held: observed?.element, point: point, window: t, input: input, id: id,
              mode: delivery, stillOpen: stillOpen, goingOut: { try goingPress(delivery, at: point, aim: aimClick, hold: landed) })
          }
          if case .typeTextAt = act {
            keyTarget = try self.prepareTyping(entry: entry, held: nil, point: point, window: t, input: input, id: id, pixel:true,
              mode: delivery, stillOpen: stillOpen, goingOut: { try goingPress(delivery, at: point, aim: aimClick, hold: landed) })
          }
          switch act {
          case .scroll, .scrollAt:
            if act.at != nil && !containerScroll { throw LiveNotDelivered(code:"scroll_owner_unknown") }
            if containerScroll, let entry { wheelOwner = entry.handle }
            else {
              let hit = self.hitElement(point, pid: pid)
              wheelOwner = Self.scrollOwner(from: hit, roles: Self.wheelOwnerRoles, role: role, parent: parent)
              if let owner = wheelOwner {
                let chain = Self.wheelChain(from: hit, to: owner, parent: parent, same: { CFEqual($0, $1) })
                wheelPath = chain.map { ($0, role($0) ?? "") }
                // An editor already under the pointer, below the owner, scrolls itself and would take the wheel first;
                // every role on the way must read, since each must still read the same at every wheel event.
                // The text directly inside the owner is its document, which it scrolls.
                let inside = wheelPath.dropLast(), nested = inside.last?.1 == "AXTextArea" ? inside.dropLast() : inside
                guard !wheelPath.isEmpty, !wheelPath.contains(where: { $0.1.isEmpty }), !nested.contains(where: {
                  ["AXTextArea", "AXSecureTextField"].contains($0.1) }), inside.last?.1 != "AXSecureTextField"
                else { throw LiveNotDelivered(code: "scroll_owner_unknown") }
              }
            }
            guard let owner = wheelOwner else { throw LiveNotDelivered(code: "scroll_owner_unknown") }
            let ownerRead = Self.liveRead(owner, in: t)
            guard ownerRead.readable else { throw LiveNotDelivered(code: "scroll_owner_unknown") }
            guard ownerRead.exact.enabled != false else { throw LiveNotDelivered(code: "disabled") }
            // A named list is bound as it was approved, never as it reads after the look.
            if containerScroll { guard Self.ownerHolds(entry?.exact, now: ownerRead.exact) else { throw LiveNotDelivered(code: "target_changed") } }
            wheelOwnerRole = ownerRead.exact.role
            wheelOwnerExact = ownerRead.exact
            // A named list, table or outline: the area the view recorded it in, bound whether or not it has a bar the
            // proof can read, never the one it sits in after the look.
            if ownerRead.exact.role != "AXScrollArea" {
              guard containerScroll, let entry, entry.recognized == nil else { throw LiveNotDelivered(code: "scroll_owner_unknown") }
              wheelArea = try Self.bindArea(recorded: entry.area, owner: owner, top: t.window, role: role, parent: parent,
                read: { Self.liveRead($0, in: t).exact }, same: { CFEqual($0, $1) })
            }
            guard wheelBound() else { throw LiveNotDelivered(code: "target_changed") }
            if let direction = scrollDirection { scrollBar = self.scrollBar(owner, direction: direction) }
          default: break
          }
        },
        observe: {
          var view = self.thumbnailView(t, id: id)
          if let entry { view.targetState = Self.liveState(entry.handle, in: t) }
          if scrollBar != nil { view.targetScroll = boundPosition() }
          return view
        },
        act: {
          acting = true
          watch = AXChangeWatch(pid: t.app.processIdentifier)
          try guardOpen()
          switch act {
          case .document, .tab, .item, .reveal: throw LiveNotDelivered(code:"bad_proposal")
          case .click, .clickAt:
            do {
              try input.click(at: point, button: "left", count: 1, target: t, id: id, mode: delivery,
                keepPointer:exposed, keepFocus:nativeSubmit != nil || resultClick != nil, finalCheck:{
                  if resultClick != nil || nativeSubmit?.source.original != nil {
                    guard pointerPermit != nil, Input.idlePointer(point)
                    else { throw LiveNotDelivered(code:"target_changed") }
                    try finalRecipient()
                    return
                  }
                  if let submit = nativeSubmit {
                    guard self.searchHolds(submit.source,form:submit.form,in:t,exempt:submit.exempt),
                      Input.idlePointer(point) else { throw LiveNotDelivered(code:"search_changed") }
                    try Self.lastCheck(.foreground,stillOpen:{
                      try guardOpen()
                      try self.latch.check(id,epoch:submit.source.epoch)
                    },targetInFront:{ NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier })
                    try finalRecipient()
                    return
                  }
                  guard let player = self.nativePlayer, player.exposed else { throw LiveNotDelivered(code:"target_changed") }
                  try Self.lastCheck(.foreground,stillOpen:{
                    try guardOpen()
                    try self.latch.check(id,epoch:player.scene.epoch)
                  },targetInFront:{ NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier })
                  try finalRecipient()
                },willPress:{
                  // This runs after event creation and the preparatory move.
                  if delivery == .foreground {
                    guard Input.idlePointer(point),
                      NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier
                    else { throw LiveNotDelivered(code:"target_changed") }
                  }
                  try self.latch.check(id)
                  try guardOpen()
                  sent = true
                  markDispatch()
                },
                beforePost: { try goingPress(delivery, at: point, aim: aimClick, hold: landed) })
            } catch let e as Refusal where Self.beforePosting.contains(where: { e.code.hasPrefix($0) }) {
              throw LiveNotDelivered(code: Self.shortCode(e))
            }
          case .scroll(_, let direction, let steps), .scrollAt(_, let direction, let steps):
            // `Input.scroll` calls this before the pointer moves, then before each wheel event. The bound bar is read
            // once in the second call, after the move and its pause and before the first wheel event's last checks:
            // that is the scroll's only baseline (primitive review of 9c8bb0f3: a bar that moved on the pointer's move
            // alone, with every wheel event doing nothing, verified the scroll).
            var calls = 0
            let wheel = Self.wheel(steps: steps)
            do {
              try input.scroll(at: point, direction: direction, amount: wheel.turns, lines: wheel.lines, target: t, id: id, mode: delivery,
                willScroll: markDispatch, beforePost: {
                  calls += 1
                  if calls == 2, scrollBar != nil { wheelBase = boundPosition() }
                  try goingPress(delivery, at: point, aim: aimWheel, hold: aimWheel)
                })
            } catch let e as Refusal where Self.beforePosting.contains(where: { e.code.hasPrefix($0) }) {
              throw LiveNotDelivered(code: Self.shortCode(e))
            }
          case .replace(_, let text):
            guard let entry, let approved = entry.exact else { throw LiveNotDelivered(code: "stale") }
            if ownBox {
              try self.fillOwn(text, field: entry.handle, approved: approved, window: t, id: id, input: input,
                stillOpen: stillOpen, goingOut: { try goingOut(delivery) })
              break
            }
            try self.replace(text, field: entry.handle, approved: approved, window: t, id: id, input: input,
              guardOpen:guardOpen, webField:webField != nil, verifyField:{ try verifyField(false) },
              goingOut:{ try goingOut(delivery) })
          case .typeText(_, let text), .typeTextAt(_, let text):
            let typing = try self.typeText(text, into: keyTarget, named: entry,
              observed: observed?.element, observedState: observed?.state, window: t, id: id,
              input: input, mode: delivery, stillOpen: stillOpen, goingOut: goingOut)
            typedInto = typing.field
            if let field = typing.field, let kind = typing.kind { destination = (field, kind) }
          case .pressKey(let keys) where LiveSession.isReturn(keys):
            // A Return that names no field is bound like one that does, never looser (primitive review of c83f2a78).
            // Right after an edit it is that edit's Return: the same checks as `pressKeyIn`. Otherwise only into the
            // element that held focus when the screen was observed, still holding it, in this window, unprotected.
            let front: () -> Bool = {
              delivery == .background || NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier
            }
            switch edit {
            case .unproven(let acted) where acted >= view:
              // The act before it typed, clicked or pressed a key, and where that left the keyboard couldn't be proven: no
              // Return follows it (primitive review of 9b2760b5: it went into whatever field held focus next). Once the
              // screen was looked at again, it goes only into what that look says has the keyboard.
              throw LiveNotDelivered(code: "submit_unarmed")
            case .record(let edit):
              guard !documentReturn, edit.windowID == t.windowID else { throw LiveNotDelivered(code: "submit_unarmed") }
              try self.pressKey(keys, window: t, id: id, input: input, mode: delivery, finalCheck:stillOpen, goingOut: {
                try Self.returnMayGo(edit, value: { string(edit.field, kAXValueAttribute) },
                  selection: { selectedRange(edit.field).map { [$0.location, $0.length] } }, stillOpen: stillOpen,
                  focused: { focusedElement(t) }, frontmost: front, go: { try goingOut(delivery) }, same: { CFEqual($0, $1) },
                  protected: { self.protectedElement($0) }, inWindow: { self.belongs($0, to: t.window) },
                  kind: { self.fieldKind($0) })
              })
            case .unproven, nil:
              if documentReturn {
                guard delivery == .foreground, keys == "return" else { throw LiveNotDelivered(code:"bad_proposal") }
                try input.focusedReturn(target:t,id:id,verify:{
                  try stillOpen()
                  try verifyStandalone()
                  guard let edit = self.nativeEdit, edit.kind == "newline", edit.view == view,
                    let (now,_,_) = self.readEditor(t,kind:"newline",exempt:edit.exempt),
                    edit.scene.matches(now,same:Self.identical), self.ownsEditor(now,window:t,exempt:edit.exempt),
                    self.canReturn(now,in:t), self.sameFocusedDocument(now,in:t)
                  else { throw LiveNotDelivered(code:"field_focus_changed") }
                },recipient:{
                  guard let edit = self.nativeEdit, edit.kind == "newline", edit.view == view else { return false }
                  let app = AXUIElementCreateApplication(t.app.processIdentifier)
                  return same(element(app,kAXFocusedWindowAttribute),t.window)
                    && self.sameFocusedDocument(edit.scene,in:t)
                },commit:{ try goingOut(delivery) })
              } else {
                try self.pressKey(keys, window:t,id:id,input:input,mode:delivery,finalCheck:stillOpen,goingOut:{
                  try verifyStandalone()
                  try goingOut(delivery)
                })
              }
            }
          case .pressKey(let keys):
            // Any other key that names no field goes under the same binding as a plain Return: only into what held
            // focus when the screen was observed, still holding it in this window, unprotected and reading as it did
            // (primitive review of 0a262acf: a minus went to another field, a password field or an unknown focus).
            try self.pressKey(keys, window: t, id: id, input: input, mode: delivery, finalCheck:stillOpen, goingOut: {
              // Read before the check that holds it to what was observed, so this is what was approved.
              let kind = observed?.element.flatMap { self.fieldKind($0) }.flatMap { $0.agrees(observed?.state?.exact) ? $0 : nil }
              try verifyStandalone()
              if let field = observed?.element, let kind { destination = (field, kind) }
              try goingOut(delivery)
            })
          case .pressKeyIn(_, let keys):
            // Only into the field the previous act replaced: the same native element (a fresh view's ref is a new
            // name, never proof of identity), in the same window, still holding exactly the typed text, and itself
            // holding focus, unprotected, with the app in front. Checked last before the key.
            guard let entry else { throw LiveNotDelivered(code: "stale") }
            guard case .record(let edit) = edit, Self.sameEdit(edit, field: entry.handle, windowID: t.windowID, same: { CFEqual($0, $1) })
            else { throw LiveNotDelivered(code: "submit_unarmed") }
            // Exactly that element must hold focus now: no wait for it to come back, and nothing inside it (review
            // of e3d9064b: focus could leave and return during a 0.5 s wait while the draft changed underneath, and
            // a focused child could take the key). The text is read again last, right before the key's own checks.
            try self.pressKey(keys, window: t, id: id, input: input, mode: delivery, finalCheck:stillOpen, goingOut: {
              try Self.returnMayGo(edit, value: { string(edit.field, kAXValueAttribute) },
                selection: { selectedRange(edit.field).map { [$0.location, $0.length] } }, stillOpen: stillOpen,
                focused: { focusedElement(t) },
                frontmost: { delivery == .background || NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier },
                go: { try goingOut(delivery) }, same: { CFEqual($0, $1) },
                protected: { self.protectedElement($0) },
                inWindow: { self.belongs($0, to: t.window) }, kind: { self.fieldKind($0) })
            })
          }
        },
        // A preflight must neither stamp a future event nor erase evidence of a preparatory click.
        dispatch: {
          try Self.lastCheck(delivery, stillOpen: stillOpen,
            targetInFront: { NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier })
          return ProcessInfo.processInfo.systemUptime
        },
        dispatched: { dispatchedAt },
        wait: { seconds in if let watch { watch.wait(seconds) } else { Thread.sleep(forTimeInterval: seconds) } },
        now: { ProcessInfo.processInfo.systemUptime },
        // Stream-backed reference and after-samples when the bound stream is delivering; otherwise
        // (nil) the one-shot behaviour is unchanged.
        envelope: captureStarted ? { self.capture?.envelopeSnapshot() } : nil,
        streamAfter: captureStarted ? { time in self.capture?.latestFrame(after: time) } : nil,
        settled: expected.map { text in { ActionCheck.typedExactly($0, $1, typed: text) } })
      // A click's effect is judged from the control as it read at mouse-down (`pressState`), never from before the
      // pointer moved and hovered (primitive review of the ab9f59fb candidate). No mouse-down read, no baseline.
      var before = sampled
      if Self.effectKind(act) == .click { before.targetState = pressState }
      if Self.effectKind(act) == .scroll { before.targetScroll = wheelBase }
      // Only the act's own effect verifies it; an unrelated change or another app in front never does.
      let verdict = ActionCheck.confirmed(Self.effectKind(act), before: before, after: after, strayFront: strayFront,
        typed: expected)
      if let player = nativePlayer {
        lastEdit = .unproven(view)
        guard case .click = act, verdict == true, sent, dispatchedAt != nil, strayFront == nil,
          before.windowID == t.windowID, after.windowID == t.windowID,
          before.frontPID == pid, after.frontPID == pid,
          player.pause ? player.scene.position > player.start : player.scene.position == player.start,
          player.scene.confirmed(pause:player.pause,open:{ (try? stillOpen()) != nil },
            opposite:{ self.readPlayer(t,exempt:player.exempt,pause:!player.pause)?.0 }) else { return nil }
        try stillOpen()
        return true
      }
      if let edit = nativeEdit, let binding = edit.scene.binding {
        // A conditional draft cannot become the destination of a later
        // Return. Verify the full result on the same live recipient.
        lastEdit = .unproven(view)
        guard verdict == true, sent, strayFront == nil, case .replace(_,let text) = act,
          before.windowID == t.windowID, after.windowID == t.windowID,
          before.frontPID == pid, after.frontPID == pid,
          let field = focusedElement(t), CFEqual(field,edit.scene.field.handle),
          ownsEditor(edit.scene,window:t,exempt:edit.exempt),
          let result = LiveFocusedEdit.read(field,binding:binding),
          result.matches(text,NSRange(location:text.utf16.count,length:0)) else { return nil }
        try stillOpen()
        return true
      }
      if let edit = nativeEdit, edit.kind == "selection" {
        lastEdit = .unproven(view)
        guard verdict == true, case .typeText(nil,let text) = act, let old = edit.scene.field.value,
          let doc = edit.scene.document, let field = focusedElement(t), CFEqual(field,edit.scene.field.handle),
          LiveEditDocument.read(field,window:t.window,operation:"selection") == doc,
          let state = LiveFocusedEdit.read(field),
          LiveEditDocument.replaced(old,range:edit.scene.selection,with:text,after:state) else { return nil }
        try stillOpen()
        return true
      }
      if let edit = nativeEdit, edit.kind == "newline" {
        lastEdit = .unproven(view)
        guard verdict == true, let old = edit.scene.field.value,
          let doc = edit.scene.document, let field = focusedElement(t), CFEqual(field,edit.scene.field.handle),
          LiveEditDocument.read(field,window:t.window,operation:"newline") == doc,
          let state = LiveFocusedEdit.read(field),
          LiveEditDocument.newlineMatches(old,selection:edit.scene.selection,after:state) else { return nil }
        try stillOpen()
        return true
      }
      if case .replace(_, let text) = act, let entry {
        // The replacement settled with the caret right after the text (`ApexDriver.replace`).
        lastEdit = record(entry.handle, was: destination, windowID: t.windowID, text: text, selection: [text.utf16.count, 0], view: view)
        if verdict == true, sent, strayFront == nil, let web, let form = web.form, let webField,
          web.view == view, form.field.handle == entry.handle, webField.field == entry.handle,
          let geometry = table.geometry, geometry.crop == nil, let stamp = captureFrame,
          let current = pageInfo(t).1, current.matches(web.document),
          form.stillOwned(in:current.area) {
          var transition: SearchTransition?
          if let pin = resultQuery {
            guard priorQueryConsumed, pin.stamp.sameStream(as:stamp), let layout = replacementPin,
              let committed = editedResults(pin,in:t,query:text,frame:layout.frame,document:current) else { return nil }
            try checkDelivery(true)
            try latch.check(id,epoch:pin.epoch)
            transition = committed
          }
          searchSource = SearchSource(document:current,form:form,geometry:geometry,stamp:resultQuery?.stamp ?? stamp,
            window:t.window,windowID:t.windowID,query:text,epoch:resultQuery?.epoch ?? latch.state().0,
            original:transition)
        }
        if resultQuery != nil && searchSource?.original == nil { return nil }
      } else if LiveSession.armable(act) || act.isTyping {
        // Typing or a key: a Return right after it goes only into the field this act was verified in, in the bound
        // window, while it still holds exactly the text the verifying sample saw there. That text is the sample's own,
        // never read again (primitive review of the 9b2760b5 candidate: a draft that replaced it a moment later was
        // recorded instead), and it is exactly the expected edit: the typed text, or the one character a key types.
        // A key whose edit can't be predicted (Backspace, Tab, a combo) proves no destination (primitive review of
        // 0a262acf), so no Return follows it.
        let field = typedInto ?? focusedElement(t)
        if verdict == true, let expected, ActionCheck.typedExactly(before, after, typed: expected),
          after.windowID == t.windowID, let text = after.focusedText, let field,
          Int(bitPattern: UInt(CFHash(field))) == after.focusedElement, self.belongs(field, to: t.window) {
          lastEdit = record(field, was: destination, windowID: t.windowID, text: text, selection: after.selection, view: view)
        } else {
          lastEdit = .unproven(view)
        }
      } else if Self.effectKind(act) == .click {
        // A click is never a Return's destination (primitive review of 9c8bb0f3). Its proof is a change in the clicked
        // control's own attributes, and a field whose label, role or state changed is not known to be the field that
        // was approved: the one proof that the click worked is the one that it is unsafe to submit into.
        lastEdit = .unproven(view)
        // Never issue another click to test an uncertain result. The
        // delivered act owns this proof, which expires before the reply.
        if let proof {
          guard sent, dispatchedAt != nil, strayFront == nil, let webStamp, t.launch != nil,
            before.windowID == t.windowID, after.windowID == t.windowID,
            before.frontPID == pid, after.frontPID == pid else { return nil }
          func stillOwned() -> Bool {
            do { try checkDelivery(true); try self.latch.check(id,epoch:pointerEpoch) } catch { return false }
            return webStamp.sameStream(as:self.captureFrame) && t.app.isActive && !t.app.isTerminated
              && t.app.launchDate == t.launch && NSWorkspace.shared.frontmostApplication?.processIdentifier == pid
              && windowNumber(t.window) == t.windowID && self.windowState(t.windowID).onScreen
              && same(element(AXUIElementCreateApplication(pid),kAXFocusedWindowAttribute),t.window)
          }
          var settledSample: LiveWebProof.Sample?
          let outcome = LiveWebProof.confirm(open:stillOwned,read:{
            settledSample = self.webSample(t,proof:proof)
            return settledSample
          })
          try checkDelivery(true)
          try self.latch.check(id,epoch:pointerEpoch)
          guard webStamp.sameStream(as:captureFrame) else { return nil }
          if let submit = nativeSubmit, let source = submit.source.original?.source.tab {
            guard outcome == .results, let sample = settledSample, sample.outcome == .results,
              sample.window == t.windowID, sample.stamp.sameStream(as:webStamp),
              let chrome = selectedTab(t,document:sample.document), source.loadedSameTab(chrome),
              let current = pageInfo(t,strictSurface:true).1, sample.document.matches(current),
              let receipt = LiveHomeSubmission(view:view,proof:proof,value:submit.source.query,
                results:current.page,now:ProcessInfo.processInfo.systemUptime), stillOwned() else { return nil }
            submittedResults = SubmittedResults(proof:receipt,sample:sample,tab:chrome,epoch:pointerEpoch,target:t)
          }
          if outcome == .title { matchedTitle = (id,view) }
          if let pin = resultClick {
            guard outcome == .address, let title = proof.title,
              let expected = pin.results.media(at:pin.position)?.duration,
              let destination = pageInfo(t,strictSurface:true).1,
              proof.result(destination.page,heading:nil,query:nil) == .address else { return nil }
            let confirmed = Player.confirmPlayback(expected:expected,open:stillOwned,read:{
              guard let page = self.pageInfo(t,strictSurface:true).1, destination.matches(page),
                rect(t.window) == pin.frame, let focus = self.focusedElement(t), !self.protectedElement(focus)
              else { return nil }
              let read = self.projector.read(window:t.window,windowID:t.windowID,frame:t.frame,
                checkImage:true,requireWebArea:true)
              guard read.ax.frame == t.frame,
                let (player,_) = Player.read(read,document:page,window:t.window,focus:focus,epoch:pin.epoch,pause:true),
                LiveWebView.visibleHeading(title,in:page,window:t.window,nodes:read.nodes) != nil,
                let fresh = self.pageInfo(t,strictSurface:true).1, destination.matches(fresh),
                same(self.focusedElement(t),focus) else { return nil }
              return player
            })
            try checkDelivery(true)
            try self.latch.check(id,epoch:pin.epoch)
            if let submission = pin.submission {
              guard confirmed, let chrome = selectedTab(t,document:destination), submission.tab.loadedSameTab(chrome),
                let current = pageInfo(t,strictSurface:true).1, destination.matches(current) else { return nil }
            }
            return confirmed && stillOwned() ? true : nil
          }
          return proof.verdict(verdict,outcome:outcome)
        }
      }
      return verdict
    } catch {
      if LiveSession.armable(act) || act.isTyping || Self.effectKind(act) == .click { lastEdit = .unproven(view) }
      // Passive preparation never raises a window or writes input before
      // the dedicated commit callback. A refusal there spent no effect.
      throw Self.settled(error, sent:sent, acting:acting, passive:exposed || documentReturn || conditionalDraft || nativeSubmit != nil || resultClick != nil)
    }
  }

  /// The scroll area a scroll's proof reads, its axis and that axis's scroll bar, bound once before the first sample.
  struct ScrollBar {
    let owner: AXUIElement
    let area: AXUIElement
    let attribute: String
    let bar: AXUIElement
    let forward: Bool
  }

  /// The scroll area at or above `owner` and its scroll bar on the axis of `direction`, or nil if there is none: the
  /// scroll is then not checked.
  private func scrollBar(_ owner: AXUIElement, direction: String) -> ScrollBar? {
    guard let area = Self.scrollOwner(from: owner, roles: Self.wheelOwnerRoles, role: { string($0, kAXRoleAttribute) },
      parent: { element($0, kAXParentAttribute) }) else { return nil }
    let attribute = direction == "up" || direction == "down" ? kAXVerticalScrollBarAttribute : kAXHorizontalScrollBarAttribute
    guard let bar = element(area, attribute) else { return nil }
    return ScrollBar(owner: owner, area: area, attribute: attribute, bar: bar, forward: direction == "down" || direction == "right")
  }

  /// Where the bound scroll bar stands, signed so that the scroll's direction is larger. Only while the owner still sits
  /// in the same area and that area's bar on the same axis is still the same bar; anything else reads nil (no proof).
  private func scrollPosition(_ b: ScrollBar) -> Double? {
    guard let area = Self.scrollOwner(from: b.owner, roles: Self.wheelOwnerRoles, role: { string($0, kAXRoleAttribute) },
      parent: { element($0, kAXParentAttribute) }), CFEqual(area, b.area),
      let bar = element(area, b.attribute), CFEqual(bar, b.bar),
      let value = (attr(bar, kAXValueAttribute) as? NSNumber)?.doubleValue, value.isFinite else { return nil }
    return b.forward ? value : -value
  }

  /// What an error thrown while delivering means for the receipt. Once a click, wheel event, key or text write may
  /// have gone out (`sent`), whatever threw is uncertain: Stop between two batches of keys is not "nothing sent"
  /// (review of 5a770b59). Before that: before the act phase, a clean refusal; inside it, only the cases the caller
  /// already proved come before posting (`LiveNotDelivered`) stay refusals.
  static func settled(_ error: Error, sent: Bool, acting: Bool, passive: Bool = false) -> Error {
    if let e = error as? LiveNotDelivered { return sent ? Refusal("\(e.code); delivery_uncertain") : e }
    return (acting && !passive) || sent ? error : LiveNotDelivered(code: shortCode(error))
  }

  static func focusForAction(passive: Bool, holds: () -> Bool, focus: () throws -> Void) throws {
    if passive {
      guard holds() else { throw LiveNotDelivered(code:"target_changed") }
    } else { try focus() }
  }

  /// `goingOut`'s check, the last before input can reach the app: nothing has stopped (`stillOpen`: Stop, a takeover
  /// or the latch) and, sending in the foreground, the target is still in front. `stillOpen` runs again after the
  /// front read (review of 86083a27), so a Stop landing during that read still stops the input.
  static func lastCheck(_ mode: DeliveryMode, stillOpen: () throws -> Void, targetInFront: () -> Bool) throws {
    try stillOpen()
    if mode == .foreground, !targetInFront() { throw LiveNotDelivered(code: "target_changed") }
    try stillOpen()
  }

  /// Typed text and plain keys are posted to the whole system. A panel of another app can take the keyboard while the
  /// bound app stays in front, and they would go there. `owner` is the process macOS names for the keyboard, which is
  /// the one that owns the focused element: for a web page or a system panel in the app's own window that can be a
  /// helper, and then the app's own focused element is in the same process. When macOS names nobody, the key goes to
  /// the bound app itself, which no other app can take it from. nil: another app has the keyboard.
  static func keyRoute(_ app: pid_t, owner: pid_t?, focused: () -> pid_t?) -> Input.KeyRoute? {
    guard let owner, owner > 0 else { return .app }
    return owner == app || focused() == owner ? .system : nil
  }

  private func keyRoute(_ t: WindowTarget) throws -> Input.KeyRoute {
    guard let route = Self.keyRoute(t.app.processIdentifier, owner: element(ax.system, kAXFocusedApplicationAttribute).map(pid),
      focused: { focusedElement(t).map(pid) }) else { throw Refusal("field_focus_changed") }
    return route
  }

  private func hasKeyboard(_ t: WindowTarget) -> Bool { (try? keyRoute(t)) != nil }

  static func finalRecipient(_ permit: LiveNativePointer.Permit, id: String, latch: Latch, epoch: UInt64,
    open: () throws -> Void, front: () -> Bool, source: () -> Bool = { true },
    idle: () -> Bool = { true }) throws {
    try latch.check(id,epoch:epoch)
    guard permit.holds() else { throw LiveNotDelivered(code:"window_covered") }
    // The routing query may block. The focused window and selected
    // rows can change even while the foreground PID stays the same.
    try latch.check(id,epoch:epoch)
    guard source(), idle() else { throw LiveNotDelivered(code:"target_changed") }
    try lastCheck(.foreground,stillOpen:{ try open(); try latch.check(id,epoch:epoch) },targetInFront:front)
    guard permit.onTime() else { throw LiveNotDelivered(code:"window_covered") }
    try open()
    try latch.check(id,epoch:epoch)
  }

  // MARK: type_text / press_key

  /// A named target gets keyboard focus first: AXFocused, else one click on the revalidated point (`goingOut` is the
  /// last check before that click, and marks it sent). A word read off the frame is only a place to click: it never
  /// takes AXFocused (its backing element may be a whole page). After a click, the field it went into must hold
  /// focus — the named element itself or something in it, or an editable element of the bound window that holds
  /// the clicked point — or nothing is typed. A field elsewhere that merely kept focus (the address bar) never gets
  /// the text. Returns where the keys must land, which `typeText` checks again before every key. Nothing here types.
  private func prepareTyping(entry: LiveEntry<AXUIElement>?, held: AXUIElement?, point: CGPoint, window t: WindowTarget, input: Input,
    id: String, pixel: Bool = false, mode: DeliveryMode, stillOpen: () throws -> Void, goingOut: () throws -> Void) throws -> KeyTarget<AXUIElement>? {
    guard let entry else { return nil }
    guard let role = string(entry.handle, kAXRoleAttribute), let subrole = LiveProjector.readSubrole(entry.handle),
      !Policy.protectedRole(role, subrole) else { throw Refusal("protected_field") }
    // An editable destination is proven before anything is focused or clicked (primitive review of 0a262acf: typing
    // aimed at a button or a link clicked it first). A named element must itself take text; a word or a pixel must sit
    // in something that does, with no other control (a button, a link) between it and that field.
    guard Self.typingSpot(entry.handle, named: entry.recognized == nil, role: { string($0, kAXRoleAttribute) },
      parent: { element($0, kAXParentAttribute) }, editable: { self.editable($0) })
    else { throw Refusal("not_a_text_field") }
    if entry.recognized == nil && !pixel {
      // It had the keyboard when it was chosen and still has: go on at its cursor, held to all the look showed. Focusing a
      // field again can select everything in it, and typing would replace that.
      if let held, CFEqual(held, entry.handle), let focused = focusedElement(t), CFEqual(focused, held) { return nil }
      var settable: DarwinBoolean = false
      if AXUIElementIsAttributeSettable(entry.handle, kAXFocusedAttribute as CFString, &settable) == .success, settable.boolValue,
        AXUIElementSetAttributeValue(entry.handle, kAXFocusedAttribute as CFString, kCFBooleanTrue) == .success {
        if !Self.startsOver(role: role, subrole: subrole, label: String(decoding: entry.exact?.label ?? [], as: UTF16.self)) {
          try Self.keepText(stillOpen: stillOpen, selected: {
            guard let focused = self.focusedElement(t), self.within(focused, entry.handle) else { return nil }
            return .some(selectedRange(focused)?.length)
          }, toEnd: {
            guard let focused = self.focusedElement(t), self.within(focused, entry.handle), let range = selectedRange(focused) else { return false }
            var end = CFRange(location: string(focused, kAXValueAttribute)?.utf16.count ?? range.location + range.length, length: 0)
            guard let place = AXValueCreate(.cfRange, &end) else { return false }
            return AXUIElementSetAttributeValue(focused, kAXSelectedTextRangeAttribute as CFString, place) == .success
          })
        }
        return .named(entry.handle)
      }
    }
    try input.click(at: point, button: "left", count: 1, target: t, id: id, mode: mode, beforePost: goingOut)
    Thread.sleep(forTimeInterval: 0.1)
    guard let focused = focusedElement(t) else { throw Refusal("not_a_text_field") }
    if pixel {
      guard CFEqual(focused,entry.handle), Self.clickedInto(point,focused:rect(focused),
        editable:editable(focused),inWindow:belongs(focused,to:t.window)) else { throw Refusal("not_a_text_field") }
      return .field(focused)
    }
    // The field that took focus is the one aimed at (primitive review of 9b2760b5: another field took the click).
    // A named element: focus is it or inside it. A word: an editable field of this window holding the
    // point, that is the element under the point or contains it, or sits inside it.
    let onTarget = entry.recognized == nil ? within(focused, entry.handle)
      : (within(focused, entry.handle) || within(entry.handle, focused))
        && Self.clickedInto(point, focused: rect(focused), editable: editable(focused), inWindow: belongs(focused, to: t.window))
    guard onTarget else { throw Refusal("not_a_text_field") }
    return .field(focused)
  }

  /// A box that just took the keyboard can have everything in it selected, and typing would replace that. So its cursor
  /// goes to the end first, before anything is compared with how the box read. `selected` is nil until the keyboard is
  /// there, then how much is selected, nil if the box doesn't say. When the cursor can't be moved, nothing is typed.
  static func keepText(stillOpen: () throws -> Void, selected: () -> Int??, toEnd: () -> Bool,
    now: () -> Double = { ProcessInfo.processInfo.systemUptime }, sleep: (Double) -> Void = { Thread.sleep(forTimeInterval: $0) }) throws {
    let deadline = now() + 0.5
    var moved = false
    while true {
      try stillOpen()
      if let there = selected() {
        guard let length = there, length > 0 else { return }
        if !moved {
          guard toEnd() else { throw LiveNotDelivered(code: "selection_failed") }
          moved = true
        }
      }
      guard now() < deadline else {
        // The keyboard never got there: `awaitKeys` says so before the first key.
        if moved { throw LiveNotDelivered(code: "selection_unverified") }
        return
      }
      sleep(0.02)
    }
  }

  /// A search box or a browser's address bar starts over when someone goes into it, so what it held is meant to go.
  static func startsOver(role: String, subrole: String, label: String) -> Bool {
    role == "AXSearchField" || ["AXSearchField", "AXURLField"].contains(subrole) || label.lowercased() == "address and search bar"
  }

  /// Where typing may be aimed. A named element (`named`) must itself be editable. A word read off the frame or a
  /// pixel is backed by whatever is under it: walking up from there, an editable element must come before any other
  /// control, and every role on the way must be readable.
  static func typingSpot<E>(_ e: E, named: Bool, role: (E) -> String?, parent: (E) -> E?, editable: (E) -> Bool) -> Bool {
    if named { return editable(e) }
    var current: E? = e
    for _ in 0..<16 {
      guard let node = current, let r = role(node), !r.isEmpty else { return false }
      if editable(node) { return true }
      if LiveObservationBuilder.actionableRoles.contains(r) || r == "AXSecureTextField" { return false }
      current = parent(node)
    }
    return false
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

  /// What a Return right after an act may rely on: the field that act changed and what it left there, or nothing
  /// proven (a Return refuses).
  enum PriorEdit<Element> {
    case record(SubmitRecord<Element>)
    /// An act on this view whose result couldn't be proven.
    case unproven(UInt64)
  }

  /// A verified replacement the Host's Return may follow (`pressKeyIn`).
  /// `kind` is what the field was when the edit was proven: a Return goes only while it still is (primitive review of
  /// the 0a262acf candidate: the same element, window and text, now a button or disabled, still took the Return).
  /// `selection` is the caret the edit was proven with: a Return goes only while it is still there (primitive review of
  /// the ab9f59fb candidate: a select-all after the edit still took the Return).
  struct SubmitRecord<Element> {
    let field: Element
    let windowID: CGWindowID
    let text: String
    let kind: FieldKind
    let selection: [Int]
  }

  /// A field's role, subrole, enabled state (nil when it can't be read) and whether it takes text.
  /// `title` and `description` whole: a relabelled field is not known to be the same destination (primitive review of
  /// the ab9f59fb candidate: "To Amber" became "To Blue" after the edit and the Return still went).
  struct FieldKind: Equatable {
    let role: String
    let subrole: String
    let enabled: Bool?
    let editable: Bool
    var title: String? = nil
    var description: String? = nil
    var fallbackLabel: [UInt16] = []
    /// A Return may rely on it: it takes text and isn't disabled.
    var takesReturn: Bool { editable && enabled != false && !role.isEmpty }
    /// It reads as `approved` did when the screen was observed: role, subrole, whole title and description, and the
    /// enabled state as read. A baseline read after approval is never one of its own (primitive review of the 011479e5
    /// candidate: the description changed after the look and before the act, and that new one became the baseline).
    func agrees(_ approved: LiveExact?) -> Bool {
      guard let approved, approved.subroleReadable else { return false }
      return role == approved.role && subrole == approved.subrole && enabled == approved.enabled
        && title.map { Array($0.utf16) } == approved.title && description.map { Array($0.utf16) } == approved.description
        && (title?.isEmpty == false || description?.isEmpty == false || fallbackLabel == approved.label)
    }
  }

  /// `e`'s kind now, or nil if its role can't be read.
  private func fieldKind(_ e: AXUIElement) -> FieldKind? {
    guard let role = string(e, kAXRoleAttribute), !role.isEmpty else { return nil }
    guard let subrole = LiveProjector.readSubrole(e), !Policy.protectedRole(role, subrole) else { return nil }
    let title = string(e,kAXTitleAttribute), description = string(e,kAXDescriptionAttribute)
    let label = LiveProjector.label(role:role,subrole:subrole,title:title,description:description) {
      string(e,kAXPlaceholderValueAttribute)
    }
    return FieldKind(role:role, subrole:subrole, enabled:attr(e,kAXEnabledAttribute) as? Bool,
      editable:editable(e), title:title, description:description, fallbackLabel:Array(label.utf16))
  }

  /// A record of a proven edit in `e`, or `.unproven` when the caret the edit left is unknown, or `e` is not exactly the
  /// field the act went into reading exactly as it did before (`was`, `Self.keptKind`).
  private func record(_ e: AXUIElement, was: (element: AXUIElement, kind: FieldKind)?, windowID: CGWindowID, text: String,
    selection: [Int]?, view: UInt64) -> PriorEdit<AXUIElement> {
    guard let was, CFEqual(was.element, e), let kind = Self.keptKind(was.kind, now: fieldKind(e)),
      let selection, selection.count == 2 else { return .unproven(view) }
    return .record(SubmitRecord(field: e, windowID: windowID, text: text, kind: kind, selection: selection))
  }

  /// The baseline a Return may rely on: the field's kind from before the act (`before`), and only while it reads the
  /// same now: role, subrole, whole title and description, enabled state as read, still taking text. A field
  /// relabelled, retitled or changed during the act never becomes the baseline (primitive review of 9c8bb0f3).
  static func keptKind(_ before: FieldKind, now: FieldKind?) -> FieldKind? {
    guard before.takesReturn, let now, now == before else { return nil }
    return before
  }

  /// The Return's field is the one just edited: the same native element in the same window.
  static func sameEdit<E>(_ edit: SubmitRecord<E>, field: E, windowID: CGWindowID, same: (E, E) -> Bool) -> Bool {
    edit.windowID == windowID && same(edit.field, field)
  }

  /// Right before the Host's Return (`pressKeyIn`): the edited element itself holds focus now (not something inside
  /// it, and no waiting for focus to come back), unprotected, its app in front, nothing stopped; then it still holds
  /// exactly the typed text; then focus is read again (still that element, unprotected); and `go` (the key's own
  /// final check: Stop, takeover, app in front) runs last.
  /// The field must also still sit in the bound window (`inWindow`, primitive review of the 9b2760b5 candidate: the
  /// app's focused window can be another one of its windows).
  /// It must still be the kind of field it was when the edit was proven (`kind`: role, subrole, enabled, taking text).
  /// The caret must still be where the edit left it (`selection`).
  static func returnMayGo<E>(_ edit: SubmitRecord<E>, value: () -> String?, selection: () -> [Int]?,
    stillOpen: () throws -> Void, focused: () -> E?, frontmost: () -> Bool, go: () throws -> Void, same: (E, E) -> Bool,
    protected: (E) -> Bool, inWindow: (E) -> Bool, kind: (E) -> FieldKind?) throws {
    _ = try awaitKeys(.field(edit.field), wait: 0, stillOpen: stillOpen, focused: focused, frontmost: frontmost,
      go: { _ in
        guard stillTyped(value(), edit.text), selection() == edit.selection else {
          throw LiveNotDelivered(code: "field_value_changed")
        }
        // The value read can take up to 100 ms, and focus can move inside the app meanwhile (to a password field,
        // say) while the old element still answers with the typed text (review of ca416569). Focus is read again
        // after it: the same element, unprotected, and the same element once more after the role reads. Separate
        // AX calls can't be atomic; this narrows the gap to the key's own last check.
        guard let now = focused(), same(now, edit.field), !protected(now), inWindow(now) else {
          throw LiveNotDelivered(code: "field_focus_changed")
        }
        guard edit.kind.takesReturn, kind(now) == edit.kind else { throw LiveNotDelivered(code: "field_changed") }
        guard let again = focused(), same(again, edit.field) else { throw LiveNotDelivered(code: "field_focus_changed") }
        try go()
      }, same: same, within: { _, _ in false }, protected: protected, now: { 0 }, sleep: { _ in })
  }

  /// The edited field still holds exactly the typed text, compared UTF-16 unit by unit (as `ApexDriver.State.matches`).
  static func stillTyped(_ value: String?, _ typed: String) -> Bool {
    guard let value else { return false }
    return value.utf16.elementsEqual(typed.utf16)
  }

  /// Where a type_text's keys must land, fixed before the first key (review of a40dba3c).
  enum KeyTarget<Element> {
    /// The named element took AXFocused: focus on it or anything inside it. The first key pins the exact element.
    case named(Element)
    /// This element exactly: the field a click put focus in, or with no field named, the one that held focus when
    /// the screen was observed.
    case field(Element)

    /// The element the keys were checked against; nil until a named element's focus is seen.
    var element: Element? {
      switch self {
      case .named: return nil
      case .field(let e): return e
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
    }
  }

  /// Right before a batch of keys: `keysMayGo`, waiting up to `wait` seconds for focus to land with no key going out
  /// meanwhile. Stop, a takeover or the latch (`stillOpen`) end the wait on the next pass. Focus is read before the
  /// front app, and `go` — the last check before the key, which marks it sent — runs after both, since each read can
  /// take a busy app's whole AX timeout (review of 5a770b59): what the reads approved is used only if nothing stopped
  /// and no other app came forward in the meantime. Throws `field_focus_changed` if focus never comes right.
  static func awaitKeys<E>(_ target: KeyTarget<E>, wait: Double, stillOpen: () throws -> Void, focused: () -> E?,
    frontmost: () -> Bool, go: (E) throws -> Void, same: (E, E) -> Bool, within: (E, E) -> Bool, protected: (E) -> Bool,
    now: () -> Double, sleep: (Double) -> Void) throws -> KeyTarget<E> {
    let deadline = now() + wait
    while true {
      try stillOpen()
      let focus = focused()
      // Focus is read again after keysMayGo's role and front reads and must not have moved (primitive review of the
      // 9b2760b5 candidate: it moved to a password field during them and the batch went there). Unknown focus never
      // takes keys.
      if let next = keysMayGo(to: target, focused: focus, frontmost: frontmost(), same: same, within: within,
        protected: protected), let first = focus, let again = focused(), same(again, first) {
        try go(first)
        return next
      }
      guard now() < deadline else { throw LiveNotDelivered(code: "field_focus_changed") }
      sleep(0.05)
    }
  }

  /// `awaitKeys` against the live app. Before the first key it allows 0.5 s, since a named element's AXFocused can
  /// land a moment later (Chromium moves focus asynchronously); later, 0.2 s for a busy app's slow answer.
  /// Every batch: the focused element must take text (primitive review of 0a262acf: keys went on into a button that
  /// held focus). `batch` runs before every batch (`first` for the first), on the element focus was pinned to, after
  /// the focus reads and before the key's last check: what was approved before the first, what the batches so far
  /// left there before the others (primitive review of the ab9f59fb candidate). Its reads are slow, so focus is read
  /// once more after it and must still be that element, taking text and unprotected (primitive review of the 0a262acf
  /// candidate: focus moved to a password field during the drift's selection read and the first batch followed it).
  private func checkKeys(_ target: KeyTarget<AXUIElement>, window t: WindowTarget, mode: DeliveryMode, first: Bool,
    batch: (AXUIElement, Bool) throws -> Void = { _, _ in },
    finalRead: (AXUIElement) throws -> Void = { _ in },
    stillOpen: () throws -> Void, goingOut: (DeliveryMode) throws -> Void) throws -> KeyTarget<AXUIElement> {
    let refuses: (AXUIElement) -> Bool = { !self.editable($0) }
    return try Self.awaitKeys(target, wait: first ? 0.5 : 0.2, stillOpen: stillOpen, focused: { focusedElement(t) },
      frontmost: { mode == .background || NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier },
      go: { pinned in
        try batch(pinned, first)
        try Self.pinnedAfter(pinned, hasKeyboard: { mode == .background || self.hasKeyboard(t) },
          focused: { self.focusedElement(t) }, same: { CFEqual($0, $1) }, refuses: refuses)
        try finalRead(pinned)
        try goingOut(mode)
      }, same: { CFEqual($0, $1) }, within: within, protected: refuses,
      now: { ProcessInfo.processInfo.systemUptime }, sleep: { Thread.sleep(forTimeInterval: $0) })
  }

  /// After slow reads, before keys: the app still has the keyboard, focus is still exactly `pinned`, which still takes
  /// text and isn't protected, and focus is read once more after those role reads.
  static func pinnedAfter<E>(_ pinned: E, hasKeyboard: () -> Bool, focused: () -> E?, same: (E, E) -> Bool,
    refuses: (E) -> Bool) throws {
    guard hasKeyboard(), let now = focused(), same(now, pinned), !refuses(now), let again = focused(), same(again, pinned)
    else { throw LiveNotDelivered(code: "field_focus_changed") }
  }

  /// After a click on a word read off the frame: focus went into the field under the click. The focused element
  /// is editable, in the bound window, and holds the clicked point (2 pt of slack for its border).
  static func clickedInto(_ point: CGPoint, focused frame: CGRect?, editable: Bool, inWindow: Bool) -> Bool {
    guard editable, inWindow, let frame else { return false }
    return frame.insetBy(dx: -2, dy: -2).contains(point)
  }

  /// Keyboard input lands as text here: a text role, or an element that takes text at its caret.
  private func editable(_ e: AXUIElement) -> Bool {
    let role = string(e, kAXRoleAttribute) ?? ""
    guard let subrole = LiveProjector.readSubrole(e), !Policy.protectedRole(role, subrole) else { return false }
    return ActionCheck.textRoles.contains(role) || selectedTextSettable(e)
  }

  /// The element holding keyboard focus in the target app, if it can be read.
  private func focusedElement(_ t: WindowTarget) -> AXUIElement? {
    element(AXUIElementCreateApplication(t.app.processIdentifier), kAXFocusedUIElementAttribute)
  }

  /// UCU's own typing (Unicode key events to the target app; a newline is Return, a tab is Tab).
  /// Text is never replaced. Only if no event was posted and the keyboard route is unavailable does a
  /// text area take the text through AXSelectedText at the caret.
  /// With no field named, the keys go only into `observed`, the element that held focus when the screen was observed,
  /// and only while it sits in the bound window (primitive review of the 9b2760b5 candidate: focus moved to another
  /// field, or another window of the app, after approval and the keys followed it). Returns the element the keys
  /// were checked against.
  /// Before the first key, nothing may have changed the destination since it was approved (primitive review of
  /// 0a262acf: an empty editor gained another draft after approval, and the typing was appended to it). With no field
  /// named, the observed focus must still read as it did when observed (role, label, value, enabled, selection). A
  /// named element that itself holds focus must still read as approved.
  private func typeText(_ text: String, into prepared: KeyTarget<AXUIElement>?, named: LiveEntry<AXUIElement>?,
    observed: AXUIElement?, observedState: FocusState?,
    window t: WindowTarget, id: String, input: Input, mode: DeliveryMode, stillOpen: () throws -> Void,
    goingOut: (DeliveryMode) throws -> Void) throws -> (field: AXUIElement?, kind: FieldKind?) {
    let focused = focusedElement(t)
    if let focused, protectedElement(focused) { throw LiveNotDelivered(code: "protected_field") }
    var keys: KeyTarget<AXUIElement>
    if let prepared { keys = prepared } else {
      guard let observed else { throw LiveNotDelivered(code: "focus_unknown") }
      guard belongs(observed, to: t.window) else { throw LiveNotDelivered(code: "field_focus_changed") }
      keys = .field(observed)
    }
    // The field as the first batch found it, and the units sent since.
    var base: BatchState?
    var approvedBatch: BatchState?
    var sent = [UInt16]()
    // The field as it read before the first batch's checks: a Return after the typing relies on nothing else.
    var kind: FieldKind?
    let batch: (AXUIElement, Bool) throws -> Void = { focus, first in
      if first {
        // Only a field with an approved reading may become a Return's baseline: the observed focus, or the named field
        // itself holding focus. Anything else typed into (a word, a pixel, a field inside the named one) never arms one.
        let approved = prepared == nil ? observedState?.exact
          : named.flatMap { $0.recognized == nil && CFEqual(focus, $0.handle) ? $0.exact : nil }
        kind = self.fieldKind(focus).flatMap { $0.agrees(approved) ? $0 : nil }
      }
      if first, prepared == nil {
        guard let observed, CFEqual(focus, observed), self.focusUnchanged(focus, observedState)
        else { throw LiveNotDelivered(code: "field_value_changed") }
      } else if first, let named, named.recognized == nil, CFEqual(focus, named.handle) {
        // Exactly as projected: the whole label and value and the enabled state as read (primitive review of the
        // 0a262acf candidate and of the ab9f59fb candidate).
        let live = Self.liveRead(focus)
        guard live.readable, named.exact?.value != nil, Self.exactHolds(named.exact, live.exact)
        else { throw LiveNotDelivered(code: "field_value_changed") }
      }
      if let edit = self.nativeEdit {
        // Finish the ownership reads before the final batch proof. Never
        // adopt an intervening value or selection as the baseline.
        guard prepared == nil, let observedState, CFEqual(focus,edit.scene.field.handle),
          self.ownsEditor(edit.scene,window:t,exempt:edit.exempt), let now = self.batchState(focus),
          Self.nativeBatchHolds(BatchState(exact:observedState.exact,selection:observedState.selection),now,sent:sent)
        else { throw LiveNotDelivered(code:"field_value_changed") }
        approvedBatch = now
        return
      }
      guard let now = self.batchState(focus) else { throw LiveNotDelivered(code: "field_value_changed") }
      if let base {
        guard Self.batchHolds(base, now, sent: sent) else { throw LiveNotDelivered(code: "field_value_changed") }
      } else {
        guard LiveExact.enabledHolds(nil, now.exact.enabled) else { throw LiveNotDelivered(code: "field_value_changed") }
        base = now
      }
    }
    if text == LivePolicy.newLine {
      // Put in as text where the cursor is. No Return is pressed, so an app that sends on Return sends nothing. No key goes
      // out, so the app need not be in front; Stop and a takeover are still checked last, right before the write.
      guard prepared == nil, nativeEdit == nil else { throw LiveNotDelivered(code: "bad_proposal") }
      let checked = try checkKeys(keys, window: t, mode: .background, first: true, batch: batch, stillOpen: stillOpen, goingOut: { _ in })
      guard let field = checked.element, let now = focusState(field), caret(field, now)?.lines == true else {
        throw LiveNotDelivered(code: "field_not_editable")
      }
      try goingOut(.background)
      guard AXUIElementSetAttributeValue(field, kAXSelectedTextAttribute as CFString, text as CFString) == .success
      else { throw LiveNotDelivered(code: "selected_text_failed") }
      return (field, kind)
    }
    var attempted = 0
    do {
      try input.type(text, target: t, id: id, mode: mode, beforePost: { pending in
        // A key is its own step, never part of typed text.
        guard !pending.contains(10), !pending.contains(9), !pending.contains(13) else {
          throw LiveNotDelivered(code: "invalid_arguments")
        }
        keys = try self.checkKeys(keys, window: t, mode: mode, first: attempted == 0, batch: batch,
          finalRead: { field in
            guard let edit = self.nativeEdit else { return }
            guard CFEqual(field,edit.scene.field.handle), let state = LiveFocusedEdit.read(field),
              let proof = approvedBatch, let value = proof.exact.value else {
              throw LiveNotDelivered(code:"field_focus_changed")
            }
            guard proof.selection == [state.selection.location,state.selection.length],
              state.value.utf16.elementsEqual(value)
            else { throw LiveNotDelivered(code:"field_value_changed") }
            approvedBatch = nil
          }, stillOpen: stillOpen, goingOut: goingOut)
        attempted += 1
        sent += pending
      })
    } catch let e as Refusal where attempted == 0 && Self.beforePosting.contains(where: { e.code.hasPrefix($0) }) {
      guard nativeEdit == nil else { throw LiveNotDelivered(code: Self.shortCode(e)) }
      // No key was sent. Fall back to the caret of a text area, which is an insert, not a replace, and only into
      // the element the keys were fixed to. No key goes out, so the app need not be in front; Stop and a takeover
      // are still checked last, right before the write.
      let checked = try checkKeys(keys, window: t, mode: .background, first: true, batch: batch, stillOpen: stillOpen,
        goingOut: { _ in })
      guard let field = checked.element, ActionCheck.textRoles.contains(string(field, kAXRoleAttribute) ?? ""),
        selectedTextSettable(field)
      else { throw LiveNotDelivered(code: Self.shortCode(e)) }
      try goingOut(.background)
      guard AXUIElementSetAttributeValue(field, kAXSelectedTextAttribute as CFString, text as CFString) == .success
      else { throw LiveNotDelivered(code: "selected_text_failed") }
      return (field, kind)
    }
    return (keys.element, kind)
  }

  private func selectedTextSettable(_ field: AXUIElement) -> Bool {
    var settable: DarwinBoolean = false
    return AXUIElementIsAttributeSettable(field, kAXSelectedTextAttribute as CFString, &settable) == .success && settable.boolValue
  }

  private func sameFocusedDocument(_ scene: EditScene, in t: WindowTarget) -> Bool {
    let field = scene.field.handle
    guard scene.field.focused, let original = scene.document,
      LiveEditDocument.read(field,window:t.window,operation:"newline") == original,
      !protectedElement(field), let text = scene.field.value,
      LiveFocusedEdit.read(field)?.matches(text,scene.selection) == true else { return false }
    return same(focusedElement(t),field)
  }

  private func pressKey(_ keys: String, window t: WindowTarget, id: String, input: Input, mode: DeliveryMode,
    finalCheck: () throws -> Void, goingOut: () throws -> Void) throws {
    guard let name = LiveKeys.ucuName(keys) else { throw LiveNotDelivered(code: "unsupported_key") }
    // A shortcut is posted to the app itself, wherever the keyboard is.
    let toTheSystem = mode == .foreground && Policy.key(name)?.1 == 0
    do {
      try input.key(name, target: t, id: id, mode: mode, finalCheck:finalCheck, beforePost: {
        guard !toTheSystem || hasKeyboard(t) else { throw LiveNotDelivered(code: "field_focus_changed") }
        try goingOut()
      })
    }
    catch let e as Refusal where e.code.hasPrefix("unsupported_key") || e.code.hasPrefix("shortcut_blocked")
      || e.code == "foreground_keyboard_busy" || e.code == "background_keyboard_auth_unavailable" {
      throw LiveNotDelivered(code: Self.shortCode(e))
    }
  }

  // MARK: replace_field (foreground)

  private func focusTransfer(_ t: WindowTarget, field: AXUIElement, approved: LiveExact,
    button: LiveNode<AXUIElement>, prior: EditScene) -> LiveFocusTransfer.Sample? {
    let owner = t.app.processIdentifier
    let root = AXUIElementCreateApplication(owner)
    guard !t.app.isTerminated, t.app.isActive, t.app.launchDate == t.launch,
      windowNumber(t.window) == t.windowID, rect(t.window) == t.frame,
      let title = string(t.window,kAXTitleAttribute), title.utf16.elementsEqual(prior.title),
      same(element(root,kAXFocusedWindowAttribute),t.window),
      pid(field) == owner, belongs(field,to:t.window), rect(field) == prior.field.frame,
      pid(button.handle) == owner, belongs(button.handle,to:t.window), rect(button.handle) == button.frame,
      fieldHolds(field,approved,value:true) else { return nil }
    let expected = LiveExact(role:button.role, subrole:button.subrole, label:button.label, value:button.value,
      enabled:button.enabledRead, title:button.titleRead, description:button.descriptionRead,
      subroleReadable:button.subroleReadable)
    let old = Self.liveRead(button.handle)
    guard old.readable, !old.secure, !Policy.protectedRole(old.rawRole,old.subrole),
      Self.exactHolds(expected,old.exact), let responder = focusedElement(t) else { return nil }
    let current: (state:ApexDriver.State,focused:Bool)
    if let binding = prior.binding {
      guard prior.awaitsDraftFocus, let read = LiveFocusedEdit.transfer(field,binding:binding) else { return nil }
      current = read
    } else {
      guard let read = LiveFocusedEdit.snapshot(field) else { return nil }
      current = read
    }
    return .init(responder:CFEqual(responder,field) ? .field : CFEqual(responder,button.handle) ? .original : .other,
      focused:current.focused,state:current.state)
  }

  /// The field must read exactly as approved (`approved`: whole label and value, enabled state as read) before it is
  /// focused and again once focus lands, and only that approved text is selected (primitive review of the ab9f59fb
  /// candidate: a draft whose end or line break changed, or one the app restored when focus landed, was selected and
  /// replaced as if it were the approved one, and a field that turned secure on focus was typed into).
  private func focusField(_ field: AXUIElement, approved: LiveExact?, window t: WindowTarget,
    stillOpen: () throws -> Void, browserField: Bool, afterFocus: (Double) throws -> Void,
    preparing: (Bool) throws -> Void) throws {
    let role = string(field, kAXRoleAttribute) ?? ""
    guard ActionCheck.textRoles.contains(role) else { throw Refusal("not_a_text_field") }
    guard let approved, let value = approved.value else { throw Refusal("field_not_readable") }
    guard fieldHolds(field, approved, value: true) else { throw Refusal("field_changed") }
    var settable: DarwinBoolean = false
    guard AXUIElementIsAttributeSettable(field, kAXValueAttribute as CFString, &settable) == .success, settable.boolValue
    else { throw Refusal("field_not_editable") }
    func check() throws {
      try Self.lastCheck(.foreground, stillOpen: stillOpen,
        targetInFront: { NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier })
    }
    try check()
    let root = AXUIElementCreateApplication(t.app.processIdentifier)
    if let edit = nativeEdit {
      // Never recover a responder lost since the native observation.
      guard edit.kind == "replace" || edit.scene.binding?.state.rawValue == edit.kind,
        CFEqual(field, edit.scene.field.handle),
        ownsEditor(edit.scene,window:t,exempt:edit.exempt)
      else { throw Refusal("field_focus_changed") }
      if !edit.scene.field.focused {
        var canFocus: DarwinBoolean = false
        guard AXUIElementIsAttributeSettable(field,kAXFocusedAttribute as CFString,&canFocus) == .success,
          canFocus.boolValue, let (prior,_,_) = readEditor(t,kind:edit.kind,exempt:edit.exempt),
          edit.scene.matches(prior,same:Self.identical),
          let button = prior.nodes.first(where:{ $0.focused }), button.role == "AXButton",
          button.enabledRead == true, !CFEqual(button.handle,field) else { throw Refusal("field_changed") }
        if let binding = prior.binding {
          try ax.withDeadline(0.10) {
            try LiveFocusTransfer.authorizeDraft(check:check,route:{
              guard prior.awaitsDraftFocus, binding.state.canFocus(from:edit.kind),
                binding.beforeFocus(field:field,tree:prior.tree),
                let read = LiveFocusedEdit.transfer(field,binding:binding), !read.focused else { return false }
              return read.state.selection == prior.selection && read.state.value.utf16.elementsEqual(value)
            },original:{
              LiveFocusTransfer.originalButton(button.handle,window:t.window,root:root)
            })
          }
        }
        try check()
        try preparing(true)
        guard AXUIElementSetAttributeValue(field,kAXFocusedAttribute as CFString,kCFBooleanTrue) == .success
        else { throw Refusal("field_focus_failed") }
        try ax.withDeadline(0.1) {
          try LiveFocusTransfer.wait(value:value,selection:prior.selection,read:{
            self.focusTransfer(t,field:field,approved:approved,button:button,prior:prior)
          },check:check)
        }
        try check()
        guard let (now,_,_) = readEditor(t,kind:edit.kind,exempt:edit.exempt),
          prior.matches(now,afterFocusing:true,same:Self.identical) else { throw Refusal("field_changed") }
        try check()
        nativeEdit = (edit.view,now,edit.kind,edit.exempt)
      }
    } else {
      try preparing(true)
      let began = ProcessInfo.processInfo.systemUptime
      let result = AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue)
      guard result == .success else { throw Refusal("field_focus_failed") }
      if browserField { try afterFocus(began) }
    }
    let length = value.count
    try Self.prepareReplacement(stillOpen: check, focus: {
      guard same(element(root, kAXFocusedWindowAttribute), t.window) else { return .other }
      var responder: CFTypeRef?
      let status = AXUIElementCopyAttributeValue(root, kAXFocusedUIElementAttribute as CFString, &responder)
      if status == .noValue { return self.nativeEdit == nil && !browserField ? .absent : .other }
      guard status == .success, let responder, CFEqual(responder, field) else { return .other }
      return .matched
    }, unchanged: {
      guard self.fieldHolds(field, approved, value: true), let current = string(field, kAXValueAttribute) else { return false }
      return current.utf16.elementsEqual(value)
    }, select: {
      if let edit = self.nativeEdit {
        guard same(element(root,kAXFocusedWindowAttribute),t.window), same(element(root,kAXFocusedUIElementAttribute),field),
          let state = LiveFocusedEdit.read(field), state.value.utf16.elementsEqual(value),
          state.selection == edit.scene.selection,
          edit.scene.binding == nil || self.ownsEditor(edit.scene,window:t,exempt:edit.exempt)
        else { throw Refusal("field_focus_changed") }
        try check()
      }
      try preparing(false)
      if let edit = self.nativeEdit, let binding = edit.scene.binding {
        guard binding.holds(field:field,tree:edit.scene.tree), let latest = LiveFocusedEdit.read(field,binding:binding),
          latest.selection == edit.scene.selection, latest.value.utf16.elementsEqual(value)
        else { throw Refusal("field_changed") }
        try check()
      }
      var range = CFRange(location: 0, length: length)
      guard let selection = AXValueCreate(.cfRange, &range),
        AXUIElementSetAttributeValue(field, kAXSelectedTextRangeAttribute as CFString, selection) == .success
      else { throw Refusal("selection_failed") }
    }, selected: {
      guard let range = selectedRange(field) else { throw Refusal("field_not_readable") }
      return range.location == 0 && range.length == length
    })
  }

  /// A named field may gain focus asynchronously. Wait only on explicit absence and never
  /// chase focus after it landed. The full selection must settle before ActionCheck samples
  /// its baseline, otherwise a replacement looks like an insertion at the old caret.
  static func prepareReplacement(stillOpen: () throws -> Void, focus: () -> ApexDriver.Focus, unchanged: () -> Bool,
    select: () throws -> Void, selected: () throws -> Bool, now: () -> Double = { ProcessInfo.processInfo.systemUptime },
    sleep: (Double) -> Void = { Thread.sleep(forTimeInterval: $0) }) throws {
    let deadline = now() + 0.2
    var requested = false
    while true {
      try stillOpen()
      guard unchanged() else { throw Refusal("field_changed") }
      switch focus() {
      case .absent where !requested:
        try stillOpen()
      case .matched:
        try stillOpen()
        if !requested {
          try select()
          requested = true
        }
        let ready = try selected()
        if ready && !unchanged() { throw Refusal("field_changed") }
        guard focus() == .matched else { throw Refusal("field_focus_changed") }
        try stillOpen()
        if ready { return }
      default:
        throw Refusal("field_focus_changed")
      }
      guard now() < deadline else { throw Refusal(requested ? "selection_unverified" : "field_focus_changed") }
      sleep(0.02)
    }
  }

  /// `field` reads as `approved` apart from its value (or, with `value`, exactly): the same role, subrole, whole label
  /// and enabled state as read, never disabled, not secure or protected, and still taking text.
  private func fieldHolds(_ field: AXUIElement, _ approved: LiveExact, value: Bool) -> Bool {
    let live = Self.liveRead(field)
    guard live.readable, !live.secure, !Policy.protectedRole(live.rawRole, live.subrole), editable(field) else { return false }
    return value ? Self.exactHolds(approved, live.exact)
      : live.exact.sameKind(approved) && LiveExact.enabledHolds(approved.enabled, live.exact.enabled)
  }

  private func replace(_ text: String, field: AXUIElement, approved: LiveExact, window t: WindowTarget, id: String,
    input: Input, guardOpen: () throws -> Void, webField: Bool, verifyField: () throws -> Void,
    goingOut: () throws -> Void) throws {
    let root = AXUIElementCreateApplication(t.app.processIdentifier)
    func inspect() throws -> ApexDriver.State {
      try guardOpen(); try self.latch.check(id)
      guard same(element(root, kAXFocusedWindowAttribute), t.window), same(element(root, kAXFocusedUIElementAttribute), field)
      else { throw Refusal("field_focus_changed") }
      if self.nativeEdit != nil || webField {
        guard let state = LiveFocusedEdit.read(field,binding:self.nativeEdit?.scene.binding)
        else { throw Refusal("field_focus_changed") }
        return state
      }
      guard let value = string(field, kAXValueAttribute), let caret = selectedRange(field) else { throw Refusal("field_not_readable") }
      return ApexDriver.State(value: value, selection: NSRange(location: caret.location, length: caret.length))
    }
    if let edit = nativeEdit, let binding = edit.scene.binding {
      // Selection is already an effect. Do not downgrade an authentication
      // failure, a later takeover or an uncertain post to a fresh attempt.
      guard !webField, edit.kind == binding.state.rawValue,
        let original = edit.scene.field.value, let bytes = approved.value, original.utf16.elementsEqual(bytes),
        CFEqual(edit.scene.field.handle,field), LiveFieldBinding.message(text) else { throw Refusal("field_changed") }
      let driver = try ApexDriver(["snapshot":"live","element":1,"text":text])
      _ = try driver.replace(original:original,inspect:inspect,post:{ key,expected in
        guard case .text(let units) = key else { throw Refusal("return_not_allowed") }
        try input.draftText(units,pid:t.app.processIdentifier,verify:{
          try guardOpen()
          try self.latch.check(id,epoch:edit.scene.epoch)
          guard self.searchInventoryHolds(edit.scene,window:t),
            self.ownsEditor(edit.scene,window:t,exempt:edit.exempt),
            self.fieldHolds(field,approved,value:false) else { throw Refusal("field_changed") }
        },recipient:{
          guard self.searchPeerHolds(edit.scene,window:t,exempt:edit.exempt),
            same(element(root,kAXFocusedWindowAttribute),t.window),
            same(element(root,kAXFocusedUIElementAttribute),field),
            let state = LiveFocusedEdit.read(field,proveSelection:expected.selection.length > 0,binding:binding)
          else { throw Refusal("field_changed") }
          try expected.validateDispatch(state)
        },commit:goingOut)
      })
      if edit.scene.searchPeer != nil {
        try guardOpen()
        try latch.check(id,epoch:edit.scene.epoch)
        guard searchInventoryHolds(edit.scene,window:t), ownsEditor(edit.scene,window:t,exempt:edit.exempt),
          try inspect().value.utf16.elementsEqual(text.utf16) else { throw Refusal("field_changed") }
      }
      return
    }
    var firstBatch = true
    try Self.replaceBatches(text, original: string(field, kAXValueAttribute), approved: approved.value, inspect: inspect,
      preflight: {
        // Complete slow web reads before the final value and caret comparison.
        try verifyField()
        if let edit = self.nativeEdit {
          guard CFEqual(field,edit.scene.field.handle), self.ownsEditor(edit.scene,window:t,exempt:edit.exempt)
          else { throw Refusal("field_focus_changed") }
        }
        guard self.fieldHolds(field, approved, value: false) else { throw Refusal("field_changed") }
        if webField && firstBatch {
          guard let original = approved.value,
            LiveWebField.selectedAll(original,selected:string(field,kAXSelectedTextAttribute))
          else { throw Refusal("selection_unverified") }
          firstBatch = false
        }
        guard hasKeyboard(t),
          same(element(root, kAXFocusedWindowAttribute), t.window), same(element(root, kAXFocusedUIElementAttribute), field),
          NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier
        else { throw Refusal("field_focus_changed") }
      }, post: { units in
        // Only now, after the last inspect and validateDispatch. Recheck
        // foreground, latch and frame fence before marking the first post.
        try goingOut()
        try input.postForegroundText(units, pid: t.app.processIdentifier)
      })
  }

  /// What a box of the browser itself shows after our words were put in it.
  enum Filled: Equatable {
    case exact
    /// Our words, then a selected rest the browser added.
    case completed
    case other
    static func read(_ state: ApexDriver.State, _ text: String) -> Filled {
      let units = Array(text.utf16), now = Array(state.value.utf16), typed = NSRange(location: units.count, length: 0)
      if now == units { return state.selection == typed ? .exact : .other }
      let rest = NSRange(location: units.count, length: now.count - units.count)
      return now.count > units.count && now.starts(with: units) && state.selection == rest ? .completed : .other
    }
  }

  /// Fills a box of the browser itself with one write. Typed keys can't be checked there: an address bar completes them
  /// from the person's history, and Return would go to the completed address, not to their words. Whatever it still
  /// completes is deleted as a person would, with one key, while this box holds focus and only that rest is selected.
  private func fillOwn(_ text: String, field: AXUIElement, approved: LiveExact, window t: WindowTarget, id: String,
    input: Input, stillOpen: () throws -> Void, goingOut: () throws -> Void) throws {
    guard (try? ApexDriver(["snapshot":"live","element":1,"text":text])) != nil else { throw LiveNotDelivered(code: "bad_value") }
    let root = AXUIElementCreateApplication(t.app.processIdentifier)
    func inspect() throws -> ApexDriver.State {
      guard same(element(root, kAXFocusedWindowAttribute), t.window), same(element(root, kAXFocusedUIElementAttribute), field),
        fieldHolds(field, approved, value: false), browserOwn(field, in: t),
        let value = string(field, kAXValueAttribute), let caret = selectedRange(field)
      else { throw Refusal("field_focus_changed") }
      return ApexDriver.State(value: value, selection: NSRange(location: caret.location, length: caret.length))
    }
    /// The same reading twice, a moment apart: a completion can follow the write.
    func settled() throws -> Filled {
      let deadline = ProcessInfo.processInfo.systemUptime + 0.6
      var last: ApexDriver.State?
      while true {
        try stillOpen()
        let now = try inspect()
        let kind = Filled.read(now, text)
        if kind != .other, let last, last.value.utf16.elementsEqual(now.value.utf16), last.selection == now.selection { return kind }
        guard ProcessInfo.processInfo.systemUptime < deadline else { return .other }
        last = now
        Thread.sleep(forTimeInterval: 0.08)
      }
    }
    do {
      let before = try inspect()
      guard let original = approved.value, before.value.utf16.elementsEqual(original),
        before.selection == NSRange(location: 0, length: original.count) else { throw Refusal("field_changed") }
    } catch let e as Refusal { throw LiveNotDelivered(code: Self.shortCode(e)) }
    try goingOut()
    guard AXUIElementSetAttributeValue(field, kAXValueAttribute as CFString, text as CFString) == .success
    else { throw Refusal("write_failed") }
    var shown = try settled()
    if shown == .completed {
      try pressKey("forwarddelete", window: t, id: id, input: input, mode: .foreground, finalCheck: stillOpen, goingOut: {
        guard Filled.read(try inspect(), text) == .completed else { throw Refusal("field_changed") }
        try goingOut()
      })
      shown = try settled()
    }
    guard shown == .exact else { throw Refusal("field_changed") }
  }

  static func replaceBatches(_ text: String, original: String?, approved: [UInt16]?,
    inspect: () throws -> ApexDriver.State, preflight: () throws -> Void, post: ([UInt16]) throws -> Void) throws {
    var attempted = false
    do {
      // Only replace the exact approved text. No Return is permitted on this path.
      let driver = try ApexDriver(["snapshot": "live", "element": 1, "text": text])
      guard let original, let approved, Array(original.utf16) == approved else { throw Refusal("field_changed") }
      _ = try driver.replace(original: original, inspect: inspect, beforeText: { expected in
        try preflight()
        // AX preflight can block while the caret or the value changes. Compare again before each batch.
        try expected.validateDispatch(inspect())
      }, post: { key, _ in
        guard case .text(let units) = key else { throw Refusal("return_not_allowed") }
        attempted = true
        try post(units)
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
    guard target != nil else { throw Refusal("not_allowed") }
    let entry = try table.resolve(ref: ref, view: view)
    // A word read off the frame is backed by whatever is under it, never a dial.
    guard entry.recognized == nil else { throw Refusal("not_allowed") }
    let r = try dials.run(view: view, ref: ref, op: op, value: value, live: AXDialElement(ax: entry.handle))
    return (r.value, r.min, r.max)
  }

  func abortDial() { dials.abort() }

  func close() {
    streams.shutdown()
    pageTracker.reset(closing: true)
    guard dials.shutdown() else { return }
    if let listener { activity?.remove(listener) }
    latch.stop()
    pages?.close()
  }
}


extension LiveHelperBackend {
  private typealias Results = LiveSearchResults<AXUIElement>

  /// Neither the address, query nor the underlying AX handles are
  /// evidence that a remote planner can supply or replace.
  /// Only a confirmed home-form submission can mint this one-use result
  /// source. It never travels over the wire and cannot authorize a new edit.
  private final class SubmittedResults {
    let proof: LiveHomeSubmission
    let document: LiveWebView.Document
    let tab: LiveTabChrome
    let stamp: LiveCapture.ReadStamp
    let epoch: UInt64
    let window: AXUIElement
    let windowID: CGWindowID
    let frame: CGRect

    init(proof: LiveHomeSubmission, sample: LiveWebProof.Sample, tab: LiveTabChrome,
      epoch: UInt64, target: WindowTarget) {
      self.proof = proof
      document = sample.document
      stamp = sample.stamp
      self.tab = tab
      self.epoch = epoch
      window = target.window
      windowID = target.windowID
      frame = target.frame
    }

    func holds(_ t: WindowTarget, doc: LiveWebView.Document, rows: Results, epoch: UInt64,
      stamp: LiveCapture.ReadStamp?) -> Bool {
      guard self.epoch == epoch, self.stamp.sameStream(as:stamp), document.matches(doc),
        windowID == t.windowID, same(window,t.window), frame == t.frame,
        tab.selectedReady(owner:t.app.processIdentifier,window:t.window),
        proof.matches(view:proof.view,page:doc.page,value:rows.form.field.exact.value,
          now:ProcessInfo.processInfo.systemUptime) else { return false }
      let field = rows.form.field.handle
      let live = LiveHelperBackend.liveRead(field)
      return live.readable && !live.secure && live.exact == rows.form.field.exact
        && LiveWebView.topDocument(field,is:doc.area) && pid(field) == t.app.processIdentifier
        && LiveWebView.address(doc.area)?.absoluteString.utf8.elementsEqual(proof.results.address.utf8) == true
    }
  }

  private struct ResultView {
    let submission: SubmittedResults?
    let view: UInt64
    let ref: String
    let position: UInt64
    let handle: AXUIElement
    let results: Results
    let prefix: LiveResultPrefix<AXUIElement>
    let document: LiveWebView.Document
    let stamp: LiveCapture.ReadStamp
    let epoch: UInt64
    let focus: AXUIElement
    let window: AXUIElement
    let windowID: CGWindowID
    let frame: CGRect
    let elements: [LiveElement]
    let refreshed: Bool
    var exempt: [CGRect]
    var checked = false

    func matches(_ next: ResultView) -> Bool {
      submission === next.submission && ref == next.ref && position == next.position && handle == next.handle
        && results == next.results && prefix == next.prefix
        && document.matches(next.document) && stamp.sameStream(as:next.stamp) && epoch == next.epoch
        && focus == next.focus && window == next.window && windowID == next.windowID
        && frame == next.frame && elements == next.elements
    }
  }

  private func resultList(_ web: LiveWebView, nodes: [LiveNode<AXUIElement>], in t: WindowTarget,
    original: SearchForm? = nil, forQuery: Bool = false) -> Results? {
    let document = web.document
    let peer: ((Results.Row) -> LiveQueryPeer<AXUIElement>?)? = forQuery ? { row in
      LiveQueryPeer.capture(row:row,area:document.area,page:document.page,bounds:document.bounds,
        owner:t.app.processIdentifier)
    } : nil
    return Results(area:document.area,origin:document.page,bounds:document.bounds,
      title:string(document.area,kAXTitleAttribute),form:original ?? web.form,nodes:nodes,
      proof:{ web.links[$0] },owned:{ node in
        pid(node) == t.app.processIdentifier && self.belongs(node,to:t.window) && !self.protectedElement(node)
          && LiveWebView.topDocument(node,is:document.area)
      },headingOf:Results.headingOf,inventory:{ LiveResultList.read($0,area:document.area) },queryPeer:peer)
  }

  private func resultHolds(_ read: ResultView, in t: WindowTarget) -> Bool {
    let state = latch.state()
    let owner = t.app.processIdentifier
    guard state.0 == read.epoch, !state.1, state.2, read.stamp.sameStream(as:captureFrame),
      t.app.isActive, !t.app.isTerminated, let launch = t.launch, t.app.launchDate == launch,
      t.windowID == read.windowID, same(t.window,read.window), windowNumber(t.window) == t.windowID,
      t.frame == read.frame, rect(t.window) == read.frame,
      string(t.window,kAXSubroleAttribute) == "AXStandardWindow",
      same(element(AXUIElementCreateApplication(owner),kAXFocusedWindowAttribute),t.window),
      pid(read.focus) == owner, belongs(read.focus,to:t.window), !protectedElement(read.focus), !editable(read.focus),
      same(focusedElement(t),read.focus), let current = pageInfo(t,strictSurface:true).1,
      current.matches(read.document), read.results.holds(in:current,owner:owner),
      read.submission?.holds(t,doc:current,rows:read.results,epoch:state.0,stamp:captureFrame) != false,
      let control = read.results.media(at:read.position)?.control, control.handle == read.handle,
      !read.exempt.contains(where:{ $0.intersects(control.frame) }) else { return false }
    let point = CGPoint(x:control.frame.midX,y:control.frame.midY)
    do {
      try Self.confirmLink(read:{ self.linkHit(read.handle,at:point,in:t) },
        settle:{ Thread.sleep(forTimeInterval:0.055) },validate:{
          guard LiveNativePointer.owns(point,in:t), rect(read.handle) == control.frame,
            read.results.inventory.current(), same(focusedElement(t),read.focus),
            read.stamp.sameStream(as:captureFrame) else { throw Refusal("stale") }
        })
      return true
    } catch { return false }
  }

  private typealias ResultRead = (pin:ResultView,web:LiveWebView,reply:[String:Any],table:ViewTable<AXUIElement>)

  private func resultTree(_ t: WindowTarget, view: UInt64, position: UInt64, refreshed: Bool,
    exempt: [CGRect], submission: SubmittedResults?) throws -> ResultRead {
    let state = latch.state()
    guard !state.1, state.2, let capture, let stamp = captureFrame, ax.browser(t.app),
      t.app.isActive, let focus = focusedElement(t), !protectedElement(focus), !editable(focus),
      let document = pageInfo(t,strictSurface:true).1 else { throw Refusal("stale") }
    let read = projector.read(window:t.window,windowID:t.windowID,frame:t.frame,checkImage:true,requireWebArea:true)
    guard read.imageSafe, read.ax.frame == t.frame, read.ax.childSurfaces == 0,
      read.nodes.count < LiveObservationBuilder.maxElements else { throw Refusal("stale") }
    let web = LiveWebView(view:view,document:document,nodes:read.nodes,responder:focus)
    guard let results = resultList(web,nodes:read.nodes,in:t),
      let row = results.media(at:position), web.links[row.control.handle]?.target != nil,
      let prefix = ax.withDeadline(0.25,{
        LiveResultPrefix(list:results.inventory,links:results.rows.map(\.control.handle),position:position,
          read:{ LiveResultPrefix.read($0,owner:t.app.processIdentifier) })
      })
    else { throw Refusal("content_changed") }
    let geometry = try LiveGeometry.virtual(windowFrame:t.frame,generation:view)
    // Preserve title children, competing links and promotion markers
    // for the Host's independent ordering check. Exclude chrome, input
    // values and the URL values of links from this local observation.
    let original = read.nodes.filter { node in
      node.frame.map { document.bounds.intersects($0) } == true && node.recognized == nil
        && ["AXLink","AXHeading","AXStaticText","AXButton"].contains(node.role)
    }
    let nodes = original.map { node in
      var projected = node
      if node.role == "AXLink" || node.role == "AXButton" { projected.value = nil }
      return projected
    }
    let (obs,entries) = LiveObservationBuilder.build(view:view,scene:capture.revisions.scene,app:appName,
      windowTitle:"",geometry:geometry,nodes:nodes,image:nil)
    // Retain original signatures privately even when a projected link
    // value was suppressed. Never let that redaction loosen revalidation.
    let (_,privateEntries) = LiveObservationBuilder.build(view:view,scene:capture.revisions.scene,app:appName,
      windowTitle:"",geometry:geometry,nodes:original,image:nil)
    let refs = entries.keys.filter { entries[$0]?.handle == row.control.handle }
    guard refs.count == 1, let ref = refs.first, entries.count == privateEntries.count,
      privateEntries[ref]?.handle == row.control.handle else { throw Refusal("stale") }
    var table = ViewTable<AXUIElement>()
    try table.install(view:view,geometry:geometry,entries:privateEntries)
    let pin = ResultView(submission:submission,view:view,ref:ref,position:position,handle:row.control.handle,
      results:results,prefix:prefix,
      document:document,stamp:stamp,epoch:state.0,focus:focus,window:t.window,windowID:t.windowID,
      frame:t.frame,elements:obs.elements,refreshed:refreshed,exempt:exempt)
    let reply: [String:Any]
    if submission != nil {
      guard let scoped = LiveResultProjection.privateRows(obs,entries:privateEntries,
        links:results.rows.map(\.control.handle),titles:results.rows.map(\.title),headings:prefix.headings,
        position:position) else { throw Refusal("content_changed") }
      reply = scoped
    } else {
      guard let full = try JSONSerialization.jsonObject(with:JSONEncoder().encode(obs)) as? [String:Any]
      else { throw Refusal("stale") }
      reply = full
    }
    guard resultHolds(pin,in:t) else { throw Refusal("content_changed") }
    return (pin,web,reply,table)
  }

  func observeResult(view: UInt64, position: UInt64, submittedFrom: UInt64?, from: UInt64?, exempt: [CGRect]) throws -> (String,[String:Any])? {
    let previous = nativeResult
    let pending = submittedResults
    nativeResult = nil
    nativeQuery = nil
    submittedResults = nil
    nativeEdit = nil
    nativeSearch = nil
    nativePlayer = nil
    nativeTab = nil
    nativeAddress = nil
    stagedAddress = nil
    nativeItem = nil
    documentMenu = nil
    namedWindow = nil
    webView = nil
    matchedTitle = nil
    searchBinding = nil
    searchSource = nil
    lastEdit = nil
    resolved = nil
    frozen = nil
    observedFocus = nil
    table = ViewTable<AXUIElement>()
    guard let t = target, captureStarted, (1...5).contains(position),
      BrowserNavigation.verifiedBrowser(t.app) != nil else { return nil }
    let submission = from == nil ? pending : previous?.submission
    guard submission?.proof.view == submittedFrom else { return nil }
    let next = try resultTree(t,view:view,position:position,refreshed:from != nil,exempt:exempt,submission:submission)
    if let from {
      guard let previous, previous.view == from, !previous.refreshed, previous.matches(next.pin)
      else { throw Refusal("content_changed") }
    }
    let obj = next.reply
    nativeResult = next.pin
    webView = next.web
    table = next.table
    observedWindowFrame = t.frame
    return (next.pin.ref,obj)
  }

  func revalidateResult(view: UInt64, ref: String, position: UInt64, exempt: [CGRect]) throws {
    guard let t = target, var pin = nativeResult, pin.refreshed, !pin.checked,
      pin.view == view, pin.ref == ref, pin.position == position,
      let web = webView, web.view == view, web.document.matches(pin.document),
      pin.matches(try resultTree(t,view:view,position:position,refreshed:true,
        exempt:exempt,submission:pin.submission).pin)
    else { throw Refusal("content_changed") }
    pin.exempt = exempt
    try revalidateClick(view:view,ref:ref,exempt:exempt)
    pin.checked = true
    nativeResult = pin
  }
}

extension LiveHelperBackend {
  private typealias SearchForm = LiveSearchForm<AXUIElement>
  /// A conditional edit starts on a specific loaded results page. The
  /// ordinary form witness for its later Search click is minted only if
  /// this edit settles and the same document still owns both controls.
  private struct QueryView {
    let view: UInt64
    let ref: String
    let source: LiveQuerySource
    let document: LiveWebView.Document
    let stamp: LiveCapture.ReadStamp
    let epoch: UInt64
    let focus: AXUIElement
    let selection: NSRange
    let window: AXUIElement
    let windowID: CGWindowID
    let frame: CGRect
    let refreshed: Bool
    var exempt: [CGRect]
    var checked = false

    func matches(_ next: QueryView) -> Bool {
      ref == next.ref && source.matches(next.source) && document.matches(next.document)
        && stamp.sameStream(as:next.stamp) && epoch == next.epoch && focus == next.focus
        && selection == next.selection && window == next.window && windowID == next.windowID && frame == next.frame
    }
  }

  private func queryHolds(_ pin: QueryView, in t: WindowTarget, focusedFrame: CGRect? = nil) -> Bool {
    let form = pin.source.form
    let responder = focusedFrame == nil ? pin.focus : form.field.handle
    let state = latch.state()
    let owner = t.app.processIdentifier
    guard state.0 == pin.epoch, !state.1, state.2, pin.stamp.sameStream(as:captureFrame),
      t.app.isActive, !t.app.isTerminated, let launch = t.launch, t.app.launchDate == launch,
      t.windowID == pin.windowID, same(t.window,pin.window), windowNumber(t.window) == pin.windowID,
      t.frame == pin.frame, rect(t.window) == pin.frame,
      string(t.window,kAXSubroleAttribute) == "AXStandardWindow",
      same(element(AXUIElementCreateApplication(owner),kAXFocusedWindowAttribute),t.window),
      pid(responder) == owner, belongs(responder,to:t.window), !protectedElement(responder),
      !pin.exempt.contains(where:{ $0.intersects(focusedFrame ?? form.field.frame) || $0.intersects(form.button.frame) }),
      let current = pageInfo(t,strictSurface:true).1, current.matches(pin.document),
      pin.source.holds(current,in:t,focusedFrame:focusedFrame), same(focusedElement(t),responder),
      pin.stamp.sameStream(as:captureFrame) else { return false }
    return true
  }

  private typealias QueryRead = (pin:QueryView,web:LiveWebView,obs:LiveObservation,table:ViewTable<AXUIElement>)

  private func queryTree(_ t: WindowTarget, view: UInt64, home: Bool, refreshed: Bool, exempt: [CGRect]) throws -> QueryRead {
    let state = latch.state()
    guard !state.1, state.2, let capture, let stamp = captureFrame, ax.browser(t.app),
      t.app.isActive, let focus = focusedElement(t), !protectedElement(focus),
      let document = pageInfo(t,strictSurface:true).1 else { throw Refusal("stale") }
    let read = projector.read(window:t.window,windowID:t.windowID,frame:t.frame,checkImage:true,requireWebArea:true)
    guard read.imageSafe, read.ax.frame == t.frame, read.ax.childSurfaces == 0,
      read.nodes.count < LiveObservationBuilder.maxElements else { throw Refusal("stale") }
    let web = LiveWebView(view:view,document:document,nodes:read.nodes,responder:focus)
    let geometry = try LiveGeometry.virtual(windowFrame:t.frame,generation:view)
    let source: LiveQuerySource
    if home {
      guard LiveHomeSubmission.root(document.page), let form = web.form, form.field.exact.value == [],
        let chrome = selectedTab(t,document:document) else { throw Refusal("content_changed") }
      source = .home(form,chrome)
    } else {
      guard let results = resultList(web,nodes:read.nodes,in:t,forQuery:true) else { throw Refusal("content_changed") }
      source = .results(results)
    }
    guard let binding = web.fields[source.form.field.handle],
      binding.responder == focus, binding.field == source.form.field.handle,
      focus == binding.field || binding.allowsWait(in:document),
      binding.holds(document,beforeFocus:true),
      let (obs,entries) = source.form.privateProjection(read.nodes,view:view,scene:capture.revisions.scene,
        app:appName,geometry:geometry,after:nil,blankHome:home),
      let ref = entries.first(where:{ $0.value.handle == binding.field })?.key
    else { throw Refusal("content_changed") }
    var table = ViewTable<AXUIElement>()
    try table.install(view:view,geometry:geometry,entries:entries)
    let pin = QueryView(view:view,ref:ref,source:source,document:document,stamp:stamp,epoch:state.0,
      focus:focus,selection:binding.selection,window:t.window,windowID:t.windowID,frame:t.frame,
      refreshed:refreshed,exempt:exempt)
    guard queryHolds(pin,in:t) else { throw Refusal("content_changed") }
    return (pin,web,obs,table)
  }

  private func observeQuery(view: UInt64, home: Bool, from: UInt64?, previous: QueryView?, exempt: [CGRect]) throws -> (String,[String:Any])? {
    resolved = nil
    frozen = nil
    observedFocus = nil
    searchBinding = nil
    lastEdit = nil
    table = ViewTable<AXUIElement>()
    guard let t = target, captureStarted, BrowserNavigation.verifiedBrowser(t.app) != nil else { return nil }
    let next = try queryTree(t,view:view,home:home,refreshed:from != nil,exempt:exempt)
    if let from {
      guard let previous, previous.view == from, !previous.refreshed, previous.matches(next.pin)
      else { throw Refusal("content_changed") }
    }
    guard let obj = try JSONSerialization.jsonObject(with:JSONEncoder().encode(next.obs)) as? [String:Any]
    else { return nil }
    nativeQuery = next.pin
    webView = next.web
    table = next.table
    observedWindowFrame = t.frame
    return (next.pin.ref,obj)
  }

  func revalidateQuery(view: UInt64, ref: String, exempt: [CGRect], check: () throws -> Void) throws {
    try check()
    guard let t = target, var pin = nativeQuery, pin.refreshed, !pin.checked,
      pin.view == view, pin.ref == ref, let web = webView, web.view == view,
      web.document.matches(pin.document), pin.matches(try queryTree(t,view:view,home:pin.source.tab != nil,refreshed:true,exempt:exempt).pin)
    else { throw Refusal("content_changed") }
    pin.exempt = exempt
    try check()
    try revalidateReplacement(view:view,ref:ref,exempt:exempt,check:check)
    pin.checked = true
    nativeQuery = pin
  }

  private typealias SearchTransition = LiveQueryEdit

  private func selectedTab(_ t: WindowTarget, document: LiveWebView.Document) -> LiveTabChrome? {
    let owner = t.app.processIdentifier
    guard let browser = BrowserNavigation.verifiedBrowser(t.app) else { return nil }
    return ax.withDeadline(0.35) {
      guard let chrome = LiveTabChrome.read(goal:nil,owner:owner,window:t.window,area:document.area,
        metrics:browser == "Brave"), chrome.selectedReady(owner:owner,window:t.window) else { return nil }
      return chrome
    }
  }

  /// Re-read the form at the end of the verified replacement. The
  /// width change allowed when focusing must never become permission
  /// for another layout change during submit approval.
  private func editedResults(_ pin: QueryView, in t: WindowTarget, query: String,
    frame: CGRect, document: LiveWebView.Document) -> SearchTransition? {
    guard pin.document.matches(document), pin.stamp.sameStream(as:captureFrame),
      same(t.window,pin.window), t.frame == pin.frame, t.windowID == pin.windowID else { return nil }
    let field = pin.source.form.field.handle
    let read = projector.read(window:t.window,windowID:t.windowID,frame:t.frame,checkImage:true,requireWebArea:true)
    guard read.imageSafe, read.ax.frame == pin.frame, read.ax.childSurfaces == 0 else { return nil }
    let web = LiveWebView(view:pin.view,document:document,nodes:read.nodes,responder:field)
    guard let form = web.form, let state = LiveFocusedEdit.read(field), state.value.utf16.elementsEqual(query.utf16),
      let proof = SearchTransition(source:pin.source,form:form,frame:frame,query:query,selection:state.selection),
      proof.matches(form:form,query:query,selection:state.selection,rows:{
        self.resultList(web,nodes:read.nodes,in:t,original:$0,forQuery:true)
      }),
      let current = pageInfo(t,strictSurface:true).1, pin.document.matches(current),
      proof.holds(current,in:t), pin.stamp.sameStream(as:captureFrame), same(focusedElement(t),field),
      let final = LiveFocusedEdit.read(field), final.matches(query,proof.selection) else { return nil }
    return proof
  }

  private struct SearchSource {
    let document: LiveWebView.Document
    let form: SearchForm
    let geometry: LiveGeometry
    let stamp: LiveCapture.ReadStamp
    let window: AXUIElement
    let windowID: CGWindowID
    let query: String
    let epoch: UInt64
    let original: SearchTransition?
  }

  private struct SearchView {
    let source: SearchSource
    let form: SearchForm
    let view: UInt64
    let button: String
    let refreshed: Bool
    var exempt: [CGRect]
  }

  func revalidateSearch(view: UInt64, ref: String, exempt: [CGRect]) throws {
    guard let t = target, var submit = nativeSearch, submit.refreshed, submit.view == view,
      submit.button == ref, let web = webView, web.view == view, web.document.matches(submit.source.document),
      searchBinding?.view == view, searchBinding?.button == ref,
      searchTree(submit.source,in:t,exempt:exempt)?.0 == submit.form
    else { throw Refusal("content_changed") }
    submit.exempt = exempt
    nativeSearch = submit
    try revalidateClick(view:view,ref:ref,exempt:exempt)
  }

  private func searchHolds(_ source: SearchSource, form: SearchForm, in t: WindowTarget,
    exempt: [CGRect]) -> Bool {
    let owner = t.app.processIdentifier
    let root = AXUIElementCreateApplication(owner)
    let field = form.field.handle, button = form.button.handle
    let box = form.button.frame, spot = CGPoint(x:box.midX,y:box.midY)
    let state = latch.state()
    guard state.0 == source.epoch, !state.1, state.2, source.stamp.sameStream(as:captureFrame),
      !t.app.isTerminated, t.app.isActive, t.app.launchDate == t.launch, t.launch != nil,
      windowNumber(t.window) == source.windowID, t.windowID == source.windowID,
      same(source.window,t.window), rect(t.window) == source.geometry.windowFrame,
      same(element(root,kAXFocusedWindowAttribute),t.window),
      same(focusedElement(t),field), belongs(field,to:t.window), belongs(button,to:t.window),
      !protectedElement(field), !protectedElement(button),
      rect(field) == form.field.frame, rect(button) == box, !exempt.contains(where:{ $0.intersects(box) }),
      let doc = pageInfo(t,strictSurface:source.original != nil).1, doc.matches(source.document),
      form.stillOwned(in:doc.area),
      LiveNativePointer.owns(spot,in:t),
      hit(spot,is:button,pid:owner), Self.exactHolds(form.button.exact,Self.liveRead(button).exact),
      let current = LiveFocusedEdit.read(field),
      current.matches(source.query,NSRange(location:source.query.utf16.count,length:0)),
      same(focusedElement(t),field) else { return false }
    guard let original = source.original else { return true }
    return original.form == form && current.selection == original.selection
      && original.holds(doc,in:t) && source.stamp.sameStream(as:captureFrame)
      && same(focusedElement(t),field)
  }

  /// Read the secure tree again, including after hover. No ref from the
  /// first edit or its screenshot can be used to click a button.
  private func searchTree(_ source: SearchSource, in t: WindowTarget,
    exempt: [CGRect]) -> (SearchForm,LiveProjector.Read)? {
    let frame = source.geometry.windowFrame
    guard ax.browser(t.app), t.frame == frame, source.stamp.sameStream(as:captureFrame),
      let before = pageInfo(t,strictSurface:source.original != nil).1, before.matches(source.document) else { return nil }
    let read = projector.read(window:t.window,windowID:t.windowID,frame:frame,checkImage:true,requireWebArea:true)
    guard read.imageSafe, read.ax.frame == frame, read.nodes.count <= LiveObservationBuilder.maxElements,
      let form = SearchForm(read.nodes,in:before), form.follows(source.form,query:source.query) else { return nil }
    if let original = source.original {
      let web = LiveWebView(view:source.geometry.generation,document:before,nodes:read.nodes,responder:form.field.handle)
      guard web.form == form, let snapshot = LiveFocusedEdit.read(form.field.handle),
        snapshot.value.utf16.elementsEqual(source.query.utf16),
        original.matches(form:form,query:source.query,selection:snapshot.selection,rows:{
          self.resultList(web,nodes:read.nodes,in:t,original:$0,forQuery:true)
        }) else { return nil }
    }
    guard searchHolds(source,form:form,in:t,exempt:exempt) else { return nil }
    return (form,read)
  }

  private func observeSearch(view: UInt64, from: UInt64?, source: SearchSource?,
    previous: SearchView?, exempt: [CGRect]) throws -> (String,[String:Any])? {
    guard let t = target, let capture, captureStarted, let pinned = from == nil ? source : previous?.source,
      (from == nil || (previous?.view == from && previous?.refreshed == false)),
      let (form,read) = searchTree(pinned,in:t,exempt:exempt),
      from == nil || previous?.form == form else { throw Refusal("content_changed") }
    // Use the original coordinate scale without retaining its pixels.
    // Retain old link labels so the Host can reject a stale result list.
    let g = pinned.geometry
    let geometry = try LiveGeometry(windowFrame:g.windowFrame,scale:g.scale,imageSize:g.imageSize,
      padding:g.padding,generation:view)
    let obs: LiveObservation, entries: [String:LiveEntry<AXUIElement>]
    if pinned.original != nil {
      guard let pair = form.privateProjection(read.nodes,view:view,scene:capture.revisions.scene,app:appName,
        geometry:geometry,after:pinned.query) else { throw Refusal("stale") }
      (obs,entries) = pair
    } else {
      let nodes = read.nodes.filter { $0.handle == form.field.handle || $0.handle == form.button.handle
        || ["AXLink","AXRow","AXCell","AXListItem"].contains($0.role) }
      (obs,entries) = LiveObservationBuilder.build(view:view,scene:capture.revisions.scene,app:appName,
        windowTitle:t.title,geometry:geometry,nodes:nodes,image:nil)
    }
    guard let pair = LiveSearchBinding(obs), pair.query.utf16.elementsEqual(pinned.query.utf16),
      entries[pair.field]?.handle == form.field.handle, entries[pair.button]?.handle == form.button.handle,
      from == nil || previous?.button == pair.button,
      let obj = try JSONSerialization.jsonObject(with:JSONEncoder().encode(obs)) as? [String:Any]
    else { throw Refusal("stale") }
    let web = LiveWebView(view:view,document:pinned.document,nodes:read.nodes,responder:form.field.handle)
    guard web.form == form, searchHolds(pinned,form:form,in:t,exempt:exempt) else { throw Refusal("stale") }
    var fresh = ViewTable<AXUIElement>()
    try fresh.install(view:view,geometry:geometry,entries:entries)
    table = fresh
    webView = web
    searchBinding = pair
    resolved = nil
    frozen = nil
    observedFocus = nil
    observedWindowFrame = t.frame
    nativeSearch = SearchView(source:pinned,form:form,view:view,button:pair.button,refreshed:from != nil,exempt:exempt)
    return (pair.button,obj)
  }
}

extension LiveHelperBackend {
  private struct TabView {
    let title: LiveTabTitle
    let view: UInt64
    let refreshed: Bool
    let browser: String
    let exempt: [CGRect]
    let epoch: UInt64
    let chrome: LiveTabChrome
    let focus: AXUIElement
    let idleField: LiveTabSource<AXUIElement>?
    let document: LiveWebView.Document
    let link: LiveTabLink<AXUIElement>?
    let stamp: LiveCapture.ReadStamp?

    func matches(_ next: Self, afterPress: Bool) -> Bool {
      guard title == next.title, epoch == next.epoch, browser == next.browser,
        exempt == next.exempt else { return false }
      if title.opensLink {
        guard stamp?.sameStream(as:next.stamp) == true else { return false }
        if afterPress {
          guard let link, next.link == nil, chrome.addedOne(next.chrome),
            !CFEqual(document.area,next.document.area), next.document.page.revision > document.page.revision
          else { return false }
          return next.document.page.address.utf8.elementsEqual(link.address)
        }
        return link == next.link && chrome.sameInventory(next.chrome)
          && same(focus,next.focus) && document.matches(next.document)
      }
      guard chrome.matches(next.chrome,afterPress:afterPress) else { return false }
      if afterPress {
        return document.page.revision < next.document.page.revision &&
          !document.page.address.utf8.elementsEqual(next.document.page.address.utf8)
      }
      return CFEqual(focus,next.focus) && idleField == next.idleField && document.matches(next.document)
    }
  }

  private func tabFocus(_ focus: AXUIElement, owner: pid_t, document: LiveWebView.Document,
    chrome: LiveTabChrome, afterPress: Bool, switchTitle: LiveTabTitle? = nil) -> Bool {
    guard let role = string(focus,kAXRoleAttribute) else { return false }
    guard role == "AXLink" || ActionCheck.textRoles.contains(role) else {
      return !protectedElement(focus) && !editable(focus) &&
        (CFEqual(focus,document.area) || CFEqual(focus,chrome.strip.buttons[chrome.strip.selected].handle)
          || (role == kAXButtonRole && LiveWebView.topDocument(focus,is:document.area)))
    }
    // This branch never reads the field value, label or selected text.
    guard afterPress, chrome.strip.selected == chrome.strip.target else { return false }
    func metadata(_ element: AXUIElement, _ name: String) -> (AXError,CFTypeRef?) {
      guard let deadline = Thread.current.threadDictionary["axDeadline"] as? Double else { return (.failure,nil) }
      let remaining = deadline - ProcessInfo.processInfo.systemUptime
      guard remaining >= 0.001, AXUIElementSetMessagingTimeout(element,Float(min(remaining,0.1))) == .success
      else { return (.failure,nil) }
      var value: CFTypeRef?
      let error = AXUIElementCopyAttributeValue(element,name as CFString,&value)
      return (error,value)
    }
    func passive(_ node: AXUIElement) -> Bool {
      LiveTabReadback.passive { metadata(node,$0) } && LiveWebField.noneditable(node)
    }
    func subrole(_ element: AXUIElement) -> String? {
      let (error,value) = metadata(element,kAXSubroleAttribute)
      switch error {
      case .success: return value as? String
      case .attributeUnsupported, .noValue: return ""
      default: return nil
      }
    }
    func flag(_ key: String) -> Bool? {
      guard let value = attr(focus,key), CFGetTypeID(value) == CFBooleanGetTypeID() else { return nil }
      return value as? Bool
    }
    if role == "AXLink" {
      guard let switchTitle, let window = element(chrome.group,kAXWindowAttribute), pid(window) == owner,
        pid(focus) == owner, same(element(focus,kAXWindowAttribute),window),
        pid(document.area) == owner, same(element(document.area,kAXWindowAttribute),window) else { return false }
      return LiveTabReadback.restoredLink(goal:switchTitle,afterPress:afterPress,
        selectedTarget:chrome.strip.selected == chrome.strip.target,subrole:subrole(focus),
        enabled:flag(kAXEnabledAttribute),focused:flag(kAXFocusedAttribute),bounds:rect(focus),
        document:document.bounds,focus:focus,area:document.area,isolated:{
          let root = AXUIElementCreateApplication(owner)
          return attr(root,kAXWindowsAttribute) as? [AXUIElement] == [window]
        },readOnly:{ passive(focus) },parent:{ element($0,kAXParentAttribute) },layout:{ node in
          guard pid(node) == owner, same(element(node,kAXWindowAttribute),window),
            let name = string(node,kAXRoleAttribute), let kind = subrole(node),
            passive(node) else { return nil }
          return (name,kind)
        })
    }
    return LiveTabReadback.restoredField(afterPress:afterPress,selectedTarget:chrome.strip.selected == chrome.strip.target,
      role:role,subrole:subrole(focus),enabled:flag(kAXEnabledAttribute),focused:flag(kAXFocusedAttribute),
      bounds:rect(focus),document:document.bounds,inDocument:{
        LiveWebField.path(from:focus,to:document.area,parent:{ element($0,kAXParentAttribute) },group:{ group in
          guard pid(group) == owner, string(group,kAXRoleAttribute) == "AXGroup",
            let kind = subrole(group) else { return false }
          return !Policy.protectedRole("AXGroup",kind)
        }) != nil
      })
  }

  private func tabView(_ title: LiveTabTitle, view: UInt64, refreshed: Bool, browser: String,
    in t: WindowTarget, exempt: [CGRect], afterPress: Bool) -> TabView? {
    let state = latch.state()
    let owner = t.app.processIdentifier
    var idleField: LiveTabSource<AXUIElement>?
    let stamp = title.opensLink ? captureFrame : nil
    let opening = title.opensLink
    guard !state.1, state.2, t.app.isActive, !t.app.isTerminated, let launch = t.launch,
      t.app.launchDate == launch, ax.browser(t.app), rect(t.window) == t.frame,
      windowNumber(t.window) == t.windowID, string(t.window,kAXSubroleAttribute) == "AXStandardWindow",
      let windowTitle = string(t.window,kAXTitleAttribute), afterPress || windowTitle.utf16.elementsEqual(t.title.utf16),
      let focus = focusedElement(t), pid(focus) == owner, belongs(focus,to:t.window),
      let document = pageInfo(t,strictSurface:opening || afterPress).1,
      let chrome = ax.withDeadline(0.35,{
        LiveTabChrome.read(goal:opening ? nil : title,owner:owner,window:t.window,area:document.area,
          metrics:browser == "Brave")
      }),
      opening || afterPress || chrome.strip.target != chrome.strip.selected,
      ax.withDeadline(0.25,{
        LiveTabReadback.bounded(deadline:Thread.current.threadDictionary["axDeadline"] as? Double) {
          if !opening, !afterPress, string(focus,kAXRoleAttribute) == "AXComboBox" {
            idleField = LiveTabSource.read(focus,owner:owner,document:document)
            return idleField != nil
          }
          return self.tabFocus(focus,owner:owner,document:document,chrome:chrome,afterPress:afterPress,
            switchTitle:afterPress && !opening ? title : nil)
        }
      }),
      !exempt.contains(where:{ $0.intersects(chrome.button.frame) }),
      let fresh = pageInfo(t,strictSurface:opening || afterPress).1, document.matches(fresh), same(focusedElement(t),focus)
    else { return nil }
    let frame = chrome.button.frame
    guard LiveNativePointer.owns(CGPoint(x:frame.midX,y:frame.midY),in:t) else { return nil }
    var link: LiveTabLink<AXUIElement>?
    if opening {
      if !afterPress {
        guard let verified = tabLink(title,in:t,document:document,view:view,focus:focus,exempt:exempt)
        else { return nil }
        link = verified
      }
      guard stamp?.sameStream(as:captureFrame) == true, latch.state().0 == state.0,
        same(focusedElement(t),focus), let current = pageInfo(t,strictSurface:true).1,
        document.matches(current) else { return nil }
    }
    return TabView(title:title,view:view,refreshed:refreshed,browser:browser,exempt:exempt,
      epoch:state.0,chrome:chrome,focus:focus,idleField:idleField,document:document,link:link,stamp:stamp)
  }

  private func addressView(_ op: LiveBlankAddress, in t: WindowTarget, view: UInt64,
    refreshed: Bool, exempt: [CGRect]) -> LiveBlankTab? {
    let epoch = latch.state()
    guard !epoch.1, epoch.2, captureStarted, let stamp = captureFrame, ax.browser(t.app),
      let snapshot = ax.withDeadline(0.65,{
        LiveBlankTab.read(in:t,operation:op,view:view,epoch:epoch.0,stamp:stamp,refreshed:refreshed,exempt:exempt)
      }), LiveNativePointer.strictPermit(snapshot.point,in:t,matching:snapshot.bar.field) != nil,
      epoch == latch.state(), stamp.sameStream(as:captureFrame)
    else { return nil }
    return snapshot
  }

  private func observeAddress(_ op: LiveBlankAddress, in t: WindowTarget, view: UInt64, from: UInt64?,
    prior: LiveBlankTab?, staged: LiveBlankTab?, exempt: [CGRect]) -> String? {
    guard BrowserNavigation.verifiedBrowser(t.app) == op.browser,
      let seen = addressView(op,in:t,view:view,refreshed:from != nil,exempt:exempt) else { return nil }
    if let from {
      guard let prior, prior.view == from, !prior.refreshed, prior.matches(seen) else { return nil }
    } else if op.phase == .load {
      // The load observation can only consume the readback that followed
      // our own successful setter, never an independently typed URL.
      guard let staged, staged.matches(seen) else { return nil }
    }
    nativeAddress = seen
    observedWindowFrame = t.frame
    return "e" + String(seen.chrome.strip.selected + 1)
  }

  private func applyAddress(_ op: LiveBlankAddress, view: UInt64, id: String,
    checkDelivery: (Bool) throws -> Void) throws -> Bool? {
    let prior = nativeAddress
    nativeAddress = nil
    stagedAddress = nil
    guard let t = target, let approved = prior, let launch = t.launch, approved.refreshed,
      approved.view == view, op == approved.operation, let exempt = approved.checkedExempt
    else { throw LiveNotDelivered(code:"target_changed") }
    let owner = t.app.processIdentifier
    let attempt = LiveAddressAttempt()
    func open() throws {
      try checkDelivery(attempt.sent)
      try latch.check(id,epoch:approved.epoch)
      guard approved.stamp.sameStream(as:captureFrame) else { throw LiveNotDelivered(code:"frame_changed") }
    }
    func front() -> Bool {
      NSWorkspace.shared.frontmostApplication?.processIdentifier == owner && t.app.isActive
        && !t.app.isTerminated && t.app.launchDate == launch
    }
    func gate() throws {
      try Self.lastCheck(.foreground,stillOpen:open,targetInFront:front)
      guard windowNumber(t.window) == t.windowID, rect(t.window) == t.frame,
        same(element(AXUIElementCreateApplication(owner),kAXFocusedWindowAttribute),t.window)
      else { throw Refusal("target_changed") }
      try open()
    }
    func idle() -> Bool { Input.keyboardIdle(36) && Input.idlePointer() }
    func verify() throws {
      try gate()
      guard idle(), BrowserNavigation.verifiedBrowser(t.app) == op.browser,
        let next = addressView(op,in:t,view:view,refreshed:true,exempt:exempt),
        approved.matches(next) else { throw Refusal("target_changed") }
      try gate()
    }
    func recipient() -> Bool {
      ax.withDeadline(0.2,{ approved.recipient(in:t) })
    }
    func commit() throws {
      try open()
      guard let permit = LiveNativePointer.strictPermit(approved.point,in:t,matching:approved.bar.field)
      else { throw Refusal("target_changed") }
      try attempt.commit {
        try Self.finalRecipient(permit,id:id,latch:latch,epoch:approved.epoch,open:open,front:front,source:{
          self.ax.withDeadline(0.10,{
            approved.page.holds(op) && approved.chrome.selectedReady(owner:owner,window:t.window)
              && approved.bar.holds(op,in:t)
          })
        },idle:idle)
      }
    }
    do {
      try ax.verify(t)
      switch op.phase {
      case .stage:
        latch.beginAction(id)
        defer { latch.endAction(id) }
        try verify()
        guard recipient() else { throw Refusal("target_changed") }
        try commit()
        // A setter timeout is ambiguous. Never retry it or synthesize
        // keystrokes as a second route to the same field.
        guard AXUIElementSetAttributeValue(approved.bar.field,kAXValueAttribute as CFString,
          op.address as CFString) == .success else { throw Refusal("write_failed") }
        try gate()
        guard let next = op.load,
          let after = addressView(next,in:t,view:view,refreshed:true,exempt:exempt),
          approved.matches(after,staged:true) else { return nil }
        try gate()
        stagedAddress = after
        return true
      case .load:
        // Authentication completes before verify, recipient and commit.
        // The paired key-up is unconditional after the one targeted down.
        let input = Input(ax:ax,latch:latch,fullAccess:false)
        try input.focusedReturn(target:t,id:id,verify:verify,recipient:recipient,commit:commit)
        guard attempt.sent else { throw Refusal("target_changed") }
        typealias Load = (LiveWebView.Document,LiveTabChrome)
        let loaded = try LiveOpenedTab.confirm(check:gate,read:{ () -> LiveOpenedTab.Sample<Load> in
          guard let document = self.pageInfo(t,strictSurface:true).1 else { return .pending }
          guard document.page.address.utf8.elementsEqual(op.address.utf8),
            let chrome = self.ax.withDeadline(0.35,{
              LiveTabChrome.read(goal:nil,owner:owner,window:t.window,area:document.area,metrics:op.browser == "Brave")
            }), approved.chrome.loadedSameTab(chrome),
            let after = self.pageInfo(t,strictSurface:true).1, document.matches(after) else { return .conflict }
          return .loaded((document,chrome))
        },same:{ $0.0.matches($1.0) && $0.1.sameInventory($1.1) })
        try gate()
        return loaded ? true : nil
      }
    } catch { throw Self.settled(error,sent:attempt.sent,acting:false) }
  }

  func observeTab(_ title: LiveTabTitle, view: UInt64, from: UInt64?, exempt: [CGRect]) -> String? {
    let previous = nativeTab
    let prior = nativeAddress
    let staged = stagedAddress
    nativeResult = nil
    nativeQuery = nil
    submittedResults = nil
    nativeItem = nil
    nativeTab = nil
    nativeAddress = nil
    stagedAddress = nil
    nativeEdit = nil
    nativePlayer = nil
    documentMenu = nil
    webView = nil
    frozen = nil
    resolved = nil
    observedFocus = nil
    searchBinding = nil
    matchedTitle = nil
    table = ViewTable<AXUIElement>()
    if let op = title.address, let t = target {
      return observeAddress(op,in:t,view:view,from:from,prior:prior,staged:staged,exempt:exempt)
    }
    guard let t = target, captureStarted, let browser = BrowserNavigation.verifiedBrowser(t.app),
      let next = tabView(title,view:view,refreshed:from != nil,browser:browser,in:t,exempt:exempt,afterPress:false)
    else { return nil }
    if let from {
      guard let previous, !previous.refreshed, previous.view == from,
        previous.matches(next,afterPress:false) else { return nil }
    }
    nativeTab = next
    observedWindowFrame = t.frame
    // A view-scoped identifier only. The position is never used to act.
    return "e" + String(next.chrome.strip.target + 1)
  }

  private func tabLink(_ title: LiveTabTitle, in t: WindowTarget, document: LiveWebView.Document,
    view: UInt64, focus: AXUIElement, exempt: [CGRect]) -> LiveTabLink<AXUIElement>? {
    let read = projector.read(window:t.window,windowID:t.windowID,frame:t.frame,checkImage:true,requireWebArea:true)
    guard read.imageSafe, read.ax.frame == t.frame, read.ax.childSurfaces == 0,
      read.nodes.count < LiveObservationBuilder.maxElements else { return nil }
    let web = LiveWebView(view:view,document:document,nodes:read.nodes,responder:focus)
    func owned(_ node: AXUIElement) -> Bool {
      pid(node) == t.app.processIdentifier && self.belongs(node,to:t.window) && !self.protectedElement(node)
        && LiveWebView.topDocument(node,is:document.area)
    }
    let results = title.source == .results ? resultList(web,nodes:read.nodes,in:t) : nil
    guard let link = LiveTabLink(title,origin:document.page,bounds:document.bounds,nodes:read.nodes,
      results:results,proof:{ web.links[$0] },safe:owned),
      !exempt.contains(where:{ $0.intersects(link.frame) }) else { return nil }
    do {
      try Self.confirmLink(read:{ self.linkHit(link.handle,at:link.point,in:t) },
        settle:{ Thread.sleep(forTimeInterval:0.055) },validate:{
          guard LiveNativePointer.owns(link.point,in:t), self.linkHolds(link,document:document,in:t)
          else { throw Refusal("target_changed") }
        })
      return link
    } catch { return nil }
  }

  private func linkHolds(_ link: LiveTabLink<AXUIElement>, document: LiveWebView.Document,
    in t: WindowTarget) -> Bool {
    let node = link.handle
    if let results = link.results {
      guard results.holds(in:document,owner:t.app.processIdentifier) else { return false }
    }
    guard pid(node) == t.app.processIdentifier, belongs(node,to:t.window),
      rect(node) == link.frame, LiveWebView.topDocument(node,is:document.area),
      attr(document.area,"AXLoaded") as? Bool == true,
      LiveWebView.address(document.area)?.absoluteString.utf8.elementsEqual(document.page.address.utf8) == true,
      actions(node) == link.actions else { return false }
    let current = Self.liveRead(node)
    return current.readable && !current.secure && current.role == "AXLink"
      && Self.exactHolds(link.exact,current.exact)
      && LiveWebView.address(node)?.absoluteString.utf8.elementsEqual(link.address) == true
      && linkHit(node,at:link.point,in:t) == .exact
  }

  private func openLink(_ approved: TabView, in t: WindowTarget, id: String,
    checkDelivery: (Bool) throws -> Void) throws -> Bool? {
    guard approved.title.opensLink, let link = approved.link, let stamp = approved.stamp,
      approved.idleField == nil, let launch = t.launch else { throw LiveNotDelivered(code:"target_changed") }
    let owner = t.app.processIdentifier
    var sent = false
    latch.beginAction(id)
    defer { latch.endAction(id) }
    func open() throws {
      try checkDelivery(sent)
      try self.latch.check(id,epoch:approved.epoch)
      guard stamp.sameStream(as:self.captureFrame) else { throw Refusal("stale") }
    }
    func front() -> Bool {
      NSWorkspace.shared.frontmostApplication?.processIdentifier == owner && t.app.isActive
        && !t.app.isTerminated && t.app.launchDate == launch
    }
    func gate() throws {
      try Self.lastCheck(.foreground,stillOpen:open,targetInFront:front)
      guard windowNumber(t.window) == t.windowID, rect(t.window) == t.frame,
        same(element(AXUIElementCreateApplication(owner),kAXFocusedWindowAttribute),t.window)
      else { throw Refusal("target_changed") }
      try open()
    }
    func read(_ after: Bool) -> TabView? {
      tabView(approved.title,view:approved.view,refreshed:true,browser:approved.browser,in:t,
        exempt:approved.exempt,afterPress:after)
    }
    do {
      try gate()
      guard BrowserNavigation.verifiedBrowser(t.app) == approved.browser, Input.idlePointer()
      else { throw Refusal("target_changed") }
      let input = Input(ax:ax,latch:latch,fullAccess:false)
      try input.openActiveTab(at:link.point,target:t,id:id) {
        try gate()
        guard let fresh = read(false), approved.matches(fresh,afterPress:false),
          let chrome = ax.withDeadline(0.35,{
            LiveTabChrome.read(goal:nil,owner:owner,window:t.window,area:approved.document.area,
              metrics:approved.browser == "Brave")
          }), approved.chrome.sameInventory(chrome) else { throw Refusal("target_changed") }
        // Tab-strip inspection can block while a page inserts another
        // result or a duplicate title at the same URL. A reread of just
        // the previous handles cannot prove current membership.
        if link.results != nil {
          try gate()
          guard self.tabLink(approved.title,in:t,document:approved.document,view:approved.view,
            focus:approved.focus,exempt:approved.exempt) == link else { throw Refusal("target_changed") }
        }
        guard let permit = LiveNativePointer.permit(link.point,in:t) else { throw Refusal("target_changed") }
        try gate()
        guard Input.idlePointer(), same(focusedElement(t),approved.focus),
          self.tabFocus(approved.focus,owner:owner,document:approved.document,chrome:chrome,afterPress:false),
          self.linkHolds(link,document:approved.document,in:t) else { throw Refusal("target_changed") }
        try Self.finalRecipient(permit,id:id,latch:latch,epoch:approved.epoch,open:open,
          front:front,source:{ link.results?.inventory.current() ?? (approved.title.source == nil) },
          idle:{ Input.idlePointer() })
        sent = true
      }
      guard sent else { throw Refusal("target_changed") }
      let verified = try LiveOpenedTab.confirm(check:gate,read:{ () -> LiveOpenedTab.Sample<TabView> in
        guard let next = read(true) else { return .pending }
        if approved.matches(next,afterPress:true) { return .loaded(next) }
        if approved.document.matches(next.document), approved.chrome.sameInventory(next.chrome) {
          return .pending
        }
        return .conflict
      },same:{ $0.matches($1,afterPress:false) })
      try gate()
      return verified ? true : nil
    } catch { throw Self.settled(error,sent:sent,acting:false) }
  }

  private func switchTab(_ title: LiveTabTitle, view: UInt64, id: String,
    checkDelivery: (Bool) throws -> Void) throws -> Bool? {
    if let op = title.address { return try applyAddress(op,view:view,id:id,checkDelivery:checkDelivery) }
    guard let t = target, let approved = nativeTab, approved.view == view,
      approved.title == title, approved.refreshed else { throw LiveNotDelivered(code:"target_changed") }
    nativeTab = nil
    nativeAddress = nil
    stagedAddress = nil
    if title.opensLink {
      return try openLink(approved,in:t,id:id,checkDelivery:checkDelivery)
    }
    let attempt = LiveDocumentAttempt()
    latch.beginAction(id)
    defer { latch.endAction(id) }
    func gate() throws {
      try Self.lastCheck(.foreground,stillOpen:{ try checkDelivery(attempt.sent); try self.latch.check(id,epoch:approved.epoch) },
        targetInFront:{ NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier })
    }
    func read(_ after: Bool) -> TabView? {
      tabView(title,view:view,refreshed:true,browser:approved.browser,in:t,exempt:approved.exempt,afterPress:after)
    }
    do {
      try gate()
      guard BrowserNavigation.verifiedBrowser(t.app) == approved.browser,
        let now = read(false), approved.matches(now,afterPress:false),
        LiveNativePointer.owns(CGPoint(x:now.chrome.button.frame.midX,y:now.chrome.button.frame.midY),in:t),
        let current = pageInfo(t).1, current.matches(now.document),
        ax.withDeadline(0.25,{
          LiveTabReadback.bounded(deadline:Thread.current.threadDictionary["axDeadline"] as? Double) {
            let owner = t.app.processIdentifier
            if let field = now.idleField {
              guard field == LiveTabSource.read(now.focus,owner:owner,document:current) else { return false }
            } else {
              guard self.tabFocus(now.focus,owner:owner,document:current,chrome:now.chrome,afterPress:false)
              else { return false }
            }
            return now.chrome.ready(owner:owner,window:t.window)
          }
        }),
        same(focusedElement(t),now.focus), windowNumber(t.window) == t.windowID, rect(t.window) == t.frame
      else { throw Refusal("target_changed") }
      try attempt.set(gate:gate) {
        AXUIElementPerformAction(now.chrome.button.handle,kAXPressAction as CFString)
      }
      guard try LiveTabReadback.verify(check:gate,read:{
        guard let next = read(true) else { return .pending }
        if approved.matches(next,afterPress:true) { return .selected }
        return approved.matches(next,afterPress:false) ? .pending : .conflict
      }) else { throw Refusal("target_changed") }
      return true
    } catch { throw Self.settled(error,sent:attempt.sent,acting:false) }
  }
}

extension LiveHelperBackend {
  private struct ItemView {
    let request: LiveItemRequest
    let view, epoch: UInt64
    let capture: LiveCapture.ReadStamp
    let list: LiveItemReader.List
    let directory: LiveDirectoryRevision?
    let directoryHit: LiveItemReader.DirectoryHit?
    let field: CGRect
    let editor: LiveItemEditor?
    let refreshed: Bool
    var exempt: [CGRect]
    var checked = false
  }

  private func itemList(_ t: WindowTarget) -> LiveItemReader.List? {
    ax.withDeadline(0.50) {
      guard let end = Thread.current.threadDictionary["axDeadline"] as? Double,
        let list = LiveItemReader.read(t), ProcessInfo.processInfo.systemUptime < end
      else { return nil }
      return list
    }
  }

  /// Keep the native handles in this helper. Only an opaque, view-bound
  /// reference can go back to the Host, never a model or general click.
  func observeItem(_ item: LiveItemRequest, view: UInt64, from: UInt64?, exempt: [CGRect]) -> String? {
    let previous = nativeItem
    nativeItem = nil
    clearForDocumentWindow()
    namedWindow = nil
    searchSource = nil
    nativeSearch = nil
    nativeResult = nil
    nativeQuery = nil
    submittedResults = nil
    let state = latch.state()
    guard !state.1, state.2, let t = target, let stamp = captureFrame,
      let list = itemList(t) else { return nil }
    let editor: LiveItemEditor?
    let index: Int
    let field: CGRect
    var directory: LiveDirectoryRevision?
    var directoryHit: LiveItemReader.DirectoryHit?
    if item.action == .createFolder {
      guard let proof = LiveFolderCreation.proof(item,in:list),
        let anchor = ax.withDeadline(0.25,{
          LiveItemReader.creationField(list,request:item,in:t,exempt:exempt)
        }), let hit = ax.withDeadline(0.25,{
          LiveItemReader.creationHit(list,request:item,in:t,field:anchor,exempt:exempt)
        }), ax.withDeadline(0.25,{
          LiveItemReader.creationPermit(list,request:item,in:t,anchor:hit,exempt:exempt) != nil
        }) else { return nil }
      directoryHit = hit
      field = anchor
      directory = proof
      index = list.rows.count // container reference outside the set of existing rows
      editor = nil
    } else {
      guard let i = list.target(item),
        ax.withDeadline(0.25,{ LiveItemReader.ready(list,request:item,in:t,exempt:exempt) }) else { return nil }
      index = i
      field = list.rows[i].field
      if item.action == .openDocument {
        guard let match = LiveItemEditor.resolve(item,selection:list.rows[i].location) else { return nil }
        editor = match
      } else { editor = nil }
    }
    if let from {
      guard let previous, !previous.refreshed, previous.request == item, previous.view == from,
        previous.list == list, previous.field == field, previous.directory == directory,
        previous.directoryHit == directoryHit, previous.editor == editor,
        previous.epoch == state.0, previous.capture.sameStream(as:stamp)
      else { return nil }
    }
    guard LiveNativePointer.owns(CGPoint(x:field.midX,y:field.midY),in:t),
      stamp.sameStream(as:captureFrame), latch.state().0 == state.0 else { return nil }
    nativeItem = ItemView(request:item,view:view,epoch:state.0,capture:stamp,list:list,
      directory:directory,directoryHit:directoryHit,field:field,editor:editor,refreshed:from != nil,exempt:exempt)
    observedWindowFrame = t.frame
    return "e" + String(index+1)
  }

  private func applyItem(_ request: LiveItemRequest, view: UInt64, id: String,
    checkDelivery: (Bool) throws -> Void) throws -> Bool? {
    let candidate = nativeItem
    nativeItem = nil
    guard let t = target, let approved = candidate, approved.refreshed, approved.checked,
      approved.view == view, approved.request == request
    else { throw LiveNotDelivered(code:"target_changed") }
    let creation = approved.directory.map { LiveFolderCreation(approved:$0) }
    let attempt = LiveItemAttempt()
    let transfer = LiveItemTransfer<LiveItemEditor.Destination>()
    latch.beginAction(id)
    defer { latch.endAction(id) }
    func front() -> Bool {
      t.app.isActive && !t.app.isTerminated && t.app.launchDate == t.launch &&
        NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier
    }
    func check() throws {
      guard approved.capture.sameStream(as:captureFrame) else { throw LiveNotDelivered(code:"frame_changed") }
      try checkDelivery(attempt.sent || transfer.sent || creation?.sent == true)
      try latch.check(id,epoch:approved.epoch)
    }
    func gate() throws {
      try Self.lastCheck(.foreground,stillOpen:check,targetInFront:front)
    }
    do {
      try gate()
      guard let latest = itemList(t), latest == approved.list else { throw Refusal("target_changed") }
      try gate()
      if request.action == .createFolder {
        guard let creation, let anchor = approved.directoryHit, anchor.field == approved.field
        else { throw LiveNotDelivered(code:"target_changed") }
        var finalPermit: LiveNativePointer.Permit?
        let confirmed = try creation.perform(request,in:latest,authorize:{ current in
          guard let permit = ax.withDeadline(0.20,{
            LiveItemReader.creationPermit(latest,request:request,in:t,anchor:anchor,exempt:approved.exempt)
          }) else { throw LiveNotDelivered(code:"target_changed") }
          try Self.finalRecipient(permit,id:id,latch:latch,epoch:approved.epoch,open:check,front:front,source:{
            ax.withDeadline(0.10) {
              LiveItemReader.read(t) == latest &&
                LiveItemReader.creationPermit(latest,request:request,in:t,anchor:anchor,exempt:approved.exempt) != nil &&
                current() && LiveItemReader.focusedAndEmpty(latest,in:t) && permit.holds()
            }
          },idle:{ Input.idlePointer() })
          finalPermit = permit
        },check:gate,seal:{
          // Only the in-process cancellation and time checks remain
          // after the final descriptor read. Never repeat AX routing.
          try check()
          guard finalPermit?.onTime() == true else { throw LiveNotDelivered(code:"target_changed") }
          try latch.check(id,epoch:approved.epoch)
        },read:{ self.itemList(t) })
        guard confirmed else { throw Refusal("target_changed") }
        try gate()
        return true
      }
      guard let index = latest.target(request) else { throw LiveNotDelivered(code:"target_changed") }
      let row = latest.rows[index]
      let point = CGPoint(x:row.field.midX,y:row.field.midY)
      if request.action == .openDocument {
        guard let editor = approved.editor, editor.file.location == row.location else {
          throw Refusal("target_changed")
        }
        return try LiveItemOpening.perform(transfer,editor:editor,request:request,source:t,list:latest,
          exempt:approved.exempt,ax:ax,latch:latch,id:id,epoch:approved.epoch,check:check)
      }
      guard let permit = LiveNativePointer.permit(point,in:t) else { throw Refusal("target_changed") }
      let selected = [row.row] as CFArray
      func last() throws {
        if attempt.sent { try gate(); return }
        try Self.finalRecipient(permit,id:id,latch:latch,epoch:approved.epoch,open:check,
          front:front,source:{
            ax.withDeadline(0.10) {
              LiveItemReader.ready(latest,request:request,in:t,exempt:approved.exempt)
            }
          },idle:{ Input.idlePointer() })
      }
      let reply = try attempt.invoke(check:last) {
        switch request.action {
        case .select:
          return AXUIElementSetAttributeValue(latest.outline,"AXSelectedRows" as CFString,selected)
        case .openFolder:
          return AXUIElementPerformAction(row.label,"AXOpen" as CFString)
        case .openDocument, .createFolder:
          return .actionUnsupported
        }
      }
      guard try latest.confirmEffect(request,sourceID:t.windowID,reply:reply,check:gate,read:{
        self.ax.withDeadline(0.50) {
          guard let end = Thread.current.threadDictionary["axDeadline"] as? Double,
            let result = LiveItemReader.effect(t,original:latest,request:request),
            ProcessInfo.processInfo.systemUptime < end else { return nil }
          return result
        }
      }) else { throw Refusal("target_changed") }
      try gate()
      return true
    } catch { throw Self.settled(error,sent:attempt.sent || transfer.sent || creation?.sent == true,acting:false) }
  }
}

extension LiveHelperBackend {
  /// No keyboard emulation, pasteboard, selection retry or synthetic Return.
  /// A document window ref has no authority over the general view table.
  private func clearForDocumentWindow() {
    nativeResult = nil
    nativeQuery = nil
    submittedResults = nil
    nativeEdit = nil
    nativeItem = nil
    nativeTab = nil
    nativeAddress = nil
    stagedAddress = nil
    documentMenu = nil
    nativePlayer = nil
    pageTracker.reset()
    webView = nil
    matchedTitle = nil
    searchBinding = nil
    resolved = nil
    frozen = nil
    observedFocus = nil
    lastElementCount = -1
    lastEdit = nil
    table = ViewTable<AXUIElement>()
  }

  private func documentProof(_ name: LiveDocumentName, front: WindowTarget) -> LiveDocumentWindow.Proof? {
    let state = latch.state()
    guard !state.1, state.2, front.launch != nil, !ax.browser(front.app), !ElectronAccess.bundled(front.app)
    else { return nil }
    let proof = ax.withDeadline(0.6) {
      LiveDocumentWindow.proof(name,front:front,epoch:state.0,projector:projector)
    }
    let after = latch.state()
    guard !after.1, after.2, after.0 == state.0 else { return nil }
    return proof
  }

  func locateDocument(_ operation: LiveDocumentOperation, view: UInt64, from: UInt64?, exempt: [CGRect]) -> Bool? {
    let previous = namedWindow
    namedWindow = nil
    clearForDocumentWindow()
    guard operation.kind == .focus, let name = operation.name, let t = target,
      let continuity = captureContinuity, let proof = documentProof(name,front:t), continuity == captureContinuity
    else { return nil }
    let focused = proof.destination.windowID == t.windowID
    if let from {
      guard let previous, previous.view == from, !previous.refreshed, !previous.ready, !focused,
        previous.proof.matches(proof,raised:false) else { return nil }
    }
    observedWindowFrame = t.frame
    namedWindow = NamedWindow(view:view,proof:proof,ready:focused,refreshed:from != nil)
    return focused
  }

  private func raiseDocument(_ operation: LiveDocumentOperation, view: UInt64, id: String,
    checkDelivery: (Bool) throws -> Void) throws -> Bool? {
    let request = namedWindow
    namedWindow = nil
    guard let t = target, let old = capture, let continuity = captureContinuity,
      let request, request.view == view, request.refreshed, !request.ready, operation.kind == .focus,
      let name = operation.name, request.proof.name == name, request.proof.source == t.windowID,
      request.proof.destination.windowID != t.windowID, let nextGeneration = streams.reserveGeneration()
    else { throw LiveNotDelivered(code:"target_changed") }
    let approved = request.proof, destination = approved.destination
    let owner = t.app.processIdentifier, root = AXUIElementCreateApplication(owner)
    let attempt = LiveDocumentAttempt()
    latch.beginAction(id)
    defer { latch.endAction(id) }
    func gate() throws {
      try Self.lastCheck(.foreground,stillOpen:{
        try checkDelivery(attempt.sent)
        try self.latch.check(id,epoch:approved.epoch)
        guard self.capture === old, old.continuity == continuity else { throw Refusal("frame_changed") }
      },targetInFront:{
        t.app.isActive && !t.app.isTerminated && t.app.launchDate == t.launch &&
          NSWorkspace.shared.frontmostApplication?.processIdentifier == owner
      })
    }
    func checkDestination() throws {
      try gate()
      guard same(element(root,kAXFocusedWindowAttribute),destination.window),
        same(element(root,kAXFocusedUIElementAttribute),approved.field),
        windowNumber(destination.window) == destination.windowID else { throw Refusal("target_changed") }
      try gate()
    }
    do {
      try gate()
      guard let current = documentProof(name,front:t), approved.matches(current,raised:false),
        approved.stillPresent()
      else { throw Refusal("target_changed") }
      try attempt.set(gate:gate) {
        AXUIElementPerformAction(destination.window,kAXRaiseAction as CFString)
      }
      try LiveDocumentWindow.waitForRaise(read:{ limit in
        guard let window = LiveDocumentWindow.focused(root,kAXFocusedWindowAttribute,until:limit) else { return .other }
        if CFEqual(window,destination.window) { return .destination }
        return CFEqual(window,t.window) &&
          same(LiveDocumentWindow.focused(root,kAXFocusedUIElementAttribute,until:limit),approved.responder)
          ? .source : .other
      },check:gate)
      guard let focused = documentProof(name,front:destination), approved.matches(focused,raised:true)
      else { throw Refusal("target_changed") }
      try checkDestination()
      let next = LiveCapture(windowID:destination.windowID,generation:nextGeneration,
        expectedOwner:owner,documentOnly:true)
      guard streams.stage(next,replacing:old) else { throw Refusal("capture_unavailable") }
      defer { streams.discard(next) }
      try checkDestination()
      guard try streams.awaitFirstFrame(next,check:checkDestination),
        let pinned = documentProof(name,front:destination), focused.matches(pinned,raised:false)
      else { throw Refusal("target_changed") }
      try checkDestination()
      guard streams.promote(next,replacing:old,continuity:continuity),
        capture === next, next.continuity == 0 else {
        streams.retire()
        captureStarted = false
        throw Refusal("capture_unavailable")
      }
      // Do not rebind the app or restart the takeover latch. Only the
      // captured window has changed. A new approval is required for input.
      clearForDocumentWindow()
      target = destination
      observedWindowFrame = destination.frame
      lastTitle = destination.title
      namedWindow = NamedWindow(view:view,proof:pinned,ready:true,refreshed:false)
      return true
    } catch { throw Self.settled(error,sent:attempt.sent,acting:false) }
  }

  private func documentPlan(_ operation: LiveDocumentOperation, view: UInt64, in t: WindowTarget)
    -> (EditScene,LiveDocumentPlan)? {
    guard let edit = nativeEdit, edit.kind == "document", edit.view == view,
      let value = edit.scene.field.value,
      canEditDocument(edit.scene,in:t,operation:operation),
      let plan = operation.resolve(value:value,selection:edit.scene.selection) else { return nil }
    return (edit.scene,plan)
  }

  func documentReady(_ operation: LiveDocumentOperation, view: UInt64, from: UInt64?) -> Bool {
    guard let t = target else { return false }
    if let edit = nativeEdit, edit.kind == "draft_cursor" {
      return edit.view == view && operation.draftPlan(edit.scene) != nil
    }
    if let heading = operation.heading {
      let prior = namedWindow
      namedWindow = nil
      guard operation.kind == .replaceLine, let (scene,_) = documentPlan(operation,view:view,in:t),
        let name = heading.focusedName(scene.document,text:scene.field.value),
        let current = documentProof(name,front:t), current.source == current.destination.windowID,
        current.epoch == scene.epoch, CFEqual(current.field,scene.field.handle),
        scene.document == current.inventory.file.address, let value = scene.field.value,
        current.original.matches(value,scene.selection) else { return false }
      if let from {
        guard let prior, prior.view == from, prior.ready, !prior.refreshed,
          prior.proof.matches(current,raised:false) else { return false }
      }
      namedWindow = NamedWindow(view:view,proof:current,ready:true,refreshed:from != nil)
      return true
    }
    if let name = operation.name {
      let located = namedWindow
      namedWindow = nil
      guard operation.kind == .append, let located, located.ready, !located.refreshed,
        from == nil || located.view == from, located.proof.name == name,
        let (scene,_) = documentPlan(operation,view:view,in:t),
        let current = documentProof(name,front:t), located.proof.matches(current,raised:false),
        current.source == current.destination.windowID, scene.epoch == current.epoch,
        CFEqual(current.field,scene.field.handle), scene.document == current.inventory.file.address,
        let value = scene.field.value, current.original.matches(value,scene.selection) else { return false }
      namedWindow = NamedWindow(view:view,proof:current,ready:true,refreshed:from != nil)
      return true
    }
    namedWindow = nil
    if let command = operation.menu {
      guard let edit = nativeEdit, edit.kind == "document", edit.view == view,
        canReturn(edit.scene,in:t),
        let menu = LiveDocumentMenu.read(command,owner:t.app.processIdentifier,window:t.window)
      else { return false }
      if let from {
        guard let previous = documentMenu, !previous.refreshed, previous.view == from, previous.menu.matches(menu)
        else { return false }
      }
      documentMenu = (view,menu,from != nil)
      return true
    }
    return documentPlan(operation,view:view,in:t) != nil
  }

  private func applyDraftCursor(_ operation: LiveDocumentOperation, view: UInt64, id: String,
    checkDelivery: (Bool) throws -> Void) throws -> Bool? {
    guard let t = target, let edit = nativeEdit, edit.view == view, edit.kind == "draft_cursor",
      let binding = edit.scene.binding, let original = edit.scene.field.value,
      let plan = operation.draftPlan(edit.scene), let text = plan.replacement
    else { throw LiveNotDelivered(code:"target_changed") }
    nativeEdit = nil
    lastEdit = .unproven(view)
    let field = edit.scene.field.handle
    let input = Input(ax:ax,latch:latch,fullAccess:false)
    latch.beginAction(id)
    defer { latch.endAction(id) }
    var sent = false
    func gate() throws {
      try Self.lastCheck(.foreground,stillOpen:{
        try checkDelivery(sent)
        try self.latch.check(id,epoch:edit.scene.epoch)
      },targetInFront:{ NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier })
    }
    func inspect() throws -> ApexDriver.State {
      try gate()
      guard same(focusedElement(t),field), let state = LiveFocusedEdit.read(field,binding:binding)
      else { throw Refusal("field_focus_changed") }
      return state
    }
    do {
      let driver = try ApexDriver(["snapshot":"live","element":1,"text":text])
      try ApexDriver.State(value:original,selection:plan.range).validateDispatch(inspect())
      try driver.append(original:original,inspect:inspect,post:{ key,expected in
        guard case .text(let units) = key else { throw Refusal("return_not_allowed") }
        try input.draftText(units,pid:t.app.processIdentifier,verify:{
          guard self.ownsEditor(edit.scene,window:t,exempt:edit.exempt) else { throw Refusal("field_changed") }
        },recipient:{
          guard same(element(AXUIElementCreateApplication(t.app.processIdentifier),kAXFocusedWindowAttribute),t.window)
          else { throw Refusal("field_focus_changed") }
          try expected.validateDispatch(inspect())
        },commit:{
          try gate()
          sent = true
        })
      })
      guard sent, ownsEditor(edit.scene,window:t,exempt:edit.exempt),
        try inspect().matches(plan.result,plan.caret) else { return nil }
      try gate()
      return true
    } catch { throw Self.settled(error,sent:sent,acting:false) }
  }

  private func applyDocument(_ operation: LiveDocumentOperation, view: UInt64, id: String,
    checkDelivery: (Bool) throws -> Void) throws -> Bool? {
    if operation.kind == .focus {
      return try raiseDocument(operation,view:view,id:id,checkDelivery:checkDelivery)
    }
    if let edit = nativeEdit, edit.kind == "draft_cursor" {
      return try applyDraftCursor(operation,view:view,id:id,checkDelivery:checkDelivery)
    }
    let located = namedWindow
    namedWindow = nil
    let replacingSelection = operation.kind == .replaceSelection
    guard let t = target, let edit = nativeEdit, edit.kind == "document", edit.view == view,
      let value = edit.scene.field.value,
      canEditDocument(edit.scene,in:t,operation:operation)
    else { throw LiveNotDelivered(code:"target_changed") }
    let scene = edit.scene
    let approved = documentMenu
    let destination: LiveDocumentWindow.Proof?
    if operation.kind == .append || operation.kind == .replaceLine {
      let requested = operation.kind == .append ? operation.name : operation.heading?.focusedName(scene.document,text:value)
      guard let name = requested, let located, located.ready, located.refreshed, located.view == view,
        located.proof.name == name, located.proof.epoch == scene.epoch, located.proof.source == t.windowID,
        CFEqual(located.proof.field,scene.field.handle), located.proof.original.matches(value,scene.selection)
      else { throw LiveNotDelivered(code:"target_changed") }
      destination = located.proof
    } else { destination = nil }
    documentMenu = nil
    nativeEdit = nil
    let field = scene.field.handle
    let attempt = LiveDocumentAttempt()
    latch.beginAction(id)
    defer { latch.endAction(id) }
    func gate() throws {
      try Self.lastCheck(.foreground,stillOpen:{ try checkDelivery(attempt.sent); try self.latch.check(id,epoch:scene.epoch) },
        targetInFront:{ NSWorkspace.shared.frontmostApplication?.processIdentifier == t.app.processIdentifier })
    }
    func check(_ text: String, _ range: NSRange) throws {
      try gate()
      if let destination {
        guard let inventory = self.ax.withDeadline(0.4,{ LiveDocumentWindow.inventory(destination.name,front:t) }),
          destination.inventory.matches(inventory), inventory.selected.id == t.windowID,
          LiveEditDocument.read(field,window:t.window,operation:"document") == inventory.file.address
        else { throw Refusal("target_changed") }
      }
      guard self.ownsEditor(scene,window:t,exempt:edit.exempt),
        LiveEditDocument.quiet(window:t.window,field:field) else { throw Refusal("field_changed") }
      if replacingSelection {
        guard selectedTextSettable(field) else { throw Refusal("field_changed") }
      } else {
        guard let selected = string(field,kAXSelectedTextAttribute),
          range.length == 0 ? selected.isEmpty : LiveEditDocument.selected(text,range:range,read:selected)
        else { throw Refusal("field_changed") }
      }
      guard let live = LiveFocusedEdit.read(field,proveSelection:operation.requiresSingleRange),
        live.matches(text,range) else { throw Refusal("field_changed") }
      if let destination, destination.name.windowCount != nil || operation.heading != nil {
        try LiveDocumentWindow.confirmEditor(value:text,range:range,gate:gate,members:destination.stillPresent) {
          self.ax.withDeadline(0.08,{ LiveFocusedEdit.read(field,proveSelection:true) })
        }
      } else { try gate() }
    }
    func set(_ key: String, _ object: CFTypeRef) throws {
      try attempt.set(gate:gate) { AXUIElementSetAttributeValue(field,key as CFString,object) }
    }
    do {
      if let command = operation.menu {
        try gate()
        guard let approved, approved.refreshed, approved.view == view, approved.menu.command == command
        else { throw Refusal("target_changed") }
        guard let current: LiveDocumentMenu = try LiveDocumentMenu.resolve(checkDocument:{
          try check(value,scene.selection)
        }, refresh:{
          let current = LiveDocumentMenu.read(command,owner:t.app.processIdentifier,window:t.window)
          return approved.menu.matches(current) ? current : nil
        }, stillFocused:{
          same(self.focusedElement(t),field) && LiveEditDocument.read(field,window:t.window,operation:"document") == scene.document
            && LiveEditDocument.quiet(window:t.window,field:field)
            && LiveFocusedEdit.read(field)?.matches(value,scene.selection) == true
        }, ready:{ $0.readyToPress() }) else { throw Refusal("target_changed") }
        try attempt.set(gate:gate) {
          AXUIElementPerformAction(current.item,kAXPressAction as CFString)
        }
        // A successful AXPress does not prove a historical buffer or an
        // on-disk write. Consume the one effect without claiming either.
        return nil
      }
      guard let plan = operation.resolve(value:value,selection:scene.selection)
        else { throw Refusal("target_changed") }
      return try plan.apply(check:{ range in
        if replacingSelection {
          // No staging selection is authorized. The original range and
          // complete scene must still be present after approval.
          guard range == scene.selection, let (now,_,_) = self.readEditor(t,kind:"document",exempt:edit.exempt),
            scene.matches(now,same:Self.identical) else { throw Refusal("field_changed") }
        } else if range.length > 0 || plan.moveToEnd {
          // Only our selection may differ, even when it is the final effect.
          guard let (now,_,_) = self.readEditor(t,kind:"document",exempt:edit.exempt),
            scene.matches(now,afterSelecting:range,same:Self.identical) else { throw Refusal("field_changed") }
        }
        try check(value,range)
      }, select:{ range in
        guard !replacingSelection else { throw Refusal("field_changed") }
        if operation.heading != nil {
          guard let (now,_,_) = self.readEditor(t,kind:"document",exempt:edit.exempt),
            scene.matches(now,same:Self.identical) else { throw Refusal("field_changed") }
        }
        var r = CFRange(location:range.location,length:range.length)
        guard let data = AXValueCreate(.cfRange,&r) else { throw Refusal("selection_failed") }
        try check(value,scene.selection)
        try set(kAXSelectedTextRangeAttribute,data)
      }, write:{ replacement in
        try set(kAXSelectedTextAttribute,replacement as CFString)
      }, verify:{ expected, range in
        try check(expected,range)
        if operation.requiresSingleRange { try check(expected,range) }
        return true
      })
    } catch { throw Self.settled(error,sent:attempt.sent,acting:false) }
  }
}
#endif
