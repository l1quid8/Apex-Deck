import AppKit
import Carbon.HIToolbox
import Observation

/// Only the current attempt may present consent, update the shelf or end a session.
/// Exactly one command can be outstanding. Stop never queues behind it.
@MainActor
@Observable
final class IslandController {
    private(set) var model = IslandModel()
    private(set) var busy = false
    private(set) var waitingForPanel = false
    private(set) var previewDisabled = false
    private(set) var retryDisable = false
    private(set) var setting: RuntimeSession.Setting?
    @ObservationIgnored private var settingsWork: Task<Void, Never>?
    private let connections: InstalledRuntime.Connections
    @ObservationIgnored private var runtime: RuntimeSession?
    @ObservationIgnored private var attempt = UUID()
    @ObservationIgnored private var observedEvents: UInt64 = 0
    @ObservationIgnored private var work: Task<Void, Never>?
    @ObservationIgnored private var retract: Task<Void, Never>?
    @ObservationIgnored private var lastEscape: ContinuousClock.Instant?
    @ObservationIgnored private var changed: (() -> Void)?
    @ObservationIgnored var onNeedsConsent: (() -> Void)?
    /// Whether what the person types now goes into the box. Only the window knows.
    @ObservationIgnored var boxHasKeys: (() -> Bool)?

    /// The capability flags as the host last reported them (`profiles` reply) or acknowledged.
    /// A mirror, never the authority.
    private(set) var capabilities: [String: Bool] = [:]
    private(set) var profiles: [RuntimeSession.Profile] = []
    private(set) var agents: [DriverAgent] = []
    private(set) var qualifyTargets: [QualifyTarget] = []
    private(set) var voiceMode: VoiceMode
    private(set) var cloudProvider: CloudProvider
    private(set) var selectedProfile: String?
    private(set) var selectedAgentID: String?
    private(set) var finish: IslandFinish
    private(set) var qualifyingTargetID: String?
    var canChooseProfile: Bool { runtime == nil }
    /// Each step also sends a window screenshot: the selected model passed the image test when it
    /// was tested (the host records that), and model decisions are on. No switch.
    var sharingScreenshots: Bool {
        capabilities["decide"] == true && profiles.contains { $0.id == selectedProfile && $0.vision }
    }
    private(set) var lastModelTest: ModelTestResult?
    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private(set) lazy var voice = VoiceCoordinator(
        engine: voiceEngine,
        send: { [weak self] in self?.auxiliary($0) },
        steer: { [weak self] in self?.model.showSteer($0.words); self?.refresh() },
        stopSession: { [weak self] in
            self?.stop()
            if self?.liveMedia == true {
                self?.model.showNotice("Live ended · Check screen, mic, speech access and Gemini connection.")
                self?.refresh()
            }
        })
    @ObservationIgnored var voiceEngine: VoiceEngine?
    /// Legacy settings reader kept optional so existing tests assigning `controller.readSettings` work unchanged.
    @ObservationIgnored var readSettings: (() async throws -> ([RuntimeSession.Profile], RuntimeSession.Capabilities?))?
    /// Reads the host's model profiles, capabilities, saved agents and qualification targets. Injectable for tests.
    @ObservationIgnored lazy var readDriverSettings: () async throws -> RuntimeSession.DriverSettings = {
        [connections] in try await RuntimeSession.driverSettings(connections: connections)
    }
    /// Runs an explicit model qualification request against the host. Injectable for tests.
    @ObservationIgnored lazy var runQualify: (String) async throws -> QualifyOutcome = {
        [connections] target in try await RuntimeSession.qualify(target: target, connections: connections)
    }

    var activeAgent: DriverAgent? {
        AgentSelectionPolicy.activeAgent(
            in: agents,
            selectedID: selectedAgentID,
            selectedProfile: selectedProfile
        )
    }

    @ObservationIgnored private var pendingSwitchNotice: String?

    init(connections: InstalledRuntime.Connections = .installed, defaults: UserDefaults = .standard) {
        self.connections = connections
        self.defaults = defaults
        voiceMode = VoiceMode(rawValue: defaults.string(forKey: "driverVoice") ?? "") ?? .off
        cloudProvider = CloudProvider(rawValue: defaults.string(forKey: "driverVoiceProvider") ?? "") ?? .openai
        selectedProfile = defaults.string(forKey: "driverProfile")
        selectedAgentID = defaults.string(forKey: "driverAgent")
        finish = IslandFinish(rawValue: defaults.string(forKey: "islandFinish") ?? "") ?? .glass
    }

    func setFinish(_ next: IslandFinish) {
        finish = next
        defaults.set(next.rawValue, forKey: "islandFinish")
        refresh()
    }

