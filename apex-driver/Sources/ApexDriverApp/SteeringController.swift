import Foundation

// SWARM-STUB(a1): verbatim copy of the §3.5 `VoiceEvent`; a1's VoiceTypes.swift owns it.
// The integrator deletes this declaration when a1 merges.
enum VoiceEvent: Sendable, Equatable {
    case onset(epoch: UInt64, utterance: UInt64)
    case partial(text: String, epoch: UInt64, utterance: UInt64)
    case final(text: String, epoch: UInt64, utterance: UInt64)
    case end(epoch: UInt64, utterance: UInt64)
    case hardStop(epoch: UInt64)
    case routeLost(reason: String)
}

enum GoalSource: String, Sendable, Equatable { case typed, speech }

/// What the Island should look like. Mirrors the C3 `phase` event plus `idle`.
enum SteeringPhase: String, Sendable, Equatable {
    case idle, listening, thinking, acting, held, ready, paused
}

/// Host-side happenings the controller needs to know about (a5 maps C3 events onto these).
enum SteeringRuntimeEvent: Sendable, Equatable {
    case phase(SteeringPhase)
    case takeover
    case ended
}

enum SteeringOutput: Sendable, Equatable {
    case sendOnset(epoch: UInt64, utterance: UInt64)
    case sendGoal(text: String, source: GoalSource, utterance: UInt64?, epoch: UInt64?)
    case sendStop
    case shelf(ShelfMessage)
    case phase(SteeringPhase)
}

/// Pure steering state machine. It has no I/O and can never produce an approval:
/// nothing in `SteeringOutput` approves, and speech only becomes a goal or a stop.
@MainActor
final class SteeringController {
    static let maxGoalCharacters = 1024
    static let maxShelfCharacters = 120

    private(set) var epoch: UInt64
    private(set) var isMuted: Bool
    private(set) var isTextMode = false
    /// Latched by a hard stop; nothing more is sent until `reset()` (a new session).
    private(set) var isStopped = false

    /// Highest utterance (current epoch) that is finished: committed, ended, muted away or stopped.
    private var closedThrough: UInt64 = 0
    private var activeUtterance: UInt64?
    private var mutedBeforeText = false

    init(epoch: UInt64 = 0, muted: Bool = false) {
        self.epoch = epoch
        self.isMuted = muted
    }

    /// New session: clears the stop latch and all utterance bookkeeping.
    func reset(epoch: UInt64? = nil) {
        if let epoch { self.epoch = epoch }
        closedThrough = 0
        activeUtterance = nil
        isStopped = false
        isTextMode = false
    }

    /// The gate owns the epoch; mirror it here. Older utterance numbering restarts per epoch.
    func setEpoch(_ newEpoch: UInt64) {
        guard newEpoch != epoch else { return }
        epoch = newEpoch
        closedThrough = 0
        activeUtterance = nil
    }

    // MARK: voice

    func handle(_ event: VoiceEvent) -> [SteeringOutput] {
        switch event {
        case .routeLost:
            guard !isStopped else { return [] }
            return [.shelf(ShelfMessage(.warn, "Voice stopped working · You can still type"))]
        case .hardStop(let eventEpoch):
            // Muted speech never reaches recognition; if one slips through it must not stop.
            guard eventEpoch == epoch, !isMuted else { return [] }
            return stop()
        case .onset(let eventEpoch, let utterance):
            guard acceptable(eventEpoch, utterance), !isMuted, !isStopped else { return [] }
            activeUtterance = utterance
            return [.sendOnset(epoch: eventEpoch, utterance: utterance),
                    .shelf(ShelfMessage(.status, "Listening · Actions paused"))]
        case .partial(let text, let eventEpoch, let utterance):
            guard acceptable(eventEpoch, utterance), !isMuted, !isStopped, !isTextMode else { return [] }
            if let active = activeUtterance, utterance < active { return [] }
            activeUtterance = utterance
            return [.shelf(Self.steerShelf(text))]
        case .end(let eventEpoch, let utterance):
            guard eventEpoch == epoch, !isMuted, !isStopped else { return [] }
            guard utterance > closedThrough else { return [] }
            closedThrough = utterance
            if activeUtterance.map({ $0 <= utterance }) ?? false { activeUtterance = nil }
            return [.shelf(ShelfMessage(.status, "I didn't catch that · Say it again or type"))]
        case .final(let text, let eventEpoch, let utterance):
            guard acceptable(eventEpoch, utterance), !isMuted, !isStopped, !isTextMode else { return [] }
            // One final per utterance: closing it here rejects duplicates and late finals.
            closedThrough = utterance
            if activeUtterance.map({ $0 <= utterance }) ?? false { activeUtterance = nil }
            guard let goal = Self.cleanGoal(text) else {
                return Self.rejectedGoal(text)
            }
            return [.sendGoal(text: goal, source: .speech, utterance: utterance, epoch: eventEpoch),
                    .shelf(Self.steerShelf(goal))]
        }
    }

