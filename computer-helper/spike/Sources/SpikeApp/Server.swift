import AppKit
import Darwin
import SpikeCore

final class ClientSession {
  let latch = Latch()
  var token: String?
  var target = ""
  /// The last screenshot's pixel mapping and the window it showed.
  var imageScope: ScreenshotScope?
  var imageTarget: WindowTarget?
  /// The last read_screen, whose numbered elements `click`, `scroll` and `type_text` can name.
  var snapshot: Snapshot?
  var entryEpoch: UInt64?
  func read(_ ax: Accessibility, _ target: WindowTarget) -> Snapshot {
    entryEpoch = latch.state().0
    let reading = ax.read(target)
    snapshot = reading
    return reading
  }
  func clearObservations() { imageScope = nil; imageTarget = nil; snapshot = nil; entryEpoch = nil }
  /// The bot chose Deck's own browser. Guarded by the server's `activeLock`.
  var usingBrowser = false
}
final class Server {
  let ax = Accessibility()
  var latch: Latch { activeState.latch }
  static func sessionAvailable() -> Bool {
    guard let session = CGSessionCopyCurrentDictionary() as? [String: Any],
      session[kCGSessionOnConsoleKey as String] as? Bool == true,
      session[kCGSessionLoginDoneKey as String] as? Bool == true else { return false }
    return session["CGSSessionScreenIsLocked"] as? Bool != true
  }
  let turns: TurnRegistry
  /// Where finished action traces go; nil (no tracing) unless the Dev-channel switch is on.
  let traceSink: ActionTraceSink?
  init(turns: TurnRegistry = TurnRegistry(sessionAvailable: Server.sessionAvailable), traceSink: ActionTraceSink? = nil,
    electron: ElectronAccess = ElectronAccess()) {
    self.turns = turns
    self.traceSink = traceSink
    self.electron = electron
  }
  let promptsDisplay = AppPromptsDisplay()
  let browser = BrowserBroker()
  let electron: ElectronAccess
  lazy var activity = ActivityTap(latch)
  var input: Input { Input(ax: ax, latch: latch, fullAccess: turns.isFullAccess(activeState.token), trace: activeTrace) }
  let queue = DispatchQueue(label: "unified-computer.actions")
  let lease = ActionLease()
  let output = NSLock()
  #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
  let driver = DriverRegistry()
  #endif
  let activeLock = NSLock()
  var activeID: String?
  var activeState = ClientSession()
  /// The running action's trace, nil when tracing is off. Only touched on the action queue, like `activeState`.
  var activeTrace: ActionTrace?
  var snapshot: Snapshot? { get { activeState.snapshot } set { activeState.snapshot = newValue } }
  var fd: Int32 = -1
  var showDialog: (() -> Void)?
  var showSetup: (() -> Void)?
  func checkProofHost() throws {
    try turns.check(activeState.token)
    if !activeState.target.isEmpty, let token = activeState.token {
      let identity = try turns.identity(activeState.target, token: token)
      let app = try ax.running(activeState.target)
      try identity.validate(app)
      latch.setTarget(app.processIdentifier)
      electron.ensure(app, token: token)
    }
  }
  func startIsolatedRun() -> Bool { false } // Session authority always comes from the signed daemon.
  /// `takeover` also holds new turns back until the away-mode lock is confirmed.
  /// Returns `true` when no tracked mouse/keyboard press or claimed release remains in flight.
  @discardableResult
  func stopIsolatedRun(takeover: Bool = false, screenLocked: Bool = false) -> Bool {
    #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
    driver.stop(reason: takeover || screenLocked ? .screenLockOrAway : .sessionEnded)
    #endif
    // End the turns before letting go of anything they hold (review of a40dba3c). An action already past its
    // turn check then finds its token dead when it reaches an app's page switch or the lease, and gives back
    // what it takes. Let go of first, the switch could be turned back on for a turn about to end, and stay on.
    let stopped = takeover ? turns.takeover() : turns.stopAll()
    CursorOverlayIntegration.cleanupOnStop()
    activity.stopAll()
    lease.releaseAll()
    electron.releaseAll()
    // Ensure any in-flight click/drag/key finishes its release (or emits one) before shutdown returns.
    let released = InputPressTracker.shared.drainAndRelease(timeout: 0.5)
    for turn in stopped {
      guard let fd = turn["control"] as? Int32, fd >= 0, let params = turn["params"] as? [String: Any] else { continue }
      DispatchQueue.global().async { self.send(["jsonrpc": "2.0", "method": "unified/stop", "params": params], fd); close(fd) }
    }
    return released && !InputPressTracker.shared.isHeld
  }
  /// A failed reply closes the bot's connection, so only Stop or cancellation may fail one.
  func replyCheck(_ state: ClientSession, _ request: String) throws {
    try turns.check(state.token); try state.latch.check(request)
  }
  func start() {
    // Set before any connection is accepted, so every thread sees it.
    electron.isLive = { [unowned self] token in (try? self.turns.check(token)) != nil }
    #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
    driver.setAway(AwayMode.shared.enabled)
    driver.backendFactory = { [unowned self] in LiveHelperBackend(activity: self.activity, electron: self.electron) }
    activity.onEscape = { [weak self] in self?.driver.escape(at: ProcessInfo.processInfo.systemUptime) }
    activity.onTapLoss = { [weak self] in self?.driver.stop(reason: .tapLoss) }
    activity.onHuman = { [weak self] event in self?.driver.human(event) }
    #endif
    activity.start()
    DispatchQueue.global().async { self.listen() }
  }
  func status() -> [String: Any] {
    let state = activity.latch.state()
    var cursorOverlayDict = CursorOverlaySettings.toDictionary()
    // Ensure enabled flag mirrors isEnabled
    cursorOverlayDict["enabled"] = CursorOverlaySettings.isEnabled
    cursorOverlayDict["labelsEnabled"] = CursorOverlaySettings.showLabel
    return ["accessibilityTrusted": ax.trusted(), "screenCaptureAccess": CGPreflightScreenCaptureAccess(),
      "listenEventAccess": CGPreflightListenEventAccess(), "tapHealthy": state.2,
      "skyLightAvailable": SkyLight.isAvailable, "skyLightKeyboardAuth": SkyLight.isKeyboardAuthAvailable,
      "cursorOverlayEnabled": CursorOverlaySettings.isEnabled,
      "cursorOverlayLabelsEnabled": CursorOverlaySettings.showLabel,
      "cursorOverlay": cursorOverlayDict,
      "awayMode": AwayMode.shared.status(),
      "skipAppPrompts": promptsDisplay.promptsSkipped,
      "policyRevision": promptsDisplay.policyRevision as Any,
      "pid": ProcessInfo.processInfo.processIdentifier]
  }
  func send(_ value: [String: Any], _ client: Int32) { output.lock(); defer { output.unlock() }; Wire.send(value, fd: client) }
  func response(_ id: Any, _ result: [String: Any], _ client: Int32) { send(["jsonrpc": "2.0", "id": id, "result": result], client) }
  func fail(_ id: Any, _ code: String, _ client: Int32) { response(id, ["isError": true, "content": [["type": "text", "text": code]]], client) }
  func listen() {
    signal(SIGPIPE, SIG_IGN)
    do {
      try FileManager.default.createDirectory(at: Wire.root, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
      let attrs = try FileManager.default.attributesOfItem(atPath: Wire.root.path)
      guard attrs[.type] as? FileAttributeType == .typeDirectory,
        attrs[.ownerAccountID] as? UInt32 == getuid() else { return }
      chmod(Wire.root.path, 0o700)
    } catch { return }
    // A second instance must never replace a live server's socket.
    let existing = Wire.connect()
    if existing >= 0 { close(existing); return }
    unlink(Wire.socketPath)
    fd = socket(AF_UNIX, SOCK_STREAM, 0)
    guard fd >= 0 else { return }
    var address = sockaddr_un(); address.sun_family = sa_family_t(AF_UNIX)
    let bytes = Array(Wire.socketPath.utf8) + [0]
    guard bytes.count <= MemoryLayout.size(ofValue: address.sun_path) else { return }
    withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: bytes) }
    let ok = withUnsafePointer(to: &address) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) } }
    guard ok == 0, Darwin.listen(fd, 16) == 0 else { return }
    chmod(Wire.socketPath, 0o600)
    while true {
      let client = accept(fd, nil, nil)
      if client < 0 { return }
      DispatchQueue.global().async { self.read(client) }
    }
  }
  func read(_ client: Int32) {
    let state = ClientSession()
    let listener = activity.add(state.latch)
    var controlToken: String?
    let authenticated = TurnRegistry.authenticatedDaemon(client)
    #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
    let stopOnly = !authenticated && DriverRegistry.authenticApp(client)
    var reservation: String?
    #endif
    var protocolStarted = false
    defer {
      #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
      if let reservation { driver.stop(reservation, reason: .socketClosed) }
      #endif
      if let token = controlToken { turns.end(token); electron.release(token); if lease.release(token) { activity.invalidateObservations() } }
      state.latch.stop()
      if let token = state.token { _ = lease.release(token) }
      activity.remove(listener)
      shutdown(client, SHUT_RDWR)
      queue.async { state.clearObservations(); close(client) }
    }
    // Only the daemon sends frames as large as a screenshot.
    Wire.lines(fd: client, limit: authenticated ? Wire.screenshotResponseLineLimit : Wire.requestLineLimit) { data in
      #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
      if let reservation { self.driver.receive(reservation, data); return }
      #endif
      guard let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any], let method = object["method"] as? String else { return }
      let params = object["params"] as? [String: Any] ?? [:]
      #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
      if stopOnly || method.hasPrefix("driver/") {
        guard !protocolStarted, controlToken == nil, state.token == nil,
          object["jsonrpc"] as? String == "2.0", object["id"] as? Int == 1 else {
          shutdown(client, SHUT_RDWR); return
        }
        #if APEX_DRIVER_FULL_DEV
        if stopOnly, method == "driver/ping" {
          guard params.count == 1,
            let version = params["version"] as? NSNumber,
            CFGetTypeID(version) != CFBooleanGetTypeID(), version == 1 else {
            shutdown(client, SHUT_RDWR); return
          }
          protocolStarted = true
          Wire.send(["jsonrpc": "2.0", "id": 1, "result": [
            "version": 1,
            "pong": true,
            "role": "helper",
            "screenCaptureAccess": CGPreflightScreenCaptureAccess(),
            "accessibilityTrusted": ax.trusted(),
          ] as [String: Any]], fd: client)
          shutdown(client, SHUT_RDWR)
          return
        }
        #endif
        guard let session = DriverRegistry.session(params) else { shutdown(client, SHUT_RDWR); return }
        protocolStarted = true
        if stopOnly, method == "driver/stop" {
          self.driver.stop(session, reason: .appStop)
          shutdown(client, SHUT_RDWR)
          return
        }
        guard authenticated, method == "driver/reserve", Self.sessionAvailable() else {
          shutdown(client, SHUT_RDWR); return
        }
        if self.driver.reserve(session, channel: client, lease: self.lease) {
          reservation = session
        } else {
          Wire.send(["jsonrpc": "2.0", "id": 1, "result": ["version": 1, "reserved": false] as [String: Any]], fd: client)
          shutdown(client, SHUT_RDWR)
        }
        return
      }
      #endif
      if method == "notifications/cancelled" { if let id = params["requestId"] { state.latch.cancel(String(describing: id)) }; return }
      if method == "unified/browser-result" {
        if authenticated, controlToken != nil, params["turnToken"] as? String == controlToken { self.browser.deliver(params) }
        return
      }
      guard let id = object["id"] else { return }
      if method == "unified/register-turn" {
        do {
          guard authenticated, !protocolStarted, controlToken == nil, state.token == nil else { throw Refusal("authenticated_daemon_required") }
          controlToken = try self.turns.register(params, control: client)
          self.promptsDisplay.note(params)
          if let owner = self.lease.currentOwner, (try? self.turns.check(owner)) == nil,
            self.lease.release(owner) { self.activity.invalidateObservations() }
          self.response(id, ["registered": true], client)
        } catch let error as Refusal { self.fail(id, error.code, client) } catch { self.fail(id, "registration_failed", client) }
        return
      }
      if method == "unified/end-turn" {
        guard authenticated, let token = controlToken, params["turnToken"] as? String == token else { self.fail(id, "authenticated_turn_required", client); return }
        self.turns.end(token); self.electron.release(token); if self.lease.release(token) { self.activity.invalidateObservations() }
        CursorOverlayIntegration.hideAfterAction()
        self.response(id, ["ended": true], client); return
      }
      if method == "unified/bind-turn" {
        do {
          guard !protocolStarted, state.token == nil, controlToken == nil else { throw Refusal("binding_must_precede_protocol") }
          state.token = try self.turns.bind(params, latch: state.latch)
          self.response(id, ["bound": true], client)
        } catch let error as Refusal { self.fail(id, error.code, client) } catch { self.fail(id, "binding_failed", client) }
        return
      }
      if method == "spike/bind-proof" { self.fail(id, "proof_binding_must_precede_protocol", client); return }
      if method == "unified/status" || method == "spike/status" { self.response(id, self.status(), client); return }
      if method == "unified/setup" {
        guard authenticated else { self.fail(id, "authenticated_daemon_required", client); return }
        DispatchQueue.main.async { self.showSetup?() }
        self.response(id, ["shown": true], client); return
      }
      if method == "unified/set-app-prompts" {
        // Draws the menu bar icon only. Prompting follows each turn's own stamp.
        guard authenticated else { self.fail(id, "authenticated_daemon_required", client); return }
        guard let skip = params["skip"] as? Bool, let revision = params["policyRevision"] as? UInt64 else { self.fail(id, "invalid_request", client); return }
        self.promptsDisplay.set(skip, revision: revision)
        self.response(id, self.status(), client); return
      }
      if method == "unified/set-action-labels" {
        guard authenticated else { self.fail(id, "authenticated_daemon_required", client); return }
        guard let enabled = params["enabled"] as? Bool else { self.fail(id, "invalid_request", client); return }
        CursorOverlaySettings.showLabel = enabled
        CursorOverlay.shared.cleanup()
        self.response(id, self.status(), client); return
      }
      if method == "unified/set-cursor-overlay" {
        guard authenticated else { self.fail(id, "authenticated_daemon_required", client); return }
        if let err = CursorOverlaySettings.apply(dict: params) {
          self.fail(id, err, client); return
        }
        // Return full status for host sync
        self.response(id, self.status(), client); return
      }
      if method == "unified/set-cursor-image" {
        guard authenticated else { self.fail(id, "authenticated_daemon_required", client); return }
        // Expect base64 PNG or absolute path – host already saved image, so accept path first
        if let path = params["path"] as? String, !path.isEmpty {
          if let err = CursorOverlaySettings.validateImageFile(at: path) {
            self.fail(id, err, client); return
          }
          UserDefaults.standard.set(path, forKey: CursorOverlaySettings.customImageKey)
          UserDefaults.standard.set("custom", forKey: CursorOverlaySettings.presetKey)
          self.response(id, self.status(), client); return
        }
        if let b64 = params["imageBase64"] as? String ?? params["image_base64"] as? String {
          // For direct base64 via helper – store in temp app support and validate
          guard let data = Data(base64Encoded: b64) else { self.fail(id, "invalid_base64", client); return }
          if data.count > 2*1024*1024 { self.fail(id, "image must be ≤2MiB", client); return }
          // Validate PNG magic
          let pngMagic = Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
          if !data.starts(with: pngMagic) { self.fail(id, "cursor images must be PNG", client); return }
          let tmpDir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first?.appendingPathComponent("\(HelperChannel.cursorFolder)/computer-cursor", isDirectory: true)
          if let dir = tmpDir {
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let hash = data.hashValue
            let dest = dir.appendingPathComponent("cursor-\(abs(hash)).png")
            do {
              try data.write(to: dest, options: .atomic)
              if let err = CursorOverlaySettings.validateImageFile(at: dest.path) {
                try? FileManager.default.removeItem(at: dest)
                self.fail(id, err, client); return
              }
              UserDefaults.standard.set(dest.path, forKey: CursorOverlaySettings.customImageKey)
              UserDefaults.standard.set("custom", forKey: CursorOverlaySettings.presetKey)
            } catch {
              self.fail(id, "could not save image: \(error.localizedDescription)", client); return
            }
          }
          self.response(id, self.status(), client); return
        }
        self.fail(id, "invalid_request", client); return
      }
      if method == "unified/reset-cursor-overlay" {
        guard authenticated else { self.fail(id, "authenticated_daemon_required", client); return }
        CursorOverlaySettings.resetToDefaults()
        CursorOverlaySettings.showLabel = false
        self.response(id, self.status(), client); return
      }
      protocolStarted = true
      if method == "initialize" {
        self.queue.async { self.response(id, ["protocolVersion": "2025-06-18", "capabilities": ["tools": [:]], "serverInfo": ["name": "unified-computer-use", "version": "1.0.0"]], client) }; return
      }
      if method == "ping" { self.queue.async { self.response(id, [:], client) }; return }
      if method == "tools/list" { self.queue.async { self.response(id, ["tools": Self.tools], client) }; return }
      guard method == "tools/call", controlToken == nil else { self.fail(id, "unsupported_method", client); return }
      let tool = params["name"] as? String ?? "", toolArguments = params["arguments"] as? [String: Any] ?? [:]
      self.activeLock.lock()
      #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
      guard self.driver.admitOperation() else {
        self.activeLock.unlock()
        self.fail(id, "desktop_reserved", client)
        return
      }
      #endif
      let brokered = BrowserBroker.routes(tool, toolArguments, active: state.usingBrowser)
      self.activeLock.unlock()
      if brokered {
        DispatchQueue.global().async {
          #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
          defer { self.driver.finishOperation() }
          #endif
          self.browserCall(id, tool, toolArguments, state: state, client: client)
        }
        return
      }
      let trace = self.traceSink.map { _ in ActionTrace(tool: tool) }
      trace?.mark(.request)
      // One action runs at a time. A second call waits briefly for its turn
      // instead of failing at once, which bots read as a broken tool.
      DispatchQueue.global().async {
      var busy = true
      let until = ProcessInfo.processInfo.systemUptime + 8
      while true {
        self.activeLock.lock()
        busy = self.activeID != nil
        if !busy { self.activeID = String(describing: id) }
        self.activeLock.unlock()
        if !busy || ProcessInfo.processInfo.systemUptime >= until { break }
        Thread.sleep(forTimeInterval: 0.05)
      }
      if busy {
        #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
        self.driver.finishOperation()
        #endif
        trace?.finish(.busy)
        self.queue.async { ActionTrace.span(trace, .reply) { self.fail(id, "action_busy", client) }; if let trace { self.traceSink?.write(trace) } }
        return
      }
      trace?.mark(.admitted)
      self.queue.async {
        #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
        defer { self.driver.finishOperation() }
        #endif
        trace?.mark(.queue)
        self.activeState = state
        self.activeTrace = trace
        // Defers run last-declared first: the slot is released below, and only then is the
        // finished trace handed to the sink, so tracing never holds the action slot longer.
        defer { self.activeTrace = nil; if let trace { self.traceSink?.write(trace) } }
        defer { self.activeLock.lock(); self.activeID = nil; self.activeLock.unlock() }
        do {
          try self.turns.check(state.token)
          self.ax.targetBundle = state.target
          self.ax.verifyIdentity = { app in
            try self.turns.check(state.token)
            guard let token = state.token else { throw Refusal("turn_unregistered_or_ended") }
            try self.turns.identity(app.bundleIdentifier ?? "", token: token).validate(app)
          }
          let request = String(describing: id)
          let result = try ActionTrace.span(trace, .call) { try self.call(params, id: request) }
          if tool == "request_app" { self.activeLock.lock(); state.usingBrowser = false; self.activeLock.unlock() }
          let sent = ActionTrace.span(trace, .reply) { Wire.publishScreenshot(["jsonrpc": "2.0", "id": id, "result": result], fd: client, output: self.output,
            check: { try self.replyCheck(state, request) },
            invalidate: { state.clearObservations(); state.latch.stop() }) }
          if sent { trace?.finish(.ok) } else { trace?.finish(.refused, code: "reply_aborted") }
        } catch let error as Refusal {
          // Each action owns its observation lifetime. A partial replacement
          // consumes its reading even when the final result is a refusal.
          CursorOverlayIntegration.cleanupOnStop()
          trace?.finish(.refused, code: error.code)
          ActionTrace.span(trace, .reply) { self.fail(id, error.code, client) }
        } catch {
          CursorOverlayIntegration.cleanupOnStop()
          trace?.finish(.error)
          ActionTrace.span(trace, .reply) { self.fail(id, "internal_error", client) }
        }
      }
      }
    }
  }
  /// Runs off the action queue: the host serialises browser work, and a slow page must not
  /// hold up another bot's desktop action.
  func browserCall(_ id: Any, _ tool: String, _ args: [String: Any], state: ClientSession, client: Int32) {
    let request = String(describing: id)
    do {
      guard let token = state.token else { throw Refusal("turn_unregistered_or_ended") }
      try replyCheck(state, request)
      if tool == "request_app" {
        guard args.count == 1 else { throw Refusal("unexpected_arguments") }
        if (try? turns.identity(BrowserBroker.resource, token: token)) != BrowserBroker.identity {
          try ask(BrowserBroker.identity, name: BrowserBroker.name, detail: "This is Deck's own background browser, not your Chrome or Brave. It has no window, so bots use it without your pointer, keyboard or focus. Each bot works in its own tab, shown in Deck's Browser tab. It can open any site signed in there, and act on it.\n\nAllow Once ends with this bot's turn. Allow Agent in This Thread covers this bot's follow-up turns in this thread until you press Stop or its access is revoked. Other bots and other threads still ask, and other threads can't reach this thread's tabs. Take over keeps every bot out of that tab until you hand it back.", token: token, state: state, request: request)
        }
      }
      _ = try turns.identity(BrowserBroker.resource, token: token)
      let owner = try turns.requester(token)
      // Deck's browser is always in the background; a native-app foreground flag means nothing there.
      var browserArgs = args
      if let raw = browserArgs["foreground"] as? NSNumber, CFGetTypeID(raw) == CFBooleanGetTypeID() {
        browserArgs.removeValue(forKey: "foreground")
      }
      let result = try browser.call(tool == "request_app" ? "read_screen" : tool, tool == "request_app" ? [:] : browserArgs,
        turn: ["threadId": owner.0, "participantId": owner.1, "turnToken": token],
        send: { message in
          guard let control = self.turns.controlConnection(token) else { return }
          self.send(message, control); close(control)
        }, check: { try self.replyCheck(state, request) })
      let reply = try BrowserBroker.content(result)
      if tool == "request_app" || tool == "navigate" || tool.hasPrefix("browser_") { activeLock.lock(); state.usingBrowser = true; activeLock.unlock() }
      if result["image"] != nil {
        _ = Wire.publishScreenshot(["jsonrpc": "2.0", "id": id, "result": reply], fd: client, output: output,
          check: { try self.replyCheck(state, request) }, invalidate: { state.latch.stop() })
      } else { response(id, reply, client) }
    } catch let error as Refusal { fail(id, error.code, client) } catch { fail(id, "internal_error", client) }
  }
  /// Waits for the person's answer and records it. Throws unless they allowed it.
  func ask(_ identity: AppIdentity, name: String, detail: String, token: String, state: ClientSession, request: String) throws {
    try turns.authorizeApp(identity, token: token) {
      let control = try turns.canControl(token)
      let owner = try turns.requesterLabel(token)
      let prompt = AppGrantPrompt(text: AppGrantPrompt.text(requester: owner.1, thread: owner.0, control: control, name: name, detail: detail))
      DispatchQueue.main.async { prompt.show() }
      defer { DispatchQueue.main.async { prompt.dismiss() } }
      let deadline = ProcessInfo.processInfo.systemUptime + 120
      while prompt.decision() == nil {
        try turns.check(token); try state.latch.check(request)
        guard ProcessInfo.processInfo.systemUptime < deadline else { throw Refusal("app_grant_deadline") }
        Thread.sleep(forTimeInterval: 0.02)
      }
      try turns.check(token); try state.latch.check(request)
      return prompt.decision() ?? .denied
    }
  }
  /// Everything an action needs from the turn before it touches the app.
  private func controlToken() throws -> String {
    guard let token = activeState.token, try turns.canControl(token) else { throw Refusal("observation_only_access") }
    return token
  }
  /// The window the last observation showed, if it is still where it was; otherwise the app's current window.
  private func currentTarget() throws -> WindowTarget {
    if let known = activeState.imageTarget ?? activeState.snapshot?.target, (try? ax.verify(known)) != nil { return known }
    return try ax.window()
  }
  /// Optional "button": absent means left; any other non-string is a caller error, not a silent default.
  private func clickButton(_ args: [String: Any]) throws -> String {
    guard let raw = args["button"] else { return "left" }
    guard let button = raw as? String else { throw Refusal("invalid_arguments") }
    return button
  }
  /// Optional "clicks": absent means 1; must be a whole JSON number (not a boolean or fraction).
  private func clickCount(_ args: [String: Any]) throws -> Int {
    guard let raw = args["clicks"] else { return 1 }
    guard let number = raw as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID(),
      let count = Int(exactly: number.doubleValue) else { throw Refusal("invalid_arguments") }
    return count
  }
  private func imagePoint(_ args: [String: Any], x: String, y: String) throws -> (CGPoint, WindowTarget) {
    guard let scope = activeState.imageScope, let target = activeState.imageTarget,
      args["snapshot"] as? String == scope.snapshot else { throw Refusal("screenshot_required; call get_screenshot and use its image_snapshot") }
    guard let px = (args[x] as? NSNumber)?.doubleValue, let py = (args[y] as? NSNumber)?.doubleValue else { throw Refusal("invalid_arguments") }
    return (try scope.point(x: px, y: py), target)
  }
  private func elementPoint(_ args: [String: Any]) throws -> (CGPoint, WindowTarget) {
    let (ref, target) = try elementRef(args)
    guard ref.frame.width > 0, ref.frame.height > 0 else { throw Refusal("element_has_no_frame; use get_screenshot and click_point") }
    return (CGPoint(x: ref.frame.midX, y: ref.frame.midY), target)
  }
  /// The numbered element a reading named, and the window that reading belongs to.
  private func elementRef(_ args: [String: Any]) throws -> (ElementRef, WindowTarget) {
    guard let s = activeState.snapshot, args["snapshot"] as? String == s.id else { throw Refusal("reading_required; call read_screen and use its snapshot") }
    guard let number = args["element"] as? Int, number >= 1, number <= s.elements.count else { throw Refusal("invalid_element") }
    return (s.elements[number - 1], s.target)
  }
  /// Optional "include_screenshot": absent means yes. Must be a JSON bool if present.
  private func wantScreenshot(_ args: [String: Any]) throws -> Bool {
    guard let raw = args["include_screenshot"] else { return true }
    guard let number = raw as? NSNumber, CFGetTypeID(number) == CFBooleanGetTypeID() else { throw Refusal("invalid_arguments") }
    return number.boolValue
  }
  private func text(_ body: String) -> [String: Any] { ["content": [["type": "text", "text": body]]] }
  private func done(_ text: String, _ extra: String = "") -> [String: Any] {
    CursorOverlayIntegration.hideAfterAction()
    return ["content": [["type": "text", "text": text + extra + "\nTake a screenshot or read_screen before acting on anything that may have changed."]]]
  }
  private func observe(_ target: WindowTarget, id: String, background: Bool) -> ActionView {
    var view = ActionCheck.observe(ax.view(target.app), targetWindowID: target.windowID) { windowID in
      guard #available(macOS 14.2, *) else { return nil }
      return WindowScreenshot(latch: latch).thumbnail(id: id, app: target.app, windowID: windowID)
    }
    // AppKit can dim the title on the first background click. Only identify the
    // target's static title label, never an entire strip of toolbar or content.
    if background, view.pixels != nil {
      ax.withDeadline(0.05) {
        guard let label = element(target.window, kAXTitleUIElementAttribute),
          string(label, kAXRoleAttribute) == kAXStaticTextRole,
          let text = string(label, kAXValueAttribute), !text.isEmpty,
          let frame = rect(label), let window = rect(target.window), window == target.frame else { return }
        view.titleLabel = ActionView.TitleLabel(text: text, frame: frame, window: window)
      }
    }
    return view
  }
  /// Runs one action and says in its reply when nothing visibly changed or another app took the front,
  /// so "clicked" never stands for a click that landed nowhere.
  /// Background is the default; foreground only when the agent passed foreground: true.
  private func checked(_ verb: String, _ action: String, _ target: WindowTarget, id: String, foreground: Bool,
    validate: () throws -> Void, prepare: (DeliveryMode) throws -> Void = { _ in }, _ body: (DeliveryMode) throws -> Void) throws -> [String: Any] {
    let app = target.app
    var mode = DeliveryMode.background
    let trace = activeTrace
    // Ordinals for the repeating spans; plain counters, so they cost nothing that matters untraced.
    var observations = ActionTrace.Counter(), waits = ActionTrace.Counter()
    // Real input in the target from here on means the person took over; their front app is theirs.
    let latch = self.latch
    let hands = latch.handsMark()
    let tookOver = { latch.handsMoved(since: hands) }
    // One lookup of this exact window for the short pre-input burst. The
    // baseline and all post-input observations still get fresh lookups.
    var quietCapture: (() -> [UInt8]?)?
    // Created when the action starts, so waits after it wake on the app's own change reports.
    var watch: AXChangeWatch?
    defer { watch?.stop() }
    let (before, after, strayFront) = try ActionCheck.run(targetPID: app.processIdentifier, background: !foreground, validate: { try ActionTrace.span(trace, .validate) {
      try validate()
      mode = try input.mode(for: target, foreground: foreground)
    } }, focus: { try ActionTrace.span(trace, .focus) {
      guard mode == .foreground else { return }
      let wasFront = NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier
      try ax.focus(target)
      // Coming to the front repaints the title bar; that must not count as the action's effect.
      if !wasFront { Thread.sleep(forTimeInterval: 0.15) }
    } }, front: {
      let app = NSWorkspace.shared.frontmostApplication
      return (app?.processIdentifier, app?.localizedName ?? "")
    }, prepare: { try ActionTrace.span(trace, .prepare) { try prepare(mode) } },
      observe: { ActionTrace.span(trace, .observe, n: observations.next()) { observe(target, id: id, background: mode == .background) } },
      quietThumbnail: {
        guard #available(macOS 14.2, *) else { return nil }
        if quietCapture == nil {
          quietCapture = WindowScreenshot(latch: latch).thumbnailSource(id: id, app: app, windowID: target.windowID)
        }
        return quietCapture?()
      },
      act: { try ActionTrace.span(trace, .act) { watch = AXChangeWatch(pid: app.processIdentifier); try body(mode) } },
      wait: { seconds in ActionTrace.span(trace, .wait, n: waits.next(), ms: Int((seconds * 1000).rounded())) { if let watch { watch.wait(seconds) } else { Thread.sleep(forTimeInterval: seconds) } } },
      now: { ProcessInfo.processInfo.systemUptime },
      recover: { original in
        guard mode == .background else { return }
        _ = ActionTrace.span(trace, .restore) { restoreFront(target: app, original: original?.pid, originalName: original?.name ?? "", tookOver: tookOver) }
      })
    var note = ActionCheck.note(action: action, target: app.localizedName ?? app.bundleIdentifier ?? "the app",
      targetPID: app.processIdentifier, before: before, after: after, strayFront: strayFront, background: mode == .background)
    if mode == .background,
      let line = ActionTrace.span(trace, .restore, { restoreFront(target: app, original: before.frontPID, originalName: before.frontName, tookOver: tookOver) }) {
      note += "\n" + line
    }
    if let trace {
      trace.note(.mode, mode.rawValue)
      trace.note(.change, ActionCheck.changed(before, after).map { $0 ? "changed" : "unchanged" } ?? "unchecked")
      trace.note(.stray, strayFront == nil ? "no" : "yes")
    }
    return done("\(verb) (\(mode.rawValue))", note)
  }
  /// Background input must leave the person's front app alone. If the target pulled itself forward
  /// anyway (Chromium does on Cmd-T), hand the front back, then say what macOS reports is in front.
  /// The front app is read live right before activating; any app other than the target in front
  /// is left alone, since it may be the person's own switch.
  private func restoreFront(target: NSRunningApplication, original: Int32?, originalName: String, tookOver: () -> Bool) -> String? {
    let name = original.flatMap { NSRunningApplication(processIdentifier: $0)?.localizedName } ?? originalName
    return ActionCheck.restore(targetPID: target.processIdentifier, original: original, originalName: name,
      liveFront: { NSWorkspace.shared.frontmostApplication?.processIdentifier }, tookOver: tookOver,
      targetName: target.localizedName ?? target.bundleIdentifier ?? "the app",
      activate: { pid in
        guard let app = NSRunningApplication(processIdentifier: pid), !app.isTerminated else { return false }
        ActivityTap.expectOwnActivation(pid)
        if #available(macOS 14, *) { app.activate() } else { app.activate(options: [.activateIgnoringOtherApps]) }
        return true
      },
      settled: { pid in
        var now = NSWorkspace.shared.frontmostApplication
        for _ in 0..<5 where now?.processIdentifier != pid {
          Thread.sleep(forTimeInterval: 0.05)
          now = NSWorkspace.shared.frontmostApplication
        }
        return (now?.processIdentifier, now?.localizedName ?? "")
      })
  }
  /// Optional "foreground": absent means background. Must be a JSON bool if present.
  private func wantForeground(_ args: [String: Any]) throws -> Bool {
    guard let raw = args["foreground"] else { return false }
    guard let number = raw as? NSNumber, CFGetTypeID(number) == CFBooleanGetTypeID() else { throw Refusal("invalid_arguments") }
    return number.boolValue
  }
  func call(_ params: [String: Any], id: String) throws -> [String: Any] {
    try turns.check(activeState.token)
    try latch.check(id)
    let name = params["name"] as? String ?? ""
    let args = params["arguments"] as? [String: Any] ?? [:]
    guard let token = activeState.token else { throw Refusal("turn_unregistered_or_ended") }
    let full = turns.isFullAccess(token)
    if name != "list_apps", try turns.canControl(token), try lease.claim(token) {
      activity.invalidateObservations()
    }
    if name == "list_apps" {
      guard args.isEmpty else { throw Refusal("unexpected_arguments") }
      let apps = NSWorkspace.shared.runningApplications.filter { NativeAppCandidates.includes($0) && Policy.target($0.bundleIdentifier ?? "", fullAccess: full) }
      let rows = [["app": BrowserBroker.resource, "name": BrowserBroker.name]] + apps.prefix(100).map { ["app": $0.bundleIdentifier ?? "", "name": $0.localizedName ?? ""] }
      let bytes = try JSONSerialization.data(withJSONObject: rows, options: [.sortedKeys])
      return ["content": [["type": "text", "text": String(data: bytes, encoding: .utf8) ?? "[]"]]]
    }
    if name == "request_app" {
      let launchTookFocus = try requestApp(args, token: token, id: id, fullAccess: full)
      electron.ensure(try ax.running(activeState.target), token: token)
      let target = try ax.window()
      activeState.clearObservations()
      let reading = ActionTrace.span(activeTrace, .axRead) { activeState.read(ax, target) }
      return ["content": [["type": "text", "text": reading.output + (launchTookFocus ? "\nlaunch_took_focus" : "")]]]
    }
    // Naming an app on get_app_state attaches before either guard below: a target that has
    // quit, or Deck's browser being active, must not refuse the switch that call is asking
    // for. requestApp runs the same grant prompt and identity check as request_app, and the
    // arguments are checked first so a malformed call never asks the person for anything.
    var attached = ""
    if name == "get_app_state", args["app"] != nil {
      guard Set(args.keys).isSubset(of: ["app", "window_id", "include_screenshot"]),
        let app = args["app"] as? String, !app.isEmpty
      else { throw Refusal("invalid_arguments") }
      guard app != BrowserBroker.resource else {
        throw Refusal("browser_target; Deck's browser has no window or accessibility tree. Use read_screen and get_screenshot there")
      }
      _ = try WindowChoice.parse(args["window_id"])
      _ = try wantScreenshot(args)
      // Deck's browser leaves the last native app in `target`, so the flag decides as well.
      if activeState.usingBrowser || app != activeState.target {
        if try requestApp(["app": app], token: token, id: id, fullAccess: full) { attached = "\nlaunch_took_focus" }
        activeLock.lock()
        activeState.usingBrowser = false
        activeLock.unlock()
        // The old app's reading and screenshot no longer describe anything.
        activeState.clearObservations()
      }
    }
    // Deck's browser has no window and no accessibility tree to write into.
    if activeState.usingBrowser, BrowserBroker.nativeOnly(name) {
      throw Refusal("browser_target; Deck's browser has no window or accessibility tree. Use read_screen and get_screenshot there, and type_text or press_key to change something")
    }
    try checkProofHost()
    if ["click", "click_point", "drag", "scroll", "set_value", "type_text", "press_key"].contains(name) {
      activeState.entryEpoch = nil
    }
    switch name {
    case "list_windows":
      guard args.isEmpty else { throw Refusal("unexpected_arguments") }
      let rows: [[String: Any]] = try ax.listWindowInfos().enumerated().map { (idx, info) in
        var row: [String: Any] = ["index": idx+1, "minimized": info.minimized, "focused": info.focused]
        if let t = info.title { row["title"] = t.prefix(200).description }
        if let n = info.windowNumber { row["windowID"] = "w-\(n)" }
        if let f = info.frame { row["frame"] = ["x": f.minX, "y": f.minY, "w": f.width, "h": f.height] }
        return row
      }
      let bytes = try JSONSerialization.data(withJSONObject: rows, options: [.sortedKeys])
      return ["content": [["type": "text", "text": String(data: bytes, encoding: .utf8) ?? "[]"]]]
    case "get_screenshot":
      guard Set(args.keys).isSubset(of: ["window_id"]) else { throw Refusal("invalid_arguments") }
      guard #available(macOS 14.2, *) else { throw Refusal("screenshot_requires_macOS_14_2") }
      let target = try ax.window(id: try WindowChoice.parse(args["window_id"]).id)
      let (result, scope) = try ActionTrace.span(activeTrace, .capture) { try WindowScreenshot(latch: latch).capture(id: id, target: target, snapshot: UUID().uuidString) }
      activeState.imageScope = scope; activeState.imageTarget = target
      return result
    case "read_screen":
      guard Set(args.keys).isSubset(of: ["window_id"]) else { throw Refusal("invalid_arguments") }
      let window = try ax.window(id: try WindowChoice.parse(args["window_id"]).id)
      let reading = ActionTrace.span(activeTrace, .axRead) { activeState.read(ax, window) }
      return ["content": [["type": "text", "text": reading.output]]]
    case "get_app_state":
      guard Set(args.keys).isSubset(of: ["app", "window_id", "include_screenshot"]) else { throw Refusal("invalid_arguments") }
      let wanted = try wantScreenshot(args)
      let launchNote = attached
      let target = try ax.window(id: try WindowChoice.parse(args["window_id"]).id)
      let reading = ActionTrace.span(activeTrace, .axRead) { activeState.read(ax, target) }
      guard wanted else {
        return text(reading.output + launchNote + "\nscreenshot: skipped (include_screenshot is false)")
      }
      guard #available(macOS 14.2, *) else {
        return text(reading.output + launchNote + "\nscreenshot_unavailable: screenshot_requires_macOS_14_2")
      }
      do {
        let (shot, scope) = try ActionTrace.span(activeTrace, .capture) { try WindowScreenshot(latch: latch).capture(id: id, target: target, snapshot: UUID().uuidString) }
        activeState.imageScope = scope; activeState.imageTarget = target
        var content: [[String: Any]] = [["type": "text", "text": reading.output + launchNote]]
        content.append(contentsOf: shot["content"] as? [[String: Any]] ?? [])
        return ["content": content]
      } catch let refusal as Refusal {
        // A stop or cancellation still ends the reply; a missing permission or a minimized
        // window must not cost the agent the reading it already has.
        try replyCheck(activeState, id)
        return text(reading.output + launchNote + "\nscreenshot_unavailable: \(refusal.code)")
      }
    case "enter_text":
      let token = try controlToken()
      let driver = try ApexDriver(args)
      let (ref, target) = try elementRef(args)
      guard let epoch = activeState.entryEpoch, target.app.bundleIdentifier == activeState.target else {
        throw Refusal("reading_required; read_screen before enter_text")
      }
      let front = NSWorkspace.shared.frontmostApplication
      let hands = latch.handsMark()
      let deadline = ProcessInfo.processInfo.systemUptime + 8
      latch.beginAction(id)
      defer { latch.endAction(id); activeState.clearObservations() }
      func check() throws {
        try turns.check(token)
        try lease.check(token)
        guard ProcessInfo.processInfo.systemUptime < deadline else { throw Refusal("entry_timeout") }
        activeLock.lock()
        let browser = activeState.usingBrowser
        activeLock.unlock()
        guard !browser else { throw Refusal("browser_target") }
        try latch.check(id, epoch: epoch)
      }
      func restore() -> String {
        restoreFront(target: target.app, original: front?.processIdentifier, originalName: front?.localizedName ?? "",
          tookOver: { self.latch.handsMoved(since: hands) }).map { "\n" + $0 } ?? ""
      }
      do {
        try check()
        let reply = try input.enter(driver, ref: ref, target: target, id: id, check: check)
        return done(reply, restore())
      } catch {
        _ = restore()
        throw error
      }
    case "set_value":
      _ = try controlToken()
      guard Set(args.keys) == ["snapshot", "element", "value"], let value = args["value"] as? String else { throw Refusal("invalid_arguments") }
      guard Policy.text(value) else { throw Refusal("text_rejected") }
      let (ref, target) = try elementRef(args)
      let written = try ax.setValue(target, ref, text: value)
      return done(written, "\nset_value writes through the accessibility API: no pointer, no keystrokes, and the app stays where it is. It only works on controls that accept a value; use type_text when this is refused.")
    case "click_point":
      _ = try controlToken()
      guard Set(args.keys).isSubset(of: ["snapshot", "x", "y", "button", "clicks", "foreground"]) else { throw Refusal("invalid_arguments") }
      let (point, target) = try imagePoint(args, x: "x", y: "y")
      let button = try clickButton(args), count = try clickCount(args)
      return try checked("clicked", "click", target, id: id, foreground: try wantForeground(args), validate: {
        try InputRequest.click(button: button, count: count); try InputRequest.point(point, in: target.frame)
      }) { mode in
        try input.click(at: point, button: button, count: count, target: target, id: id, mode: mode)
      }
    case "click":
      _ = try controlToken()
      guard Set(args.keys).isSubset(of: ["snapshot", "element", "button", "clicks", "foreground"]) else { throw Refusal("invalid_arguments") }
      let (point, target) = try elementPoint(args)
      let button = try clickButton(args), count = try clickCount(args)
      return try checked("clicked", "click", target, id: id, foreground: try wantForeground(args), validate: {
        try InputRequest.click(button: button, count: count); try InputRequest.point(point, in: target.frame)
      }) { mode in
        try input.click(at: point, button: button, count: count, target: target, id: id, mode: mode)
      }
    case "drag":
      _ = try controlToken()
      guard Set(args.keys).isSubset(of: ["snapshot", "from_x", "from_y", "to_x", "to_y", "foreground"]),
        Set(["snapshot", "from_x", "from_y", "to_x", "to_y"]).isSubset(of: args.keys) else { throw Refusal("invalid_arguments") }
      let (from, target) = try imagePoint(args, x: "from_x", y: "from_y")
      let (to, _) = try imagePoint(args, x: "to_x", y: "to_y")
      return try checked("dragged", "drag", target, id: id, foreground: try wantForeground(args), validate: {
        try InputRequest.point(from, in: target.frame); try InputRequest.point(to, in: target.frame)
      }) { mode in try input.drag(from: from, to: to, target: target, id: id, mode: mode) }
    case "scroll":
      _ = try controlToken()
      guard Set(args.keys).isSubset(of: ["snapshot", "element", "x", "y", "direction", "amount", "foreground"]),
        let direction = args["direction"] as? String, let amount = args["amount"] as? Int else { throw Refusal("invalid_arguments") }
      let (point, target) = args["element"] != nil ? try elementPoint(args) : try imagePoint(args, x: "x", y: "y")
      return try checked("scrolled", "scroll", target, id: id, foreground: try wantForeground(args), validate: {
        try InputRequest.scroll(direction: direction, amount: amount); try InputRequest.point(point, in: target.frame)
      }) { mode in
        try input.scroll(at: point, direction: direction, amount: amount, target: target, id: id, mode: mode)
      }
    case "type_text":
      _ = try controlToken()
      guard Set(args.keys).isSubset(of: ["snapshot", "text", "element", "foreground"]), let text = args["text"] as? String else { throw Refusal("invalid_arguments") }
      var target = try currentTarget()
      var field: CGPoint?
      if args["element"] != nil { (field, target) = try elementPoint(args) }
      return try checked("typed", "typing", target, id: id, foreground: try wantForeground(args),
        validate: { try InputRequest.typing(text, field: field, in: target.frame) }, prepare: { mode in
        guard let point = field else { return }
        try input.click(at: point, button: "left", count: 1, target: target, id: id, mode: mode)
        Thread.sleep(forTimeInterval: 0.1)  // let focus land before the baseline
      }) { mode in
        try input.type(text, target: target, id: id, mode: mode)
      }
    case "press_key":
      _ = try controlToken()
      guard Set(args.keys).isSubset(of: ["snapshot", "key", "foreground"]), let key = args["key"] as? String else { throw Refusal("invalid_arguments") }
      let target = try currentTarget()
      return try checked("pressed", "key press", target, id: id, foreground: try wantForeground(args),
        validate: { try InputRequest.key(key) }) { mode in try input.key(key, target: target, id: id, mode: mode) }
    case "reveal":
      throw Refusal("reveal_is_for_deck_browser; in a native app, scroll with x/y from a screenshot")
    default:
      throw Refusal("unknown_tool")
    }
  }
  /// True if starting a stopped app took the front. A running app is never touched here.
  func requestApp(_ args: [String: Any], token: String, id: String, fullAccess: Bool) throws -> Bool {
    guard Set(args.keys) == ["app"], let bundle = args["app"] as? String else { throw Refusal("invalid_arguments") }
    guard bundle.allSatisfy(\.isASCII) else { throw Refusal("app_id_not_plain_ascii") }
    guard Policy.target(bundle, fullAccess: fullAccess) else { throw Refusal("protected_or_unavailable_app") }
    let open = NSRunningApplication.runningApplications(withBundleIdentifier: bundle).filter(NativeAppCandidates.includes)
    let url = try AppIdentity.source(running: open.map(\.bundleURL), registered: NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle))
    let identity = try AppIdentity.capture(url, bundle: bundle)
    // The permission prompt names exactly what's running, checked before anyone is asked.
    if let app = open.first { try identity.validate(app) }
    if (try? turns.identity(bundle, token: token)) != identity {
      try ask(identity, name: Bundle(url: url)?.object(forInfoDictionaryKey: "CFBundleName") as? String ?? bundle,
        detail: "\(bundle)\n\(identity.path)\n\nAllow Once ends with this bot's turn. Allow Agent in This Thread lets this bot keep using this app in this thread, with no more prompts, until you press Stop or its access is revoked. Other bots and other threads still ask. A bot works in this app in the background: your pointer, keyboard and front app stay yours. Only if a bot asks for foreground does this app come to the front and use your real pointer and keyboard; touching them then stops the action. macOS keeps password fields from typed input.",
        token: token, state: activeState, request: id)
    }
    let control = try turns.canControl(token)
    if control, try lease.claim(token) { activity.invalidateObservations() }
    let running = NSRunningApplication.runningApplications(withBundleIdentifier: bundle).filter(NativeAppCandidates.includes)
    guard running.count <= 1 else { throw Refusal("target_ambiguous") }
    let launching = running.isEmpty
    guard control || !launching else { throw Refusal("read_access_cannot_launch_app") }
    let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
    if launching {
      let completion = DispatchSemaphore(value: 0)
      DispatchQueue.main.async {
        guard (try? self.turns.check(token)) != nil else { completion.signal(); return }
        let config = NSWorkspace.OpenConfiguration(); config.activates = false
        NSWorkspace.shared.openApplication(at: url, configuration: config) { _, _ in completion.signal() }
      }
      let deadline = ProcessInfo.processInfo.systemUptime + 5
      while completion.wait(timeout: .now() + 0.02) != .success {
        try turns.check(token); try latch.check(id)
        guard ProcessInfo.processInfo.systemUptime < deadline else { throw Refusal("launch_deadline") }
      }
    }
    try turns.check(token)
    activeState.target = bundle; ax.targetBundle = bundle
    // A new app takes a moment to show a window.
    let deadline = ProcessInfo.processInfo.systemUptime + (launching ? 5 : 0)
    while true {
      do {
        let app = try ax.running(bundle); try identity.validate(app)
        latch.setTarget(app.processIdentifier)
        _ = try ax.window()
        break
      } catch let error as Refusal where ["app_has_no_window", "target_not_running_or_ambiguous"].contains(error.code)
        && ProcessInfo.processInfo.systemUptime < deadline {}
      try turns.check(token); try latch.check(id)
      Thread.sleep(forTimeInterval: 0.1)
    }
    let now = NSWorkspace.shared.frontmostApplication?.processIdentifier
    return launching && now != front && now == (try? ax.running(bundle))?.processIdentifier
  }
  static var tools: [[String: Any]] {
    func tool(_ name: String, _ description: String, _ properties: [String: Any], _ required: [String], _ read: Bool = false) -> [String: Any] {
      ["name": name, "description": description, "inputSchema": ["type": "object", "properties": properties, "required": required, "additionalProperties": false],
        "annotations": ["readOnlyHint": read, "destructiveHint": false, "openWorldHint": false]]
    }
    let str: [String: Any] = ["type": "string"]
    let snap: [String: Any] = ["snapshot": str]
    let element: [String: Any] = ["type": "integer", "minimum": 1]
    let pixel: [String: Any] = ["type": "number", "minimum": 0]
    let fg: [String: Any] = ["foreground": ["type": "boolean"]]
    let windowArg: [String: Any] = ["window_id": ScreenshotPolicy.windowIDProperty]
    let button: [String: Any] = ["button": ["type": "string", "enum": ["left", "right", "middle"]], "clicks": ["type": "integer", "minimum": 1, "maximum": 3]]
    return [tool("list_apps", "List running native apps an agent can use, plus \(BrowserBroker.resource), Deck's own background browser.", [:], [], true),
      tool("request_app", "Ask for one app by bundle ID and make it the target of the tools below. Returns a reading of its window. For websites, request \(BrowserBroker.resource). Native apps are driven in the background by default: input goes to the app's process and the person's pointer, keyboard and front app are left alone. Pass foreground: true on an action only if an app ignores background input; that brings it forward and uses the real pointer.", ["app": str], ["app"]),
      tool("navigate", "Open an http or https address in Deck's own background browser. Requires the \(BrowserBroker.resource) grant.", ["url": str], ["url"]),
      tool("browser_tabs", "List the tabs of Deck's browser this thread may use, and who holds each. Tabs belonging to the person or other threads aren't shown. Each bot works in its current tab, and bots work at the same time in separate tabs.", [:], [], true),
      tool("browser_new_tab", "Open a new tab in Deck's browser for this thread and work in it. The url is optional.", ["url": str], []),
      tool("browser_use_tab", "Switch to working in another tab this thread may use. If another bot holds it, you can read it but not act on it.", ["tab": str], ["tab"]),
      tool("browser_close_tab", "Close a tab this thread may use, unless someone else holds it.", ["tab": str], ["tab"]),
      tool("read_screen", "Read the target window as text: numbered elements with role, label, value and frame. Fast and bounded; large windows end with truncated. Use the numbers with click, scroll, enter_text, type_text or set_value and this reading's snapshot id. Sheets, dialogs and popovers shown by the window are included even when another process draws them. Pass window_id to read another window of the same app. For anything drawn rather than labelled, use get_screenshot.", windowArg, [], true),
      tool("get_app_state", "Read a window and, when this Mac allows it, capture it, in one call: the numbered text reading plus the JPEG. Optionally name an app to attach to first; that asks for app access exactly as request_app does. If Screen Recording is off or the window is minimized the reading still comes back, with a screenshot_unavailable note.",
        ["app": str].merging(windowArg) { $1 }.merging(["include_screenshot": ["type": "boolean"]]) { $1 }, [], true),
      tool("list_windows", "List windows of the granted app with minimized/focused state.", [:], [], true),
      ScreenshotPolicy.tool,
      tool("click", "Click the middle of a numbered element from read_screen. Runs in the background by default; foreground: true brings the app forward and uses the real pointer and keyboard, so use it only when background input had no effect.", snap.merging(["element": element]) { $1 }.merging(button) { $1 }.merging(fg) { $1 }, ["snapshot", "element"]),
      tool("click_point", "Click at x/y image pixels of the current screenshot. button is left, right or middle; clicks is 1 to 3 (2 = double-click). Works on canvases and custom-drawn controls. Runs in the background by default; foreground: true brings the app forward and uses the real pointer and keyboard, so use it only when background input had no effect.", snap.merging(["x": pixel, "y": pixel]) { $1 }.merging(button) { $1 }.merging(fg) { $1 }, ["snapshot", "x", "y"]),
      tool("drag", "Press at one image point of the current screenshot, move to another and release. Runs in the background by default; foreground: true brings the app forward and uses the real pointer and keyboard, so use it only when background input had no effect.", snap.merging(["from_x": pixel, "from_y": pixel, "to_x": pixel, "to_y": pixel]) { $1 }.merging(fg) { $1 }, ["snapshot", "from_x", "from_y", "to_x", "to_y"]),
      tool("enter_text", "Prefer this to replace a numbered, single-line AXTextField in a native Mac app, including browsers. Use a fresh read_screen. Background only. May click the verified field once to focus it. Maximum \(ApexDriver.maxUTF16Units) UTF-16 units. No tabs, newlines or password fields. Verifies the field, not app acceptance. Only set submit=true when authorized to press Return. Check the result with a fresh read and never blindly resubmit.",
        snap.merging(["element": element, "text": ["type": "string", "minLength": 1, "maxLength": ApexDriver.maxUTF16Units], "submit": ["type": "boolean"]]) { $1 },
        ["snapshot", "element", "text"]),
      tool("set_value", "Write text straight into a numbered field from read_screen with the accessibility API: no pointer, no keystrokes, and the app needn't be in front. Replaces the displayed value only. Prefer enter_text for single-line fields that need keyboard events. A control that only takes keystrokes is refused, so fall back to type_text. Password fields never take it.", snap.merging(["element": element, "value": ["type": "string", "maxLength": 65536]]) { $1 }, ["snapshot", "element", "value"]),
      tool("type_text", "Type text into the focused control. With element, clicks that read_screen element first. A newline presses Return. macOS blocks typing into password fields. Runs in the background by default; foreground: true brings the app forward and uses the real pointer and keyboard, so use it only when background input had no effect.", snap.merging(["text": ["type": "string", "maxLength": 65536], "element": element]) { $1 }.merging(fg) { $1 }, ["snapshot", "text"]),
      tool("press_key", "Press a key or shortcut, such as Return, Tab, PageDown, Shift-Tab or Cmd-L. Quit and force-quit are blocked. snapshot is the latest screenshot or reading. Runs in the background by default; foreground: true brings the app forward and uses the real pointer and keyboard, so use it only when background input had no effect.", snap.merging(["key": str]) { $1 }.merging(fg) { $1 }, ["snapshot", "key"]),
      tool("scroll", "Scroll at x/y image pixels of the current screenshot, or over a numbered read_screen element. amount is 1 to 20 steps. Runs in the background by default; foreground: true brings the app forward and uses the real pointer and keyboard, so use it only when background input had no effect.", snap.merging(["element": element, "x": pixel, "y": pixel, "direction": ["type": "string", "enum": ["up", "down", "left", "right"]], "amount": ["type": "integer", "minimum": 1, "maximum": 20]]) { $1 }.merging(fg) { $1 }, ["snapshot", "direction", "amount"]),
      tool("reveal", "Deck's browser only: scroll a numbered element into view.", snap.merging(["element": element]) { $1 }, ["snapshot", "element"])]
  }
}