    func chooseAgent(_ id: String) {
        guard !id.isEmpty, !liveMedia || runtime == nil else { return }
        guard AgentSelectionPolicy.canSwitch(in: model.phase) else {
            model.showNotice("Pause to switch drivers.")
            refresh()
            return
        }
        guard let agent = agents.first(where: { $0.id == id }) else { return }
        guard let pid = agent.profileID else {
            model.showNotice("Test \(agent.name) in Test a model… first.", kind: .status)
            refresh()
            return
        }
        guard agent.isQualified else {
            model.showNotice("Test \(agent.name) in Test a model… first.", kind: .status)
            refresh()
            return
        }
        let wasPaused = model.phase == .paused
        selectedAgentID = agent.id
        defaults.set(agent.id, forKey: "driverAgent")
        selectedProfile = pid
        defaults.set(pid, forKey: "driverProfile")
        if wasPaused {
            stop()
            pendingSwitchNotice = "Switched to \(agent.name) · goal ended"
            reveal()
        } else {
            refresh()
        }
    }

    func qualifyTarget(_ targetID: String) {
        let trimmed = targetID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, qualifyingTargetID == nil else { return }
        let target = qualifyTargets.first(where: { $0.id == trimmed })
        let prefixAgentID = trimmed.hasPrefix("agent:") ? String(trimmed.dropFirst("agent:".count)) : nil
        qualifyingTargetID = trimmed
        refresh()
        Task {
            defer {
                qualifyingTargetID = nil
                refresh()
            }
            let outcome: QualifyOutcome
            do {
                outcome = try await runQualify(trimmed)
                if let settings = try? await fetchDriverSettings() {
                    adopt(settings)
                }
                if outcome.ok {
                    if outcome.level == "supervised" || outcome.level == "preview" {
                        if canChooseProfile {
                            if let pid = outcome.profileID {
                                chooseProfile(pid)
                            }
                            let candidateID = qualifyTargets.first(where: { $0.id == trimmed })?.agentID
                                ?? target?.agentID
                                ?? prefixAgentID
                            if let candidateID,
                               let agent = agents.first(where: {
                                   $0.id == candidateID && $0.canDrive && $0.profileID == outcome.profileID
                               }) {
                                selectedAgentID = agent.id
                                defaults.set(agent.id, forKey: "driverAgent")
                            } else if let pid = outcome.profileID,
                                      let agent = agents.first(where: { $0.profileID == pid && $0.canDrive }) {
                                selectedAgentID = agent.id
                                defaults.set(agent.id, forKey: "driverAgent")
                            }
                        }
                    }
                }
            } catch {
                outcome = QualifyOutcome(ok: false)
            }
            let result = ModelTestResult(name: target?.name ?? "Model", outcome: outcome)
            lastModelTest = result
            // A background test must never replace an active cue, dial or draft.
            if model.phase == .idle || model.phase == .ended {
                model.showNotice(result.notice.words, kind: result.notice.kind)
            }
        }
    }

    func chooseVoice(_ mode: VoiceMode, provider: CloudProvider? = nil) {
        guard runtime == nil else { return }
        voiceMode = mode
        defaults.set(mode.rawValue, forKey: "driverVoice")
        if let provider {
            cloudProvider = provider
            defaults.set(provider.rawValue, forKey: "driverVoiceProvider")
        }
    }

    /// Transcription sends speech only. Live has a separate session consent,
    /// credential and socket for continuous audio and screen input.
    func makeCloudRoute() async throws -> VoiceRoute {
        guard let runtime else { throw InstalledRuntime.Failure.unavailable }
        if voiceMode == .live {
            guard #available(macOS 14.2, *), CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess(),
                  self.runtime === runtime else { throw InstalledRuntime.Failure.unavailable }
            let minted = try await runtime.voiceToken(.geminiLive)
            guard self.runtime === runtime, minted.model == GeminiObserver.model,
                  minted.expiresAt > UInt64(Date().timeIntervalSince1970) else { throw InstalledRuntime.Failure.unavailable }
            return LiveMediaRoute(token: minted.token)
        }
        let provider = cloudProvider
        let minted = try await runtime.voiceToken(provider)
        let codec: any CloudVoiceCodec = provider == .openai ? OpenAIRealtimeCodec() : GeminiLiveCodec()
        return CloudVoiceRoute(codec: codec, token: minted.token, transport: URLSessionWebSocketTransport(),
                               spotStop: { StopSpotter.containsStop($0) },
                               localStopRoute: LocalSpeechRoute(stopOnly: true))
    }

