import Foundation

extension InstalledRuntime {
    struct Connections: Sendable {
        let service: @Sendable () throws -> RuntimeSocket
        let activate: @Sendable () throws -> Void
        let helper: @Sendable () throws -> RuntimeSocket

        static let installed = Connections(
            service: {
                let home = FileManager.default.homeDirectoryForCurrentUser
                return try RuntimeSocket.connect(serviceSocket(home: home), to: .service)
            },
            activate: InstalledRuntime.activate,
            helper: {
                let home = FileManager.default.homeDirectoryForCurrentUser
                return try RuntimeSocket.connect(helperSocket(home: home), to: .helper)
            }
        )
    }
}

/// One instance per explicit attempt. Never reconnect a reserved session.
/// The serial queue owns the protocol state. Only the stop gate crosses queues.
final class RuntimeSession: @unchecked Sendable {
    typealias Failure = InstalledRuntime.Failure
    enum Command: Sendable {
        case reserve, consent, pause, resume, mute, unmute, text(String)
        // C3 additions. Valid only once the session is ready (island_rects: from reserved).
        case goal(String, source: GoalSource, utterance: UInt64?, epoch: UInt64?)
        case onset(epoch: UInt64, utterance: UInt64)
        case continueDriving
        /// The person opened the text field over a held task: it must not go on by itself while they write.
        case typing
        case dial(ref: String, view: UInt64, op: DialOp, value: Double?)
        case islandRects([[Int]], panelID: String? = nil)
        /// Ask the host for an ephemeral cloud-voice credential (C3 `voice_token`).
        case voiceToken(CloudProvider)
    }
    enum GoalSource: String, Sendable { case typed, speech }
    enum DialOp: String, Sendable { case begin, set, end, revert }
    struct DialRefused: Error {}
    enum Setting: String, Sendable, CaseIterable {
        case enable, disable, emergency
    }

    enum State: String, Decodable {
        case enabled, disabled, saveFailed = "save_failed"
        case reserved, ready, paused, busy, unavailable, ended
    }
    struct Reply: Decodable {
        let version: Int
        let state: State
        let session: String?
        /// Echo of the numbered command this answers; absent on opening replies.
        let seq: UInt64?
        // `voice_token` success carries these; a refusal carries `refused`. Replies keep the
        // session's own state (`ready`/`paused`) so this decoder never meets an unknown state.
        let token: String?
        let expires_at: UInt64?
        let model: String?
        let refused: String?
    }
    private struct Request: Encodable {
        let version = 1
        let op: String
        let session: String?
        let seq: UInt64?
        var text: String?
        var source: String?
        var utterance: UInt64?
        var epoch: UInt64?
        var ref: String?
        var view: UInt64?
        // DEVIATION: C3 names this `op` too, which collides with the verb key.
        var dial_op: String?
        var value: Double?
        var rects: [[Int]]?
        var panel_id: String?
        var profile: String?
        var agent_id: String?
        var voice: String?
        var route: String?
        // The app the person was in at Option+Space (goal only): pid, bundle id, front window number.
        var app_pid: UInt64?
        var app_bundle: String?
        var app_window: UInt64?
    }

    /// Consent options (C3 `consent.profile` / `consent.voice`). Set before `.consent`.
    struct ConsentOptions: Sendable, Equatable {
        var profile: String?
        var voice: VoiceMode = .off
        var agentID: String?

        static func validAgentID(_ id: String) -> Bool {
            (1...128).contains(id.unicodeScalars.count)
                && id == id.trimmingCharacters(in: .whitespacesAndNewlines)
                && !id.unicodeScalars.contains { $0.value <= 0x1f || (0x7f...0x9f).contains($0.value) }
        }
    }
    private var consentOptions = ConsentOptions()
    func setConsentOptions(_ options: ConsentOptions) { gate.withLock { consentOptions = options } }