    // MARK: Stop (non-voice) and mute

    /// Stop button / Esc path. Same effect as a spoken hard stop.
    func requestStop() -> [SteeringOutput] { stop() }

    func setMuted(_ muted: Bool) -> [SteeringOutput] {
        if isTextMode {
            // The person changed mute while typing: that becomes the preference to restore.
            mutedBeforeText = muted
            return []
        }
        guard muted != isMuted else { return [] }
        isMuted = muted
        if muted {
            closeActive()
            return [.shelf(ShelfMessage(.status, "Mic is muted · Type or press Stop"))]
        }
        return [.shelf(ShelfMessage(.status, "Mic is on"))]
    }

    // MARK: text

    /// Typing starts: voice commits are suspended by muting; the prior preference is kept.
    func beginText() {
        guard !isTextMode else { return }
        isTextMode = true
        mutedBeforeText = isMuted
        isMuted = true
        closeActive()
    }

    /// Text committed: an older utterance can never supersede it (V08).
    func commitText(_ text: String) -> [SteeringOutput] {
        guard isTextMode else { return [] }
        endTextMode()
        guard !isStopped else { return [] }
        guard let goal = Self.cleanGoal(text) else { return Self.rejectedGoal(text) }
        return [.sendGoal(text: goal, source: .typed, utterance: nil, epoch: nil)]
    }

    func discardText() {
        guard isTextMode else { return }
        endTextMode()
    }

    // MARK: runtime

    func handle(_ event: SteeringRuntimeEvent) -> [SteeringOutput] {
        switch event {
        case .phase(let phase):
            return [.phase(phase)]
        case .takeover:
            closeActive()
            return [.phase(.held),
                    .shelf(ShelfMessage(.status, "You took over · Say or type to continue"))]
        case .ended:
            reset()
            return [.phase(.idle)]
        }
    }

    // MARK: internals

    private func stop() -> [SteeringOutput] {
        isStopped = true
        closeActive()
        return [.sendStop]
    }

    /// Close the in-progress utterance so its pending final is rejected.
    private func closeActive() {
        if let active = activeUtterance { closedThrough = max(closedThrough, active) }
        activeUtterance = nil
    }

    private func endTextMode() {
        isTextMode = false
        isMuted = mutedBeforeText
        closeActive()
    }

    private func acceptable(_ eventEpoch: UInt64, _ utterance: UInt64) -> Bool {
        eventEpoch == epoch && utterance > closedThrough
    }

    private static func rejectedGoal(_ text: String) -> [SteeringOutput] {
        let long = text.trimmingCharacters(in: .whitespacesAndNewlines).count > maxGoalCharacters
        return [.shelf(ShelfMessage(.warn, long ? "That's too long · Try a shorter request" : "I didn't catch that · Say it again or type"))]
    }

    /// Trimmed goal text, or nil when empty or over the C3 limit.
    static func cleanGoal(_ text: String) -> String? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.count <= maxGoalCharacters else { return nil }
        return trimmed
    }

    /// Provisional transcript as a steer sentence; falls back when the text would break the copy rules.
    static func steerShelf(_ text: String) -> ShelfMessage {
        var words = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if words.count > maxShelfCharacters {
            var tail = String(words.suffix(maxShelfCharacters))
            if let space = tail.firstIndex(of: " ") { tail = String(tail[tail.index(after: space)...]) }
            words = "…" + tail
        }
        let message = ShelfMessage(.steer, words)
        if words.isEmpty || message.hasCodeyText || !message.isValid {
            return ShelfMessage(.steer, "Listening…")
        }
        return message
    }
}