    func chooseProfile(_ id: String?) {
        guard canChooseProfile else { return }
        selectedProfile = id
        defaults.set(id, forKey: "driverProfile")
        if let selectedAgentID,
           let agent = agents.first(where: { $0.id == selectedAgentID }),
           agent.profileID != id {
            self.selectedAgentID = nil
            defaults.removeObject(forKey: "driverAgent")
        }
        refresh()
    }

    /// Settings-opening `capability` op. The caller has already shown any
    /// native confirmation (supervised, cloud voice).
    func setCapability(_ name: String, on: Bool) {
        Task {
            defer { refresh() }
            do {
                try await RuntimeSession.setCapability(name, on: on, connections: connections)
                capabilities[name] = on
                if (name == "decide" || name == "supervised"), !on { capabilities["autopilot"] = false }
                if name == "decide", !on { capabilities["supervised"] = false }
            } catch InstalledRuntime.Failure.saveFailed {
                model.showNotice("Couldn’t save. Check Apex Deck.")
            } catch {
                model.showNotice("Change unconfirmed. Check Deck.")
                loadProfiles()
            }
        }
    }

    func loadProfiles() {
        Task {
            if let settings = try? await fetchDriverSettings() {
                adopt(settings)
                if canChooseProfile, selectedProfile == nil, let pid = activeAgent?.profileID {
                    selectedProfile = pid
                }
            } else {
                profiles = []
                agents = []
                qualifyTargets = []
            }
            refresh()
        }
    }

    private func fetchDriverSettings() async throws -> RuntimeSession.DriverSettings {
        if let readSettings {
            let (list, caps) = try await readSettings()
            return RuntimeSession.DriverSettings(
                profiles: list,
                capabilities: caps,
                agents: agents,
                qualifyTargets: qualifyTargets
            )
        }
        return try await readDriverSettings()
    }

    private func adopt(_ settings: RuntimeSession.DriverSettings) {
        profiles = settings.profiles
        agents = settings.agents
        qualifyTargets = settings.qualifyTargets
        // The host is the authority; the mirror follows what it says.
        if let caps = settings.capabilities {
            capabilities = ["decide": caps.decide, "supervised": caps.supervised, "autopilot": caps.autopilot,
                            "voice_local": caps.voiceLocal, "voice_cloud": caps.voiceCloud, "only_asked": caps.onlyAsked]
        } else {
            capabilities = [:]
        }
    }

    /// The voice route the host will actually allow: the menu's choice, only while its switch is on.
    var effectiveVoice: VoiceMode {
        switch voiceMode {
        case .off: return .off
        case .local: return capabilities["voice_local"] == true ? .local : .off
        case .live: return .live
        case .cloud: return capabilities["voice_cloud"] == true ? .cloud : .off
        }
    }

    /// The consent sheet's words, from the host's switches as read right before the sheet opens.
    func consentText() -> String {
        let name = profiles.first { $0.id == selectedProfile }?.name
        return ConsentCopy.text(voice: effectiveVoice, provider: cloudProvider, modelName: name,
                                decide: capabilities["decide"] == true, supervised: capabilities["supervised"] == true, screenshots: sharingScreenshots,
                                autopilot: capabilities["autopilot"] == true, onlyAsked: capabilities["only_asked"] == true)
    }

    var canBecomeKey: Bool { model.canBecomeKey }
    var shelf: ShelfMessage? { model.shelf }
    var draft: String { model.draft }
    var muted: Bool { model.muted }
    var paused: Bool { model.phase == .paused }
    var liveMedia: Bool { voiceMode == .live }
    var audioLabel: String { liveMedia ? "Screen and microphone to Gemini Live" : model.audioLabel }
    #if APEX_DRIVER_PRACTICE
    var target: String { "Dev" }
    #else
    var target: String { model.target ?? "Preview" }
    #endif
    var isLive: Bool { model.isLive }

    func observe(_ handler: @escaping () -> Void) { changed = handler }

    func reveal() {
        guard runtime == nil, setting == nil else { return }
        let id = UUID()
        attempt = id
        observedEvents = 0
        runtime = RuntimeSession(connections: connections, onEvent: { [weak self] event, revision in
            DispatchQueue.main.async {
                guard let self, self.attempt == id else { return }
                self.observedEvents = revision
                self.handle(event)
            }
        }, onLoss: { [weak self] in
            Task { @MainActor in
                guard let self, self.attempt == id else { return }
                self.fail(InstalledRuntime.Failure.disconnected)
            }
        })
        apply(model.reveal())
    }

