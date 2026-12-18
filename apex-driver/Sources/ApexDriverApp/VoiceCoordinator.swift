import Foundation

/// The live voice pipeline (mic → gate → route → steering). Injected so the
/// coordinator is testable; `LiveVoiceEngine` is the real one.
@MainActor protocol VoiceEngine: AnyObject {
    /// Start the mic and the route for `mode`. Throws when the chosen route is
    /// unavailable; never falls back to another route (cloud never becomes local
    /// or the reverse).
    func start(_ mode: VoiceMode, output: @escaping @MainActor (SteeringOutput) -> Void) throws
    func stop()
    func setMuted(_ muted: Bool)
    func textBegan()
    func textEnded()
    func tookOver()
}

extension VoiceEngine {
    func setMuted(_ muted: Bool) {}
    func textBegan() {}
    func textEnded() {}
    func tookOver() {}
}

/// Wires voice into the session. Mic only when consent voice ≠ off; every
/// output goes to the runtime, nothing here can approve (C3 has no approve op).
@MainActor
final class VoiceCoordinator {
    private let engine: VoiceEngine?
    private let send: @MainActor (RuntimeSession.Command) -> Void
    private let steer: @MainActor (ShelfMessage) -> Void
    private let stopSession: @MainActor () -> Void
    private(set) var mode: VoiceMode = .off
    private(set) var running = false

    init(engine: VoiceEngine?,
         send: @escaping @MainActor (RuntimeSession.Command) -> Void,
         steer: @escaping @MainActor (ShelfMessage) -> Void,
         stopSession: @escaping @MainActor () -> Void) {
        self.engine = engine
        self.send = send
        self.steer = steer
        self.stopSession = stopSession
    }

    /// Called when a session becomes ready. `off` or no engine ⇒ no mic.
    /// Returns false when the route could not start (caller shows a notice).
    @discardableResult
    func begin(_ requested: VoiceMode) -> Bool {
        end()
        mode = requested
        guard requested != .off, let engine else { return requested == .off }
        do {
            try engine.start(requested) { [weak self] in self?.apply($0) }
            running = true
            return true
        } catch {
            mode = .off
            return false
        }
    }

    /// Session ended, locked or lost: the mic closes with it.
    func end() {
        if running { engine?.stop() }
        running = false
        mode = .off
    }

    func setMuted(_ muted: Bool) { if running { engine?.setMuted(muted) } }
    func textBegan() { if running { engine?.textBegan() } }
    func textEnded() { if running { engine?.textEnded() } }
    func tookOver() { if running { engine?.tookOver() } }

    func apply(_ output: SteeringOutput) {
        guard running else { return }
        switch output {
        case .sendOnset(let epoch, let utterance): send(.onset(epoch: epoch, utterance: utterance))
        case .sendGoal(let text, let source, let utterance, let epoch):
            send(.goal(text, source: RuntimeSession.GoalSource(rawValue: source.rawValue) ?? .typed,
                       utterance: utterance, epoch: epoch))
        case .sendStop: stopSession()
        case .shelf(let message): steer(message)
        case .phase: break // the host drives the Island phase (C3 `phase`), never the mic side
        }
    }
}
