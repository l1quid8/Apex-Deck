import Foundation
import Speech

/// OS-facing pieces behind a seam so the engine's wiring is testable with fakes.
protocol MicControl: AnyObject {
    func start(completion: @escaping @Sendable (Bool) -> Void)
    func stop()
}
extension MicSession: MicControl {}

enum VoiceEngineError: Error, Equatable {
    /// Cloud voice needs a route factory (ephemeral `voice_token` + chosen provider);
    /// without one the cloud route refuses to start and never falls back to local.
    case cloudUnavailable
}

struct VoiceEngineParts {
    var makeGate: @Sendable () -> AudioGate = { AudioGate() }
    var makeLocalRoute: @Sendable () -> VoiceRoute = { LocalSpeechRoute() }
    /// nil ⇒ cloud is not available (fail closed, never substitute the local route).
    /// Async because the route needs an ephemeral token minted by the host first.
    var makeCloudRoute: (@Sendable () async throws -> VoiceRoute)?
    var makeMic: @Sendable (AudioGate, VoiceRoute, @escaping @Sendable (String) -> Void,
                            @escaping @Sendable (MicSession.StopReason) -> Void) -> MicControl = { gate, route, lost, stopped in
        MicSession(gate: gate, route: route, onRouteLost: lost, onStopped: stopped)
    }
    var authorizeSpeech: @Sendable () async -> Bool = {
        switch SFSpeechRecognizer.authorizationStatus() {
        case .authorized: return true
        case .notDetermined:
            return await withCheckedContinuation { c in
                SFSpeechRecognizer.requestAuthorization { c.resume(returning: $0 == .authorized) }
            }
        default: return false
        }
    }
}

/// Mic → `AudioGate` → route → `SteeringController`. Events cross from route
/// threads to the main actor through one ordered stream. Nothing here can
/// approve anything: the steering controller only produces onset, goal, stop
/// and display output.
@MainActor
final class LiveVoiceEngine: VoiceEngine {
    private let parts: VoiceEngineParts
    private let steering = SteeringController()
    private var gate: AudioGate?
    private var route: VoiceRoute?
    private var mic: MicControl?
    private var pump: Task<Void, Never>?
    private var setup: Task<Void, Never>?
    private var continuation: AsyncStream<VoiceEvent>.Continuation?
    private var output: (@MainActor (SteeringOutput) -> Void)?
    private var generation = 0
    private var inText = false
    private var mutedBeforeText = false

    init(parts: VoiceEngineParts = VoiceEngineParts()) { self.parts = parts }

    private var live = false
    private var running = false
    var isRunning: Bool { running }

    func start(_ mode: VoiceMode, output: @escaping @MainActor (SteeringOutput) -> Void) throws {
        stop()
        let makeRoute: @Sendable () async throws -> VoiceRoute
        switch mode {
        case .off: return
        case .local:
            let local = parts.makeLocalRoute
            makeRoute = { local() }
        case .cloud, .live:
            guard let make = parts.makeCloudRoute else { throw VoiceEngineError.cloudUnavailable }
            makeRoute = make
        }
        let gate = parts.makeGate()
        let (stream, continuation) = AsyncStream.makeStream(of: VoiceEvent.self, bufferingPolicy: .bufferingNewest(256))
        generation += 1
        let mine = generation
        self.gate = gate
        live = mode == .live
        running = true
        self.output = output
        self.continuation = continuation
        steering.reset(epoch: gate.epoch)
        inText = false
        pump = Task { [weak self] in
            for await event in stream { self?.consume(event, generation: mine) }
        }
        let parts = self.parts
        setup = Task { [weak self] in
            if mode == .local || mode == .live, await parts.authorizeSpeech() == false {
                self?.failed(generation: mine); return
            }
            guard let self, self.generation == mine else { return }
            // The route (and, for cloud, its ephemeral token) is created here, off the start call.
            let route: VoiceRoute
            do { route = try await makeRoute() } catch { self.failed(generation: mine); return }
            guard self.generation == mine else { route.stop(); return }
            self.route = route
            do { try route.start { continuation.yield($0) } } catch { self.failed(generation: mine); return }
            let mic = parts.makeMic(gate, route, { continuation.yield(.routeLost(reason: $0)) }, { reason in
                if reason != .requested { continuation.yield(.routeLost(reason: "mic_" + reason.rawValue)) }
            })
            self.mic = mic
            mic.start { ok in if !ok { continuation.yield(.routeLost(reason: "mic_unavailable")) } }
        }
    }

    func stop() {
        generation += 1
        setup?.cancel(); setup = nil
        pump?.cancel(); pump = nil
        continuation?.finish(); continuation = nil
        route?.stop(); route = nil
        mic?.stop(); mic = nil
        running = false
        gate = nil
        output = nil
        inText = false
    }

    func setMuted(_ muted: Bool) {
        guard let gate else { return }
        if inText { mutedBeforeText = muted; return }
        gate.setMuted(muted)
        if muted { route?.resetUtterance(epoch: gate.epoch) }
        steering.setEpoch(gate.epoch)
        _ = steering.setMuted(muted) // the Island shows mute itself; the sentence is dropped
    }

    /// Typing suspends voice commits (V08): mute the gate, keep the person's preference.
    func textBegan() {
        guard let gate, !inText else { return }
        inText = true
        mutedBeforeText = gate.isMuted
        steering.beginText()
        gate.setMuted(true)
        route?.resetUtterance(epoch: gate.epoch)
        steering.setEpoch(gate.epoch)
    }

    func textEnded() {
        guard let gate, inText else { return }
        inText = false
        steering.discardText()
        gate.setMuted(mutedBeforeText)
        steering.setEpoch(gate.epoch)
    }

    func tookOver() { _ = steering.handle(SteeringRuntimeEvent.takeover) }

    private func consume(_ event: VoiceEvent, generation mine: Int) {
        guard generation == mine, let gate else { return }
        steering.setEpoch(gate.epoch) // events from an older epoch are dropped by the controller
        if live, case .routeLost = event { failed(generation: mine); return }
        for out in steering.handle(event) { output?(out) }
    }

    private func failed(generation mine: Int) {
        guard generation == mine else { return }
        let output = self.output
        if live { output?(.sendStop); stop(); return }
        stop()
        output?(.shelf(ShelfMessage(.warn, "Voice isn’t available · You can still type")))
    }
}