    /// A host event (C3). Order is preserved by the main actor hop.
    func handle(_ event: RuntimeEvent) {
        #if APEX_DRIVER_PRACTICE
        switch event {
        case .phase(let phase): NSLog("[Driver Dev] phase %@", String(describing: phase))
        case .shelf(let message): NSLog("[Driver Dev] shelf %@", String(describing: message.kind))
        case .confirm: NSLog("[Driver Dev] cue")
        case .confirmCleared(_, let outcome): NSLog("[Driver Dev] cue %@", String(describing: outcome))
        case .takeover(let reason): NSLog("[Driver Dev] takeover %@", String(describing: reason))
        case .ended(let reason): NSLog("[Driver Dev] ended %@", String(describing: reason))
        }
        #endif
        let wasTyping = model.canBecomeKey
        // Only the cleared cue immediately followed by its acting phase
        // may request a readback. An echo has no approval semantics.
        switch event {
        case .confirmCleared(let id, .approved) where model.phase == .reviewing && model.pendingActionID == id:
            approvedPanelID = id
        case .phase(.acting) where model.phase == .ready: break
        case .shelf(let message) where model.phase == .acting && message.panelID == approvedPanelID:
            break
        default: approvedPanelID = nil
        }
        if waitingForPanel {
            switch event {
            case .takeover, .confirm, .ended, .phase: cancelPendingText()
            default: break
            }
        }
        switch event {
        case .phase(let phase): model.driverPhase(phase)
        case .shelf(let message): model.hostShelf(message)
        case .confirm(let id, let message): model.confirmRequested(actionID: id, message: message)
        case .confirmCleared(let id, let outcome): model.confirmCleared(actionID: id, outcome: outcome)
        case .takeover(let reason):
            if liveMedia { stop(); return }
            speechGeneration &+= 1
            model.tookOver(reason)
            voice.tookOver()
        case .ended(let reason):
            release()
            model.hostEnded(reason)
        }
        if wasTyping && !model.canBecomeKey { voice.textEnded() }
        refresh()
    }

    func continueDriving() { if !liveMedia && !busy { apply(model.continueDriving()) } }

    /// Dials are fire-and-forget on their own ordered chain: a drag must never
    /// wait on, or be refused by, the one-command `busy` gate.
    func dial(_ output: DialGesture.Output, for state: DialState) {
        guard !liveMedia else { return }
        guard model.canAdjust || output == .revert || output == .end else { return }
        let op: RuntimeSession.DialOp
        var value: Double?
        switch output {
        case .begin: op = .begin
        case .set(let v): op = .set; value = v
        case .end: op = .end
        case .revert: op = .revert
        }
        auxiliary(.dial(ref: state.ref, view: state.view, op: op, value: value))
    }

    /// Accessibility increment/decrement: one complete begin/set/end.
    func nudge(_ state: DialState, to value: Double) {
        guard model.canAdjust else { return }
        dial(.begin, for: state)
        dial(.set(value), for: state)
        dial(.end, for: state)
    }

    /// Tell the host where the Island is so its own pixels are not "takeover".
    func updateIslandRects(_ rects: [[Int]], presented: Bool = false) {
        // Only what was actually sent counts as sent: rects computed before the session is live
        // (consent) must go out once it is.
        guard runtime != nil, model.isLive else { return }
        if rects != lastRects {
            runtime?.invalidateQueuedText()
            cancelPendingText()
            lastRects = rects
            panelRevision &+= 1
            auxiliary(.islandRects(rects))
            panelUpdate = auxiliaryChain
        }
        // The Host takes ⌘↵ for a step only once all of it is on screen. This goes out again with every redraw while the
        // step waits, since an event on its way can drop one.
        if presented, !rects.isEmpty, let id = model.pendingActionID, model.asks(about: id) {
            auxiliary(.islandRects(rects, panelID: id))
        }
        guard presented, !rects.isEmpty, model.phase == .acting,
              let id = approvedPanelID, model.shelf?.panelID == id else { return }
        approvedPanelID = nil
        auxiliary(.islandRects(rects, panelID:id))
    }

    /// The Island with room for all of a step to approve. On a screen without that room the step can't be approved.
    func fitQuestion(in layout: IslandLayout) -> IslandLayout {
        guard let shelf = model.shelf, shelf.kind == .confirm else { return layout }
        func room(for message: ShelfMessage) -> IslandLayout? {
            layout.growing(by: ShelfRow.extraHeight(for: message, shelfWidth: layout.shelf.width))
        }
        if let fits = room(for: shelf) { return fits }
        model.questionDoesNotFit()
        return room(for: .tooLong) ?? layout
    }