    private let queue = DispatchQueue(label: "dev.apexdeck.driver.preview", qos: .userInitiated)
    private let connections: InstalledRuntime.Connections
    private let onLoss: @Sendable () -> Void
    private let onEvent: @Sendable (RuntimeEvent, UInt64) -> Void
    // Local only. Neither revision is serialized or inferred from UI text.
    struct TextFence: Equatable, Sendable {
        var events: UInt64 = 0
        var local: UInt64 = 0
    }
    private var currentText = TextFence()
    private var texts = 0
    /// How many typed instructions have gone out, answered or not.
    var textsSent: Int { gate.withLock { texts } }
    func textFence(observedEvents: UInt64) -> TextFence {
        gate.withLock { TextFence(events: observedEvents, local: currentText.local) }
    }
    func invalidateQueuedText() { gate.withLock { currentText.local &+= 1 } }
    /// Events we could not decode or did not know. Counted, never fatal.
    let ignoredEvents = EventTally()
    private var seq: UInt64 = 0
    private var tokenReply: Reply?
    private var lastReply: Reply?
    private var session: String?
    private var state: State?

    private let gate = NSLock()
    private var monitors: [DispatchSourceRead] = []
    private var stopped = false
    private var service: RuntimeSocket?
    private var fence: (socket: RuntimeSocket, frame: Data)?

    /// Where each goal learns which app the person was in. Tests inject their own.
    private let targetHint: @Sendable () -> TargetMemory.Snapshot?

    init(connections: InstalledRuntime.Connections = .installed,
         targetHint: @escaping @Sendable () -> TargetMemory.Snapshot? = { TargetMemory.current },
         onEvent: @escaping @Sendable (RuntimeEvent, UInt64) -> Void = { _, _ in },
         onLoss: @escaping @Sendable () -> Void) {
        self.targetHint = targetHint
        self.connections = connections
        self.onEvent = onEvent
        self.onLoss = onLoss
    }

    /// Deliver one stream line if it is an event. False ⇒ it was a reply.
    private func route(_ line: Data) -> Bool {
        switch RuntimeEvent.classify(line) {
        case .event(let event):
            let revision = gate.withLock {
                switch event {
                case .takeover, .confirm, .ended, .phase: currentText.events &+= 1
                case .shelf, .confirmCleared: break
                }
                return currentText.events
            }
            onEvent(event, revision)
            return true
        case .ignoredEvent: ignoredEvents.ignore(); return true
        case .reply: return false
        }
    }

    /// Consume buffered events. A non-event line while no command is in flight,
    /// or EOF, is revocation or a protocol error.
    private func drainService(_ socket: RuntimeSocket) throws {
        for line in try socket.drainLines() where !route(line) { throw Failure.invalidReply }
    }

    /// Next reply line, delivering any events that arrive before it.
    private func streamReply(_ socket: RuntimeSocket, timeout: Duration) throws -> Data {
        let deadline = ContinuousClock.now + timeout
        while true {
            let line = try socket.nextLine(timeout: ContinuousClock.now.duration(to: deadline))
            if !route(line) { return line }
        }
    }

    deinit { stop() }

    func stop() { finish(lost: false) }
    func interruptionTimedOut() { finish(lost: true) }

    private func finish(lost: Bool) {
        let first = gate.withLock {
            guard !stopped else { return false }
            stopped = true
            // Do not enqueue cancellation behind a blocked daemon reply. A
            // level-triggered helper EOF would otherwise keep firing.
            for monitor in monitors { monitor.cancel() }
            monitors.removeAll()
            // Pre-encoded and nonblocking. Closing the service channel also
            // revokes ownership, even if this best-effort write fails.
            if let fence { try? fence.socket.sendLine(fence.frame) }
            service?.interrupt()
            fence = nil
            service = nil
            return true
        }
        if first && lost { onLoss() }
    }

    // Called under gate so Stop cannot miss a newly installed source.
    private func watch(_ channel: RuntimeSocket, on monitorQueue: DispatchQueue, events: Bool = false) {
        let monitor = DispatchSource.makeReadSource(fileDescriptor: channel.fd, queue: monitorQueue)
        monitor.setEventHandler { [weak self, channel] in
            guard let self else { return }
            if events {
                // Runs on the session queue, so it never races a reply read.
                do { try self.drainService(channel) } catch { self.finish(lost: true) }
            } else if channel.hasPendingInput() {
                // Idle input can only mean revocation, EOF, or a protocol error.
                self.finish(lost: true)
            }
        }
        monitor.setCancelHandler { [channel] in withExtendedLifetime(channel) {} }
        monitors.append(monitor)
        monitor.resume()
    }

