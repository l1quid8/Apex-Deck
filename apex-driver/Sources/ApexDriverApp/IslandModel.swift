import Foundation

/// Where the preview is. PR 1 drives these from the runtime replies only; no
/// microphone, capture or model feeds any of it.
enum IslandPhase: String, Sendable {
    /// Nothing on screen at all.
    case idle
    /// Revealed, asking the runtime for the desktop.
    case reserving
    /// Reserved. The native consent sheet is up and the wings are waiting.
    case consent
    case consenting
    /// The local Preview runtime acknowledged consent.
    case ready
    case paused
    /// Text field open. Dispatch is suspended and the Island takes key focus.
    case typing
    /// A confirm cue is pending. Keys are captured, the Island stays non-key.
    case reviewing
    /// Runtime gone, or the runtime could not be reached.
    case ended
}

/// Work the app layer has to do. The model never touches sockets itself.
enum IslandEffect: Equatable, Sendable {
    case reserve
    case consent
    case pause
    case resume
    case mute
    case unmute
    case text(String)
    case stop
}

/// A pure state machine so the UI rules can be tested without AppKit.
/// Fail closed: every intent that cannot be honoured is ignored, never guessed.
struct IslandModel: Sendable {
    static let recovery = "Install Apex Deck with Preview support."
    static let maxDraft = 1024
    static let audioLocal = "On Mac"
    static let audioCloud = "Cloud"