    @ObservationIgnored private var approvedPanelID: String?
    /// How many typed instructions had gone out before the one now being sent.
    @ObservationIgnored private var textsBefore: Int?
    @ObservationIgnored private var lastRects: [[Int]] = []
    @ObservationIgnored private var panelRevision: UInt64 = 0
    @ObservationIgnored private var panelUpdate: Task<Void, Never>?

    // This task has not sent text. Never cancel an in-flight runtime
    // command here. Once dispatch begins the ordinary busy gate applies.
    private func cancelPendingText() {
        guard waitingForPanel else { return }
        waitingForPanel = false
        work?.cancel()
        work = nil
        busy = false
        model.textWasNotSent()
    }
    @ObservationIgnored private var auxiliaryChain: Task<Void, Never>?
    // The audio gate drops future transcripts. Also invalidate speech still
    // waiting behind another command, even if typing has since been dismissed.
    @ObservationIgnored private var speechGeneration: UInt64 = 0

    private func auxiliary(_ command: RuntimeSession.Command) {
        guard let runtime else { return }
        // The host ends a session that sends a goal or dial while paused. Pausing leaves the mic on,
        // so a finished sentence is dropped here with a hint; spoken "stop" takes its own path.
        if model.phase == .paused {
            switch command {
            case .goal:
                model.showNotice("Paused. Resume, then say it again.", kind: .status)
                refresh()
                return
            case .dial: return
            default: break
            }
        }
        let id = attempt
        if case .onset = command { speechGeneration &+= 1 }
        let previous = auxiliaryChain
        let generation = speechGeneration
        let revision = panelRevision
        let barrier = runtime.textFence(observedEvents: observedEvents)
        // A stalled earlier socket operation must not indefinitely delay an
        // interruption. Stop uses the independent helper channel.
        var deadline: Task<Void, Never>?
        if liveMedia, case .onset = command {
            deadline = Task.detached {
                do { try await Task.sleep(for: .milliseconds(250)) } catch { return }
                if !Task.isCancelled { runtime.interruptionTimedOut() }
            }
        }
        auxiliaryChain = Task { [weak self, deadline] in
            defer { deadline?.cancel() }
            await previous?.value
            guard !Task.isCancelled, self?.attempt == id else { return }
            switch command {
            case .islandRects(_, let id?):
                guard let self, self.panelRevision == revision, self.model.asks(about: id)
                    || self.model.phase == .acting && self.model.shelf?.panelID == id else { return }
            case .onset, .goal:
                guard let self, self.attempt == id, generation == self.speechGeneration,
                      !self.model.muted, !self.model.canBecomeKey else { return }
            default: break
            }
            do {
                try await runtime.perform(command, textFence:barrier)
                if case .islandRects = command, let self, self.attempt == id, self.panelRevision == revision {
                    self.panelUpdate = nil
                }
            }
            catch is RuntimeSession.DialRefused {
                guard let self, self.attempt == id, case let .dial(ref, view, _, _) = command,
                      self.model.phase == .ready, self.shelf?.dials["\(view):\(ref)"] != nil else { return }
                self.model.showNotice("I couldn’t verify that adjustment. Check the control and try again.")
                self.refresh()
            }
            catch {
                guard let self, self.attempt == id else { return }
                if case .islandRects = command { self.fail(error); return }
                if case InstalledRuntime.Failure.invalidInput = error { return }
                self.fail(error)
            }
        }
    }

