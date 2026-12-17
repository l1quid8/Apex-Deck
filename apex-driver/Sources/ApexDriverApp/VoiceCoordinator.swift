import Foundation

// SWARM-STUB(a3): mirror of SteeringController's output type. The integrator
// deletes this and maps the real `SteeringOutput` the same way.
enum SteeringOutputStub: Equatable, Sendable {
    case sendOnset(epoch: UInt64, utterance: UInt64)
    case sendGoal(text: String, source: RuntimeSession.GoalSource, utterance: UInt64?, epoch: UInt64?)
    case sendStop
    case shelf(ShelfMessage)
}

// SWARM-STUB(a1/a2/a4): the real MicSession + route composition. The
// coordinator only needs start/stop, so it is injected.
@MainActor protocol VoiceEngine: AnyObject {
    /// Start the mic and the route for `mode`. Throws when permission or the
    /// on-device recognizer is missing; never falls back to a cloud route.
    func start(_ mode: VoiceMode, output: @escaping @MainActor (SteeringOutputStub) -> Void) throws
    func stop()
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

    func apply(_ output: SteeringOutputStub) {
        guard running else { return }
        switch output {
        case .sendOnset(let epoch, let utterance): send(.onset(epoch: epoch, utterance: utterance))
        case .sendGoal(let text, let source, let utterance, let epoch):
            send(.goal(text, source: source, utterance: utterance, epoch: epoch))
        case .sendStop: stopSession()
        case .shelf(let message): steer(message)
        }
    }
}