    private(set) var phase: IslandPhase = .idle
    private(set) var target: String?
    private(set) var cloudAudio = false
    private(set) var muted = false
    private(set) var draft = ""
    var draftTooLong: Bool { draft.utf8.count > Self.maxDraft }
    var canSubmitDraft: Bool {
        phase == .typing && !draftTooLong && !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
    var acceptsTextRequest: Bool {
        switch phase {
        case .reserving, .consent, .consenting, .ready: return true
        case .idle, .typing, .reviewing, .paused, .ended: return false
        }
    }
    private(set) var shelf: ShelfMessage?
    private(set) var pendingConfirm: ShelfMessage?

    var isLive: Bool {
        switch phase {
        case .ready, .paused, .typing, .reviewing: return true
        case .idle, .reserving, .consent, .consenting, .ended: return false
        }
    }

    /// Nothing is drawn when idle.
    var isVisible: Bool { phase != .idle && (phase != .ended || shelf != nil) }

    /// The wings need a live session to mean anything.
    var showsWings: Bool { isLive }

    /// Text is the only phase that may take key focus.
    var canBecomeKey: Bool { phase == .typing }

    /// Model-only cue. The Preview wire protocol cannot request authority.
    var capturesConfirmKeys: Bool { phase == .reviewing }

    var audioLabel: String { cloudAudio ? Self.audioCloud : Self.audioLocal }

    /// Double Escape always stops, from any live phase.
    var doubleEscapeStops: Bool { isLive || phase == .reserving || phase == .consenting }

    // MARK: Intents

    /// Reveal. Already visible means reveal again, never a second session.
    /// A shortcut notice sits in the ended phase and is replaced by a reveal.
    mutating func reveal() -> [IslandEffect] {
        guard phase == .idle || phase == .ended else { return [] }
        phase = .reserving
        shelf = ShelfMessage(.status, "Looking for the Mac runtime…")
        return [.reserve]
    }

    /// The runtime answered the reservation.
    mutating func reserved() -> [IslandEffect] {
        guard phase == .reserving else { return [] }
        phase = .consent
        shelf = ShelfMessage(.status, "Ready to preview. Waiting for consent.")
        return []
    }

    /// The runtime refused, was busy, or never came back.
    mutating func unavailable(_ words: String) -> [IslandEffect] {
        guard phase != .idle else { return [] }
        finish()
        shelf = ShelfMessage(.warn, words)
        return []
    }

    /// The native consent sheet was accepted.
    mutating func consentGiven() -> [IslandEffect] {
        guard phase == .consent else { return [] }
        phase = .consenting
        shelf = ShelfMessage(.status, "Starting the preview…")
        return [.consent]
    }

    mutating func consentAccepted() {
        guard phase == .consenting else { return }
        phase = .ready
        shelf = ShelfMessage(.status, "Preview only. The microphone is off.")
    }

    /// The consent sheet was declined or dismissed.
    mutating func consentDeclined() -> [IslandEffect] {
        guard phase == .consent else { return [] }
        finish()
        return [.stop]
    }

    mutating func setTarget(_ name: String?) {
        let trimmed = name?.trimmingCharacters(in: .whitespacesAndNewlines)
        target = (trimmed?.isEmpty ?? true) ? nil : trimmed
    }

    mutating func setAudio(cloud: Bool) { cloudAudio = cloud }

    /// Mute and unmute work while ready, paused or typing. They never stop a
    /// pending confirm cue.
    mutating func toggleMute() -> [IslandEffect] {
        switch phase {
        case .ready, .paused, .typing, .reviewing:
            muted.toggle()
            switch phase {
            case .typing: shelf = draftMessage()
            // A pending cue keeps the row; only the waveform changes.
            case .reviewing: break
            default: shelf = ShelfMessage(.status, muted ? "Preview muted" : "Preview only. The microphone is off.")
            }
            return [muted ? .mute : .unmute]
        case .idle, .reserving, .consent, .consenting, .ended:
            return []
        }
    }

    /// Pause from ready. Resume from paused.
    mutating func togglePause() -> [IslandEffect] {
        switch phase {
        case .ready:
            phase = .paused
            shelf = ShelfMessage(.status, "Paused")
            return [.pause]
        case .paused:
            phase = .ready
            shelf = ShelfMessage(.status, muted ? "Preview muted" : "Preview only. The microphone is off.")
            return [.resume]
        case .idle, .reserving, .consent, .consenting, .typing, .reviewing, .ended:
            return []
        }
    }

    /// Open text entry. Suspends dispatch and takes key focus.
    mutating func openText() -> [IslandEffect] {
        switch phase {
        case .ready:
            phase = .typing
            shelf = draftMessage()
            return []
        case .idle, .reserving, .consent, .consenting, .paused, .typing, .reviewing, .ended:
            return []
        }
    }

    mutating func updateDraft(_ value: String) {
        guard phase == .typing else { return }
        // Keep the field and model in sync even on an oversized paste. Never
        // submit the previous, shorter instruction in place of this edit.
        draft = value
        shelf = draftMessage()
    }

    /// Enter. Sends and retracts, keeping the field closed.
    mutating func submitDraft() -> [IslandEffect] {
        guard canSubmitDraft else { return [] }
        let words = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        draft = ""
        phase = .ready
        shelf = nil
        return [.text(words)]
    }

    /// Esc. Retracts the field and keeps the draft.
    mutating func dismissText() -> [IslandEffect] {
        guard phase == .typing else { return [] }
        phase = .ready
        shelf = nil
        return []
    }

    /// The session asked for one action to be reviewed.
    mutating func review(_ message: ShelfMessage) -> [IslandEffect] {
        guard phase == .ready, message.kind == .confirm, message.isValid else { return [] }
        phase = .reviewing
        pendingConfirm = message
        shelf = message
        return []
    }

    /// Command-Return while reviewing: approve once, back to live.
    mutating func confirmApproved() -> [IslandEffect] {
        guard phase == .reviewing, pendingConfirm != nil else { return [] }
        pendingConfirm = nil
        phase = .ready
        shelf = ShelfMessage(.status, "Approved once")
        return []
    }

    /// Esc while reviewing: decline, back to live.
    mutating func confirmDeclined() -> [IslandEffect] {
        guard phase == .reviewing, pendingConfirm != nil else { return [] }
        pendingConfirm = nil
        phase = .ready
        shelf = ShelfMessage(.status, "Declined")
        return []
    }

    /// Esc with no cue pending: close the field or retract the shelf.
    mutating func escape() -> [IslandEffect] {
        if phase == .typing { return dismissText() }
        if phase == .reviewing { return confirmDeclined() }
        shelf = nil
        return []
    }

    mutating func showStatus(_ words: String) {
        guard phase == .ready || phase == .paused else { return }
        shelf = ShelfMessage(.status, words)
    }

    /// Details on demand, built from structured spans.
    mutating func showDetails(_ spans: [ShelfSpan]) {
        guard phase == .ready || phase == .paused else { return }
        shelf = ShelfMessage(.status, spans)
    }

    /// A shortcut problem is worth showing even when nothing is live.
    mutating func showShortcutNote(_ words: String) {
        if phase == .idle { phase = .ended }
        guard phase != .typing, phase != .reviewing else { return }
        shelf = ShelfMessage(.warn, words)
    }

    mutating func showSteer(_ words: String) {
        guard phase == .ready || phase == .paused else { return }
        shelf = ShelfMessage(.steer, words)
    }

    mutating func showWarning(_ words: String) {
        guard phase == .ready || phase == .paused else { return }
        shelf = ShelfMessage(.warn, words)
    }

    /// Stop. Local, synchronous and idempotent.
    mutating func stop() -> [IslandEffect] {
        guard phase != .idle else { return [] }
        let wasLive = phase != .ended
        finish()
        return wasLive ? [.stop] : []
    }

    /// Runtime loss: ended, but the words say so.
    mutating func lost(_ words: String) -> [IslandEffect] { unavailable(words) }

    private mutating func finish() {
        self = IslandModel()
        phase = .ended
    }

    private func draftMessage() -> ShelfMessage {
        let hint = muted ? "Type a correction · Mic muted" : "Type a correction"
        return ShelfMessage(.text, draftTooLong ? "Shorten the instruction" : hint)
    }
}