    func consentGiven() { apply(model.consentGiven()) }
    func consentDeclined() { apply(model.consentDeclined()) }
    /// The audio gate closes first, at the capture boundary, whatever the host is doing; the host is
    /// told afterwards (and right after any command still in flight). Unmuting waits for the host.
    func toggleMute() {
        if liveMedia && model.isLive { stop(); return }
        approvedPanelID = nil
        runtime?.invalidateQueuedText()
        cancelPendingText()
        let muting = model.isLive && !model.muted
        if muting {
            speechGeneration &+= 1
            voice.setMuted(true)
        }
        if busy {
            if muting { deferredMute = true }
            return
        }
        apply(model.toggleMute())
    }
    @ObservationIgnored private var deferredMute = false
    func togglePause() {
        if liveMedia && model.isLive { stop(); return }
        approvedPanelID = nil
        runtime?.invalidateQueuedText()
        cancelPendingText()
        guard !busy else { return }
        speechGeneration &+= 1
        apply(model.togglePause())
    }
    func openText() {
        guard !liveMedia, !busy, model.canOpenText else { return }
        #if DEBUG
        // An explicit tap on the Dev keyboard can bring back its practice
        // window. Never reclaim focus on submission or replay a blocked draft.
        pendingKeyboard?.cancel()
        if let focusPractice, let front = practiceIsFront, !front() {
            focusPractice()
            // AppKit can finish activating the child after makeKeyAndOrderFront
            // and take the keyboard back. Only open once activation has settled.
            if !front() {
                pendingKeyboard = Task { [weak self] in
                    let deadline = ContinuousClock.now + .milliseconds(500)
                    while !front(), ContinuousClock.now < deadline {
                        do { try await Task.sleep(for: .milliseconds(15)) } catch { return }
                    }
                    guard !Task.isCancelled, let self, !busy, model.canOpenText else { return }
                    if front() {
                        beginTyping()
                    } else {
                        model.showNotice("Click the practice window, then the keyboard.")
                        refresh()
                    }
                }
                return
            }
        }
        #endif
        beginTyping()
    }
    private func beginTyping() {
        speechGeneration &+= 1
        voice.textBegan()
        if [.held, .thinking, .acting].contains(model.phase) { auxiliary(.typing) }
        apply(model.openText())
    }
    #if DEBUG
    // Only the offline runtime sets these. A local plan can arm a cue before
    // the key-up for the Return that sent the goal. Keep the editor until
    // release, rather than exempting any input from the helper's takeover rule.
    @ObservationIgnored var practiceIsFront: (() -> Bool)?
    @ObservationIgnored var focusPractice: (() -> Void)?
    @ObservationIgnored private var pendingKeyboard: Task<Void, Never>?
    @ObservationIgnored var practiceReturnDown: (() -> Bool)?
    @ObservationIgnored private var pendingSubmit: Task<Void, Never>?
    #endif

    func updateDraft(_ value: String) {
        #if DEBUG
        if draft != value { pendingSubmit?.cancel() }
        #endif
        model.updateDraft(value)
    }
    func submitDraft() {
        // The session ended while they typed. This Return sends nothing and gives the keyboard back.
        guard model.isLive else { dismissText(); return }
        guard !busy, model.canSubmitDraft else { return }
        #if DEBUG
        pendingSubmit?.cancel()
        if let down = practiceReturnDown, down() {
            pendingSubmit = Task { [weak self] in
                let deadline = ContinuousClock.now + .seconds(2)
                while down() {
                    guard ContinuousClock.now < deadline else { return }
                    do { try await Task.sleep(for: .milliseconds(10)) } catch { return }
                }
                guard !Task.isCancelled else { return }
                self?.sendDraft()
            }
            return
        }
        #endif
        sendDraft()
    }

    private func sendDraft() {
        guard !busy, model.canSubmitDraft else { return }
        #if DEBUG
        if practiceIsFront?() == false {
            voice.textEnded()
            _ = model.dismissText()
            model.showNotice("Draft saved · Reopen the keyboard.")
            refresh()
            return
        }
        #endif
        voice.textEnded()
        apply(model.submitDraft())
    }
    func dismissText() {
        voice.textEnded()
        apply(model.dismissText())
    }
    func showDetails() {
        let name = profiles.first { $0.id == selectedProfile }?.name
        model.showDetails([.text(ConsentCopy.summary(voice: effectiveVoice, modelName: name,
                                                     decide: capabilities["decide"] == true,
                                                     supervised: capabilities["supervised"] == true, screenshots: sharingScreenshots,
                                                     autopilot: capabilities["autopilot"] == true))])
        refresh()
    }
    func showShortcutNote(_ words: String, kind: ShelfKind = .warn) {
        guard runtime == nil else { return }
        model.showNotice(words, kind: kind)
        refresh()
    }

    func changeSetting(_ action: RuntimeSession.Setting) {
        guard setting == nil || (action == .emergency && setting != .emergency) else { return }
        guard action != .enable || runtime == nil else { return }
        setting = action
        stop() // Send direct Stop before any daemon or storage work.
        // Turning Preview off (or the emergency cutoff) voids the mirror: nothing may be described as
        // on until the host is asked again.
        if action != .enable { capabilities = [:] }
        let id = attempt
        let previous = settingsWork
        settingsWork = Task {
            // Order emergency shutdown after any already-sent enable.
            await previous?.value
            let message: String
            var kind = ShelfKind.status
            do {
                try await RuntimeSession.change(action, connections: connections)
                retryDisable = false
                previewDisabled = action != .enable
                switch action {
                case .enable: message = "Preview is on. Open it when ready."
                case .disable: message = "Preview is off."
                case .emergency: message = "Preview and computer use are off."
                }
            } catch InstalledRuntime.Failure.saveFailed {
                kind = .warn
                if action != .enable {
                    previewDisabled = true
                    retryDisable = true
                }
                message = action == .enable ? "Couldn’t save. Check Apex Deck." : "Off for now. Retry before restarting."
            } catch {
                kind = .warn
                retryDisable = true
                message = action == .emergency ? "Cutoff unconfirmed. Check Deck." : "Change unconfirmed. Check Deck."
            }
            guard setting == action else { return }
            setting = nil
            settingsWork = nil
            guard attempt == id else { return }
            model.showNotice(message, kind: kind)
            refresh()
        }
    }