    struct TextSuperseded: Error {}

    func perform(_ command: Command, textFence: TextFence = .init()) async throws {
        if case .text(let value) = command {
            guard value.utf8.count <= 1024, !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else { throw Failure.invalidInput }
        }
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
                queue.async {
                    do {
                        try self.process(command, textFence: textFence)
                        if case .voiceToken = command { self.tokenReply = self.lastReply }
                        // Inspect the matching reply here, before another command can replace it.
                        if case .dial = command, self.lastReply?.refused != nil {
                            continuation.resume(throwing: DialRefused())
                            return
                        }
                        continuation.resume()
                    } catch is TextSuperseded {
                        // Nothing was sent and the session is still valid.
                        continuation.resume(throwing: TextSuperseded())
                    } catch {
                        // The caller owns command errors. A generic loss callback
                        // racing that error would hide the specific recovery cue.
                        // Input refused before anything was sent leaves the session intact.
                        if error as? Failure != .invalidInput {
                            self.finish(lost: self.state != nil && error as? Failure == .disconnected)
                        }
                        continuation.resume(throwing: error)
                    }
                }
            }
        } onCancel: {
            self.stop()
        }
    }

    private func connectService() throws -> RuntimeSocket {
        do { return try connections.service() }
        catch Failure.unavailable {
            guard !gate.withLock({ stopped }) else { throw Failure.cancelled }
            try connections.activate()
            let deadline = ContinuousClock.now + .seconds(4)
            while ContinuousClock.now < deadline {
                guard !gate.withLock({ stopped }) else { throw Failure.cancelled }
                Thread.sleep(forTimeInterval: 0.05)
                do { return try connections.service() }
                catch Failure.unavailable { continue }
            }
            throw Failure.unavailable
        }
    }

    // Settings use a separate authenticated connection, even when a command
    // is awaiting a reply. Never send a session, text or caller-supplied path.
    static func change(_ setting: Setting, connections: InstalledRuntime.Connections) async throws {
        try await Task.detached(priority: .userInitiated) {
            let client = RuntimeSession(connections: connections, onLoss: {})
            let socket = try client.connectService()
            let request = Request(op: setting.rawValue, session: nil, seq: nil, text: nil)
            try socket.sendLine(JSONEncoder().encode(request) + [10])
            let data = try socket.reply(timeout: .seconds(5))
            guard let reply = try? JSONDecoder().decode(Reply.self, from: data),
                  reply.version == 1, reply.session == nil else { throw Failure.invalidReply }
            if reply.state == .saveFailed { throw Failure.saveFailed }
            guard reply.state == (setting == .enable ? .enabled : .disabled) else { throw Failure.invalidReply }
        }.value
    }

    /// The host's own waits are longer than 2 s for these (10 s to mint a credential, 3 s for a dial).
    /// Giving up earlier would end the whole session instead of reading the host's refusal.
    static func replyTimeout(_ op: String) -> Duration {
        switch op {
        case "voice_token": return .seconds(12)
        case "dial": return .seconds(4)
        default: return .seconds(2)
        }
    }

    private func process(_ command: Command, textFence: TextFence) throws {
        guard !gate.withLock({ stopped }) else { throw Failure.cancelled }
        let op: String
        let expected: State
        var text: String?
        var extra: ((inout Request) -> Void)?
        switch (state, command) {
        case (nil, .reserve):
            op = "reserve"
            expected = .reserved
            let socket = try connectService()
            try gate.withLock {
                guard !stopped else { throw Failure.cancelled }
                service = socket
            }
        case (.reserved, .consent):
            op = "consent"; expected = .ready
            let options = gate.withLock { consentOptions }
            extra = {
                $0.voice = options.voice.rawValue
                if let id = options.profile, !id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, id.utf8.count <= 128 {
                    $0.profile = id
                    if let agent = options.agentID, ConsentOptions.validAgentID(agent) { $0.agent_id = agent }
                }
            }
        case (.ready, .pause): op = "pause"; expected = .paused
        case (.paused, .resume): op = "resume"; expected = .ready
        case (.ready, .mute), (.paused, .mute): op = "mute"; expected = state ?? .ended
        case (.ready, .unmute), (.paused, .unmute): op = "unmute"; expected = state ?? .ended
        case (.ready, .text(let value)):
            op = "text"
            expected = .ready
            text = value
        case (.ready, .goal(let value, let source, let utterance, let epoch)):
            guard (1...1024).contains(value.count),
                  !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  (source == .speech) == (utterance != nil && epoch != nil),
                  source == .speech || (utterance == nil && epoch == nil) else { throw Failure.invalidInput }
            op = "goal"; expected = .ready
            let app = targetHint()
            extra = {
                $0.text = value; $0.source = source.rawValue; $0.utterance = utterance; $0.epoch = epoch
                if let app {
                    $0.app_pid = UInt64(app.pid); $0.app_bundle = app.bundle; $0.app_window = app.window.map(UInt64.init)
                }
            }
        case (.ready, .onset(let epoch, let utterance)):
            op = "onset"; expected = .ready
            extra = { $0.epoch = epoch; $0.utterance = utterance }
        case (.paused, .onset(let epoch, let utterance)):
            // The host accepts speech onset while paused (it only fences). Pausing does not stop the
            // mic, so this must not end the session.
            op = "onset"; expected = .paused
            extra = { $0.epoch = epoch; $0.utterance = utterance }
        case (.ready, .continueDriving): op = "continue"; expected = .ready
        case (.ready, .typing): op = "typing"; expected = .ready
        case (.ready, .dial(let ref, let view, let dialOp, let value)):
            guard ref.wholeMatch(of: /e[1-9][0-9]{0,3}/) != nil, view >= 1,
                  (dialOp == .set) == (value != nil), value?.isFinite ?? true else { throw Failure.invalidInput }
            op = "dial"; expected = .ready
            extra = { $0.ref = ref; $0.view = view; $0.dial_op = dialOp.rawValue; $0.value = value }
        case (.ready, .voiceToken(let provider)), (.paused, .voiceToken(let provider)):
            op = "voice_token"; expected = state ?? .ended
            extra = { $0.route = provider.rawValue }
        case (.reserved, .islandRects(let rects, let id)), (.ready, .islandRects(let rects, let id)),
             (.paused, .islandRects(let rects, let id)):
            guard rects.count <= 4, rects.allSatisfy({ $0.count == 4 && $0[2] > 0 && $0[3] > 0 }) else {
                throw Failure.invalidInput
            }
            if let id {
                guard id.wholeMatch(of:/[a-f0-9]{32}/) != nil, !rects.isEmpty else { throw Failure.invalidInput }
                // Pause can finish before this queued readback. Drop the
                // obsolete echo without ending the session or using a seq.
                if state == .paused { return }
                guard state == .ready else { throw Failure.invalidInput }
            }
            op = "island_rects"; expected = state ?? .ended
            extra = { $0.rects = rects; $0.panel_id = id }
        case (.paused, .goal), (.paused, .dial), (.paused, .typing):
            // The host would end the session for these. Refused before sending, the session stays.
            throw Failure.invalidInput
        default: throw Failure.cancelled
        }
        let nextSeq = session == nil ? nil : seq + 1
        var request = Request(op: op, session: session, seq: nextSeq, text: text)
        extra?(&request)
        let frame = try JSONEncoder().encode(request) + [10]
        // Events may already be queued behind an idle period. Consume them first.
        if session != nil, let service = gate.withLock({ service }) { try drainService(service) }
        let submitted: RuntimeSocket? = try gate.withLock {
            guard !stopped, let service else { throw Failure.cancelled }
            guard !service.isClosedByPeer(), fence?.socket.hasPendingInput() != true else { throw Failure.disconnected }
            // A buffered takeover may have been read above while its UI
            // callback is still pending. Never send or sequence stale text.
            if case .text = command, currentText != textFence { throw TextSuperseded() }
            if case .islandRects(_, .some) = command, currentText != textFence { return nil }
            // Counted first: a line that fails halfway may have arrived.
            if case .text = command { texts += 1 }
            try service.sendLine(frame)
            if let nextSeq { seq = nextSeq }
            return service
        }
        guard let socket = submitted else { return }
        let data = session == nil ? try socket.reply(timeout: .seconds(10))
                                  : try streamReply(socket, timeout: Self.replyTimeout(op))
        guard let reply = try? JSONDecoder().decode(Reply.self, from: data),
              reply.version == 1 else { throw Failure.invalidReply }
        lastReply = reply
        if reply.state == .ended { throw Failure.disconnected }
        if reply.state == .disabled && expected == .reserved { throw Failure.disabled }
        if reply.state == .busy { throw Failure.busy }
        if reply.state == .unavailable { throw Failure.unavailable }
        // The host echoes the seq of the command it answers (C3); an echo of any other seq is a protocol error.
        if session != nil, let echoed = reply.seq, echoed != seq { throw Failure.invalidReply }
        guard reply.state == expected else { throw Failure.invalidReply }
        if expected == .reserved {
            guard let id = reply.session, id.utf8.count == 64,
                  id.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) })
            else { throw Failure.invalidReply }
            let helper = try connections.helper()
            let stopFrame = try JSONSerialization.data(withJSONObject: [
                "jsonrpc": "2.0", "id": 1, "method": "driver/stop",
                "params": ["session": id, "version": 1] as [String: Any]
            ] as [String: Any]) + [10]
            try gate.withLock {
                guard !stopped else { throw Failure.cancelled }
                fence = (helper, stopFrame)
            }
            session = id
        } else if let id = reply.session, id != session {
            throw Failure.invalidReply
        }
        // Events that raced the reply are consumed here, not mistaken for loss.
        if expected != .reserved { try drainService(socket) }
        try gate.withLock {
            guard !stopped, let fence, !socket.isClosedByPeer(), !fence.socket.hasPendingInput()
            else { throw Failure.disconnected }
            if expected == .reserved {
                // Only the daemon sends replies. Serialize its monitor with reply reads.
                // The Stop channel must revoke even when a daemon read is stalled.
                watch(socket, on: queue, events: true)
                watch(fence.socket, on: .global(qos: .userInitiated))
            }
            state = expected
        }
    }

    /// An ephemeral client credential for one cloud-voice connection. Never persisted or logged.
    struct VoiceToken: Sendable, Equatable { let token: String; let expiresAt: UInt64; let model: String }

    /// C3 `voice_token`: the host mints it only while `voice_cloud` is on. A refusal throws `.unavailable`.
    func voiceToken(_ provider: CloudProvider) async throws -> VoiceToken {
        try await perform(.voiceToken(provider))
        let reply = queue.sync { defer { tokenReply = nil }; return tokenReply }
        guard let reply, reply.refused == nil, let token = reply.token, !token.isEmpty, token.utf8.count <= 4096,
              let expires = reply.expires_at, let model = reply.model, !model.isEmpty, model.utf8.count <= 128
        else { throw Failure.unavailable }
        return VoiceToken(token: token, expiresAt: expires, model: model)
    }

    // MARK: Settings-opening ops (own authenticated connection, no seq)

    struct Profile: Equatable, Sendable {
        let id: String
        let name: String
        let level: String
        /// The model passed the click-by-pixel image test when it was tested, so each step may carry
        /// a screenshot of the window. Decided by the host, never by a switch.
        var vision = false
    }

    /// `capability` op. `decide|supervised|autopilot|voice_local|voice_cloud`. Throws saveFailed.
    static func setCapability(_ name: String, on: Bool, connections: InstalledRuntime.Connections) async throws {
        try await Task.detached(priority: .userInitiated) {
            let client = RuntimeSession(connections: connections, onLoss: {})
            let socket = try client.connectService()
            let request: [String: Any] = ["version": 1, "op": "capability", "name": name, "on": on]
            try socket.sendLine(JSONSerialization.data(withJSONObject: request) + [10])
            let data = try socket.reply(timeout: .seconds(5))
            guard let reply = try? JSONDecoder().decode(Reply.self, from: data),
                  reply.version == 1, reply.session == nil else { throw Failure.invalidReply }
            if reply.state == .saveFailed { throw Failure.saveFailed }
            guard reply.state == (on ? .enabled : .disabled) else { throw Failure.invalidReply }
        }.value
    }

    /// Why the host refused part of the last accepted command (`refused` on a reply), if it did.
    var lastRefusal: String? { queue.sync { lastReply?.refused } }

    /// The protected flags as the host holds them (`profiles` reply).
    struct Capabilities: Sendable, Equatable {
        var decide = false, supervised = false, voiceLocal = false, voiceCloud = false
        /// Act without a per-action ⌘↵. Requires `supervised`; the host clears it with either.
        var autopilot = false
        /// The Host said that it does only what the person asked for (`rules` op). Not one of its switches.
        var onlyAsked = false
        /// Older Hosts reject the optional agent_id on consent.
        var fullAccessActions = false
    }

    struct DriverSettings: Equatable, Sendable {
        var profiles: [Profile] = []
        var capabilities: Capabilities?
        var agents: [DriverAgent] = []
        var qualifyTargets: [QualifyTarget] = []
    }

    /// `profiles` op: qualified model profiles, host capability flags, saved Deck agents, and qualification targets.
    static func driverSettings(connections: InstalledRuntime.Connections) async throws -> DriverSettings {
        try await Task.detached(priority: .userInitiated) {
            let client = RuntimeSession(connections: connections, onLoss: {})
            let socket = try client.connectService()
            try socket.sendLine(JSONSerialization.data(withJSONObject: ["version": 1, "op": "profiles"]) + [10])
            let data = try socket.nextLine(timeout: .seconds(5))
            var settings = try parseDriverSettings(data)
            if settings.capabilities?.supervised == true {
                let rules = rules(client)
                settings.capabilities?.onlyAsked = rules.onlyAsked
                settings.capabilities?.fullAccessActions = rules.fullAccessActions
            }
            return settings
        }.value
    }

    static func parseDriverSettings(_ data: Data) throws -> DriverSettings {
        DriverSettings(
            profiles: try parseProfiles(data),
            capabilities: try parseCapabilities(data),
            agents: try DriverWireParser.parseAgents(data),
            qualifyTargets: try DriverWireParser.parseQualifyTargets(data)
        )
    }

    /// `profiles` op: qualified model profiles and the host's real capability flags, for the menu.
    static func profilesAndCapabilities(connections: InstalledRuntime.Connections) async throws -> ([Profile], Capabilities?) {
        try await Task.detached(priority: .userInitiated) {
            let client = RuntimeSession(connections: connections, onLoss: {})
            let socket = try client.connectService()
            try socket.sendLine(JSONSerialization.data(withJSONObject: ["version": 1, "op": "profiles"]) + [10])
            let data = try socket.nextLine(timeout: .seconds(5))
            return (try parseProfiles(data), try parseCapabilities(data))
        }.value
    }

    /// `rules` op, on a connection of its own. A Host from before it hangs up without a word, and then the app says only
    /// what is true of any Host.
    private static func rules(_ client: RuntimeSession) -> (onlyAsked: Bool, fullAccessActions: Bool) {
        guard let socket = try? client.connectService(),
              (try? socket.sendLine(Data(#"{"version":1,"op":"rules"}"#.utf8) + [10])) != nil,
              let data = try? socket.nextLine(timeout: .seconds(2)) else { return (false, false) }
        return parseRules(data)
    }

    static func parseRules(_ data: Data) -> (onlyAsked: Bool, fullAccessActions: Bool) {
        struct Rules: Decodable {
            let version: Int
            let state: String
            let only_asked: Bool?
            let full_access_actions: Bool?
        }
        guard let reply = try? JSONDecoder().decode(Rules.self, from: data),
              reply.version == 1, reply.state == "rules" else { return (false, false) }
        return (reply.only_asked == true, reply.full_access_actions == true)
    }

    static func parseCapabilities(_ data: Data) throws -> Capabilities? {
        guard let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let raw = object["capabilities"] else { return nil }
        let base: Set<String> = ["decide", "supervised", "voice_local", "voice_cloud"]
        guard let flags = raw as? [String: Any], base.isSubset(of: flags.keys),
              Set(flags.keys).isSubset(of: base.union(["autopilot"])),
              let decide = flags["decide"] as? Bool, let supervised = flags["supervised"] as? Bool,
              let local = flags["voice_local"] as? Bool, let cloud = flags["voice_cloud"] as? Bool
        else { throw Failure.invalidReply }
        return Capabilities(decide: decide, supervised: supervised, voiceLocal: local, voiceCloud: cloud,
                            autopilot: decide && supervised && (flags["autopilot"] as? Bool ?? false))
    }

    /// `profiles` op: qualified model profiles for the menu. Reply, then EOF.
    static func profiles(connections: InstalledRuntime.Connections) async throws -> [Profile] {
        try await Task.detached(priority: .userInitiated) {
            let client = RuntimeSession(connections: connections, onLoss: {})
            let socket = try client.connectService()
            try socket.sendLine(JSONSerialization.data(withJSONObject: ["version": 1, "op": "profiles"]) + [10])
            let data = try socket.nextLine(timeout: .seconds(5))
            return try parseProfiles(data)
        }.value
    }

    private static let requiredProfilesReplyKeys: Set<String> = ["version", "state", "profiles"]
    private static let allowedProfilesReplyKeys: Set<String> = [
        "version", "state", "profiles", "capabilities", "agents", "qualify_targets"
    ]

    static func parseProfiles(_ data: Data) throws -> [Profile] {
        guard let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else {
            throw Failure.invalidReply
        }
        let keys = Set(object.keys)
        guard requiredProfilesReplyKeys.isSubset(of: keys),
              keys.isSubset(of: allowedProfilesReplyKeys),
              object["version"] as? Int == 1, object["state"] as? String == "profiles",
              let list = object["profiles"] as? [[String: Any]], list.count <= 32 else { throw Failure.invalidReply }
        return try list.map { item in
            guard Set(item.keys).isSubset(of: ["id", "name", "level", "vision"]),
                  item["vision"] == nil || item["vision"] is Bool,
                  let id = item["id"] as? String, !id.isEmpty, id.utf8.count <= 128,
                  let name = item["name"] as? String, !name.isEmpty, name.count <= 80,
                  let level = item["level"] as? String, ["preview", "supervised"].contains(level)
            else { throw Failure.invalidReply }
            return Profile(id: id, name: name, level: level, vision: item["vision"] as? Bool ?? false)
        }
    }

    private struct QualifyRequest: Encodable {
        let version: Int
        let op: String
        let target: String
    }

    /// `qualify` op: runs synthetic safety checks for a saved Deck agent or preset model.
    static func qualify(target: String, connections: InstalledRuntime.Connections) async throws -> QualifyOutcome {
        guard (1...128).contains(target.count),
              target.unicodeScalars.count <= 128,
              !target.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !target.unicodeScalars.contains(where: { $0.value <= 0x1F || (0x7F...0x9F).contains($0.value) })
        else { throw Failure.invalidInput }
        let client = RuntimeSession(connections: connections, onLoss: {})
        return try await withTaskCancellationHandler {
            try await Task.detached(priority: .userInitiated) {
                do {
                    guard !client.gate.withLock({ client.stopped }) else { throw Failure.cancelled }
                    let socket = try client.connectService()
                    try client.gate.withLock {
                        guard !client.stopped else { throw Failure.cancelled }
                        client.service = socket
                    }
                    let frame = try JSONEncoder().encode(QualifyRequest(version: 1, op: "qualify", target: target)) + [10]
                    try socket.sendLine(frame)
                    // Host allows 20 sequential 60s subscription checks + 3 vision trials + 30s headroom (1410s);
                    // wait 1440s so the socket does not cut off a still-running qualification.
                    // Task cancellation still closes the socket immediately via onCancel.
                    let data = try socket.nextLine(timeout: .seconds(1440))
                    return try DriverWireParser.parseQualifyOutcome(data)
                } catch {
                    if client.gate.withLock({ client.stopped }) { throw Failure.cancelled }
                    throw error
                }
            }.value
        } onCancel: {
            client.stop()
        }
    }
}