    func stop() {
        release()
        _ = model.stop()
        refresh()
    }

    private func release() {
        attempt = UUID()
        runtime?.stop()
        // Nothing goes out after that, so what hasn't by now never will.
        if let textsBefore, runtime?.textsSent == textsBefore { model.textWasNotSent() }
        textsBefore = nil
        runtime = nil
        voice.end()
        auxiliaryChain?.cancel()
        auxiliaryChain = nil
        approvedPanelID = nil
        panelUpdate = nil
        waitingForPanel = false
        lastRects = []
        deferredMute = false
        pendingSwitchNotice = nil
        work?.cancel()
        work = nil
        lastEscape = nil
        busy = false
    }

    private func fail(_ error: Error) {
        #if APEX_DRIVER_PRACTICE
        NSLog("[Driver Dev] Session failed in %@ (%@)", String(describing: model.phase), String(describing: error))
        #endif
        let message: String
        switch error as? InstalledRuntime.Failure {
        case .disabled:
            previewDisabled = true
            message = "Turn on Preview in the menu bar."
        case .busy: message = "Desktop busy. Try again when it’s free."
        case .untrusted: message = "Couldn’t verify Apex Deck. Reinstall it."
        case .unavailable: message = IslandModel.recovery
        case .invalidReply: message = "Unexpected reply. Check for an Apex Deck update."
        default: message = "Preview disconnected. Open it again to retry."
        }
        release()
        _ = model.lost(message)
        refresh()
    }

    /// A non-key panel cannot claim another app’s keys. No review is offered
    /// by this Preview protocol. Only text entry consumes a local Escape.
    @discardableResult
    func escapePressed(at now: ContinuousClock.Instant = .now) -> Bool {
        #if DEBUG
        pendingKeyboard?.cancel()
        #endif
        guard model.doubleEscapeStops else { return false }
        let typing = model.canBecomeKey
        if let lastEscape, now - lastEscape < .milliseconds(400) {
            stop()
        } else {
            lastEscape = now
            if typing { dismissText() }
        }
        return typing
    }

    private func refresh() {
        #if DEBUG
        // A phase change (including takeover or Stop) supersedes activation.
        pendingKeyboard?.cancel()
        pendingKeyboard = nil
        if !model.canBecomeKey {
            pendingSubmit?.cancel()
            pendingSubmit = nil
        }
        #endif
        // A box the person has already left takes nothing more once its session is over.
        if model.canBecomeKey, !model.isLive, boxHasKeys?() == false { _ = model.dismissText() }
        retract?.cancel()
        changed?()
        // While the box has the keyboard its sentence stays: hiding it would send the rest of their typing elsewhere.
        guard let shelf, !model.canBecomeKey, model.phase == .ready || model.phase == .ended || model.phase == .paused else { return }
        // A draggable word stays until Esc, a new goal, takeover, pause or Stop clears it.
        // Auto-hiding it would also revert a drag in progress (the word's onDisappear cancels).
        // A question waits for its answer.
        guard shelf.dials.isEmpty, shelf != model.question else { return }
        retract = Task { [weak self] in
            try? await Task.sleep(for: .seconds(shelf.kind == .warn ? 7 : 3))
            guard !Task.isCancelled, let self, self.model.shelf == shelf else { return }
            _ = self.model.escape()
            self.changed?()
        }
    }

    private func apply(_ effects: [IslandEffect]) {
        guard let effect = effects.first else { refresh(); return }
        let command: RuntimeSession.Command
        switch effect {
        case .stop: stop(); return
        case .reserve: command = .reserve
        case .consent:
            runtime?.setConsentOptions(.init(profile: selectedProfile, voice: voiceMode))
            command = .consent
        case .pause: command = .pause
        case .resume: command = .resume
        case .mute: command = .mute
        case .unmute: command = .unmute
        case .text(let text):
            command = .text(text)
            textsBefore = runtime?.textsSent
        case .continueDriving: command = .continueDriving
        }
        guard let runtime, !busy else { stop(); return }
        busy = true
        let id = attempt
        refresh() // Give up key focus before sending a typed command.
        guard attempt == id else { return } // Losing the display can stop synchronously.
        // Closing the editor may enqueue a smaller panel behind an earlier
        // update. The host must see that frame before accepting the text.
        let bounds: Task<Void, Never>?
        if case .text = effect { bounds = panelUpdate } else { bounds = nil }
        let revision = panelRevision
        let textFence = runtime.textFence(observedEvents: observedEvents)
        waitingForPanel = bounds != nil
        work = Task { [weak self] in
            do {
                if let bounds {
                    await bounds.value
                    guard !Task.isCancelled, let self, self.attempt == id, self.waitingForPanel,
                          self.panelRevision == revision, self.panelUpdate == nil else { return }
                    self.waitingForPanel = false
                }
                try await runtime.perform(command, textFence: textFence)
                guard let self, self.attempt == id else { return }
                self.busy = false
                self.work = nil
                switch effect {
                case .reserve:
                    self.previewDisabled = false
                    _ = self.model.reserved()
                    self.refresh()
                    // The consent words must match what the host will do, so they come from its switches
                    // as they are now, not from a menu that may never have opened since login.
                    do {
                        let settings = try await self.fetchDriverSettings()
                        guard self.attempt == id else { return }
                        guard settings.capabilities != nil else {
                            throw InstalledRuntime.Failure.invalidReply
                        }
                        self.adopt(settings)
                        if let selectedID = self.selectedAgentID,
                           let chosen = self.agents.first(where: { $0.id == selectedID && $0.canDrive }),
                           let pid = chosen.profileID {
                            if self.selectedProfile == nil || !self.profiles.contains(where: { $0.id == self.selectedProfile }) {
                                self.selectedProfile = pid
                            }
                        } else if !self.profiles.contains(where: { $0.id == self.selectedProfile }),
                                  let fallback = self.activeAgent,
                                  let pid = fallback.profileID {
                            self.selectedProfile = pid
                        }
                    } catch {
                        guard self.attempt == id else { return }
                        self.fail(error)
                        return
                    }
                    guard self.attempt == id, self.model.phase == .consent else { return }
                    let profileConfirmed = self.selectedProfile.map { pid in
                        self.profiles.contains { $0.id == pid }
                    } ?? false
                    if self.liveMedia && (!profileConfirmed || self.capabilities["voice_cloud"] != true || self.capabilities["decide"] != true) {
                        self.stop()
                        self.model.showNotice("Live needs cloud voice, model decisions and a tested model.")
                        self.refresh()
                        return
                    }
                    if !self.liveMedia, profileConfirmed,
                       AgentSelectionPolicy.shouldSkipConsent(
                           selectedAgentID: self.selectedAgentID,
                           activeAgent: self.activeAgent,
                           selectedProfile: self.selectedProfile
                       ) {
                        self.apply(self.model.autoConsentForFullAccess())
                    } else {
                        if let notice = self.pendingSwitchNotice {
                            self.pendingSwitchNotice = nil
                            self.model.showNotice(notice, kind: .status)
                            self.refresh()
                        }
                        self.onNeedsConsent?()
                    }
                case .consent:
                    self.model.consentAccepted()
                    if let notice = self.pendingSwitchNotice {
                        self.pendingSwitchNotice = nil
                        self.model.showNotice(notice, kind: .status)
                    }
                    // The host refuses a voice route whose protected switch is off; then voice stays off.
                    let route: VoiceMode = runtime.lastRefusal == nil ? self.voiceMode : .off
                    self.model.setAudio(cloud: route == .cloud || route == .live)
                    if self.liveMedia {
                        guard route == .live, self.voice.begin(.live) else { self.stop(); return }
                        self.model.showNotice("Connecting screen and microphone…", kind: .status)
                        self.refresh()
                        return
                    }
                    if route != .off, !self.voice.begin(route) {
                        self.model.showNotice("Voice isn’t available. Typing still works.")
                    } else if self.voiceMode != .off, route == .off {
                        self.model.showNotice("Voice is turned off in the menu. Typing still works.")
                    }
                    self.refresh()
                default:
                    if case .mute = effect { self.voice.setMuted(true) }
                    if case .unmute = effect { self.voice.setMuted(false) }
                    self.model.acknowledged(effect)
                    self.refresh()
                }
                if self.deferredMute {
                    self.deferredMute = false
                    if !self.model.muted { self.apply(self.model.toggleMute()) }
                }
            } catch is RuntimeSession.TextSuperseded {
                guard let self, self.attempt == id else { return }
                self.busy = false
                self.work = nil
                // Preserve the unsent draft and the incoming takeover/cue.
                self.model.textWasNotSent()
                self.refresh()
                if self.deferredMute {
                    self.deferredMute = false
                    if !self.model.muted { self.apply(self.model.toggleMute()) }
                }
            } catch {
                guard let self, self.attempt == id else { return }
                self.fail(error)
            }
        }
    }
}
