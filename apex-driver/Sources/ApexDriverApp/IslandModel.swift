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
    /// Driving phases pushed by the host (C3 `phase`). All are live sessions.
    case listening, thinking, acting
    /// The person took over; driving waits for `continue`.
    case held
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
    /// After `held`: fresh observation and resume (C3 `continue`).
    case continueDriving
    case stop
}

/// A pure state machine so the UI rules can be tested without AppKit.
/// Fail closed: every intent that cannot be honoured is ignored, never guessed.
struct IslandModel: Sendable {
    static let recovery = DriverBuild.dev ? "Open the dev build of Apex Deck first." : "Install Apex Deck with Preview support."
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
    /// Also while a task runs, for a change of mind: opening the box holds the task (`RuntimeSession.Command.typing`).
    var canOpenText: Bool { [.ready, .listening, .held, .thinking, .acting].contains(phase) }
    /// The Host's own question. It stays until it is answered or other work starts.
    private(set) var question: ShelfMessage?
    static let unsentHint = "Open the keyboard · Press Return to send"
    /// Set when the task went on while words were still unsent. They are never sent for the person.
    private var draftWaiting = false
    /// What was last sent, until the Host has it. Those words aren't unsent.
    private var sentDraft: String?
    /// A warning that came while the box or a step to approve had the shelf. It shows once that closes.
    private var missed: ShelfMessage?
    /// The words are left from a session that ended. They wait in the box, and say nothing until it is opened again.
    private var draftIsOld = false
    private var hasUnsentWords: Bool {
        let words = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        return !draftIsOld && !words.isEmpty && words != sentDraft
    }
    private var draftHint: ShelfMessage? {
        draftWaiting && hasUnsentWords
            ? ShelfMessage(.status, Self.unsentHint) : nil
    }
    var acceptsTextRequest: Bool {
        canOpenText || phase == .reserving || phase == .consent || phase == .consenting
    }
    private(set) var shelf: ShelfMessage?
    func compactProgress(in layout: IslandLayout) -> ShelfMessage.Progress? {
        guard layout.fitsMenu, !cloudAudio, pendingConfirm == nil, pendingActionID == nil,
              let progress = shelf?.progress else { return nil }
        switch (phase, progress) {
        case (.thinking, .thinking), (.acting, .working): return progress
        default: return nil
        }
    }
    private(set) var pendingConfirm: ShelfMessage?
    private(set) var pendingActionID: String?
    /// The step with this id is on the shelf, and all of it can be shown.
    func asks(about actionID: String?) -> Bool {
        phase == .reviewing && actionID != nil && pendingActionID == actionID && pendingConfirm?.approvable == true
    }
    /// Speech onset and takeover can still arrive while the host is paused.
    /// Once Pause is acknowledged, only a Resume reply can release it.
    private var pauseAcknowledged = false
    /// What `typing` returns to when the field closes.
    private var resumePhase: IslandPhase = .ready

    var isLive: Bool {
        switch phase {
        case .ready, .paused, .typing, .reviewing, .listening, .thinking, .acting, .held: return true
        case .idle, .reserving, .consent, .consenting, .ended: return false
        }
    }

    /// Nothing is drawn when idle.
    var isVisible: Bool { phase != .idle && (phase != .ended || shelf != nil) }

    /// The wings need a live session to mean anything.
    var showsWings: Bool { isLive }

    /// The text box is all that may take key focus.
    var canBecomeKey: Bool { phase == .typing || boxOutlived }
    /// The session ended while the box was open. It keeps the keyboard until the person leaves it, so the rest of their
    /// sentence and its Return don't land in the app behind. Nothing is sent.
    private var boxOutlived = false

    /// Model-only cue. The Preview wire protocol cannot request authority.
    var capturesConfirmKeys: Bool { phase == .reviewing }

    /// Dials may be dragged only while nothing else can write: not while the
    /// driver acts, thinks, reviews, holds after a takeover, or the text field is up.
    var canAdjust: Bool { phase == .ready || phase == .paused }

    /// The original-value peek is for paused/inspecting states, never while acting.
    var canPeek: Bool { phase == .ready || phase == .paused || phase == .held }

    var audioLabel: String { cloudAudio ? Self.audioCloud : Self.audioLocal }

    /// Double Escape always stops, from any live phase.
    var doubleEscapeStops: Bool { isLive || phase == .reserving || phase == .consenting }

    // MARK: Intents

    /// Reveal. Already visible means reveal again, never a second session.
    /// A shortcut notice sits in the ended phase and is replaced by a reveal.
    mutating func reveal() -> [IslandEffect] {
        guard phase == .idle || phase == .ended else { return [] }
        boxOutlived = false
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

    /// Full-access agents skip the blocking native consent sheet while keeping
    /// the wire `reserve -> consent -> ready` state machine intact.
    mutating func autoConsentForFullAccess() -> [IslandEffect] {
        guard phase == .consent || phase == .reserving else { return [] }
        phase = .consenting
        shelf = nil
        return [.consent]
    }

    mutating func consentAccepted() {
        guard phase == .consenting else { return }
        phase = .ready
        shelf = nil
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

    func toggleMute() -> [IslandEffect] {
        isLive ? [muted ? .unmute : .mute] : []
    }

    func togglePause() -> [IslandEffect] {
        switch phase {
        case .ready, .reviewing, .thinking, .acting, .listening, .held: return [.pause]
        case .paused: return [.resume]
        default: return []
        }
    }

    /// Commit only the acknowledged effect. A mute reply must never restore
    /// an earlier draft, a dismissed text field or a superseded review cue.
    mutating func acknowledged(_ effect: IslandEffect) {
        guard isLive else { return }
        switch effect {
        case .mute:
            muted = true
            // Mute interrupts the host task. There is no final transcript or
            // completion event to move the Island out of the cancelled phase.
            if phase == .listening || phase == .thinking || phase == .acting { phase = .ready }
            if phase == .typing { shelf = draftMessage(); return }
            if phase == .reviewing { return }
            if phase == .ready || phase == .paused {
                shelf = question ?? ShelfMessage(.status, "Preview muted")
            }
        case .unmute:
            muted = false
            if phase == .typing { shelf = draftMessage(); return }
            if phase == .reviewing { return }
            if phase == .ready {
                shelf = question
            } else if phase == .paused {
                shelf = ShelfMessage(.status, "Paused")
            }
        case .pause:
            pauseAcknowledged = true
            pendingConfirm = nil
            pendingActionID = nil
            phase = .paused
            shelf = ShelfMessage(.status, "Paused")
        case .resume:
            pauseAcknowledged = false
            phase = .ready
            shelf = question
        case .text:
            draft = ""
            sentDraft = nil
        case .continueDriving, .reserve, .consent, .stop:
            return
        }
    }

    /// Open text entry. Suspends dispatch and takes key focus.
    mutating func openText() -> [IslandEffect] {
        guard canOpenText else { return [] }
        // Text entry closes the utterance. Esc must not revive it or undo a takeover.
        resumePhase = phase == .held || phase == .thinking || phase == .acting ? phase : .ready
        phase = .typing
        draftIsOld = false
        shelf = draftMessage()
        return []
    }

    mutating func updateDraft(_ value: String) {
        guard canBecomeKey else { return }
        // Keep the field and model in sync even on an oversized paste. Never
        // submit the previous, shorter instruction in place of this edit.
        draft = value
        if phase == .typing { shelf = draftMessage() }
    }

    /// Enter. Sends and retracts, keeping the field closed.
    mutating func submitDraft() -> [IslandEffect] {
        guard canSubmitDraft else { return [] }
        let words = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        _ = dismissText()
        // These words are the answer, or the correction that was waiting.
        question = nil
        missed = nil
        draftWaiting = false
        sentDraft = words
        if phase != .held { shelf = nil }
        return [.text(words)]
    }

    /// What was sent never left the Mac, so it is the person's again.
    mutating func textWasNotSent() { sentDraft = nil }

    /// Esc. Retracts the field and keeps the draft.
    mutating func dismissText() -> [IslandEffect] {
        boxOutlived = false
        guard phase == .typing else { return [] }
        phase = resumePhase
        let waited = question ?? missed
        missed = nil
        switch phase {
        case .held: shelf = waited ?? heldMessage
        case .thinking, .acting:
            draftWaiting = true
            shelf = waited ?? draftHint ?? ShelfMessage(progress: phase == .thinking ? .thinking : .working)
        default: shelf = waited ?? draftHint
        }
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

    // The host also holds after uncertain delivery, without a takeover event.
    private static let unverified = ShelfMessage(.warn, "Check the result before trying again.")
    private static let waiting = ShelfMessage(.status, "Paused · Type to continue")
    private var heldMessage = IslandModel.unverified

    /// A host `confirm` event. The cue can arrive while the Island shows any
    /// driving phase; an open text field is closed (draft kept) because the
    /// helper is now capturing ⌘↵/Esc. Fails closed on an invalid message.
    mutating func confirmRequested(actionID: String, message: ShelfMessage) {
        guard isLive, !pauseAcknowledged, message.kind == .confirm, let message = message.shown else { return }
        if phase == .typing { resumePhase = .ready }
        phase = .reviewing
        pendingConfirm = message
        pendingActionID = actionID
        shelf = message
    }

    /// No room on this screen for all of it.
    mutating func questionDoesNotFit() {
        guard phase == .reviewing, pendingConfirm?.approvable == true else { return }
        pendingConfirm = .tooLong
        shelf = .tooLong
    }

    /// A host `confirm_cleared`. Ignored unless it names the pending cue.
    mutating func confirmCleared(actionID: String, outcome: ConfirmOutcome) {
        guard phase == .reviewing, pendingActionID == actionID else { return }
        pendingConfirm = nil
        pendingActionID = nil
        phase = .ready
        switch outcome {
        case .approved: shelf = ShelfMessage(.status, "Approved once")
        case .declined: shelf = ShelfMessage(.status, "Declined")
        // Only the step that was asked about was skipped: a Return cue can follow text already typed (review of 69b7809d).
        case .expired: shelf = ShelfMessage(.status, "That took too long, so I didn't do it.")
        case .invalidated: shelf = ShelfMessage(.status, "That changed, so I didn't do it.")
        }
        if let missed { shelf = missed }
        missed = nil
    }

    /// A host `phase`. Typing and review own the shelf and keep their phase;
    /// the host reports `held` through `takeover`, which does close them.
    mutating func driverPhase(_ next: DriverPhase) {
        guard isLive, !pauseAcknowledged, phase != .reviewing else { return }
        let working = next == .thinking || next == .acting
        // Work starting means the question was answered or a new goal replaced it.
        if working { question = nil }
        if phase == .typing {
            guard working || next == .ready || next == .held else { return }
            let resumed = resumePhase == .held && working
            // The box itself held the task, so closing it unsent says that and not that something went wrong.
            if next == .held, resumePhase == .thinking || resumePhase == .acting { heldMessage = Self.waiting }
            resumePhase = next == .thinking ? .thinking : next == .acting ? .acting : next == .held ? .held : .ready
            // The task goes on by itself: give up key focus so nothing it types lands here.
            // The unsent words stay in the draft.
            guard resumed, hasUnsentWords else { return }
            draftWaiting = true
        } else if working, phase == .held, hasUnsentWords {
            draftWaiting = true
        }
        switch next {
        case .listening:
            guard !muted else { return }
            phase = .listening
            shelf = ShelfMessage(.status, "Listening · Actions paused")
        case .thinking: phase = .thinking; shelf = draftHint ?? ShelfMessage(progress: .thinking)
        case .acting: phase = .acting; shelf = draftHint ?? ShelfMessage(progress: .working)
        case .held:
            // A takeover already set the reason. Otherwise the host sends
            // its delivery warning first, then this phase.
            if phase != .held {
                if let shelf, shelf.kind == .warn {
                    heldMessage = shelf
                } else {
                    heldMessage = Self.unverified
                }
            }
            phase = .held
            shelf = question ?? heldMessage
        case .ready: phase = .ready; shelf = question ?? draftHint
        case .paused: phase = .paused; shelf = ShelfMessage(.status, "Paused")
        }
    }

    /// A host `shelf` replaces the sentence unless text or review owns it.
    mutating func hostShelf(_ message: ShelfMessage) {
        guard isLive, !pauseAcknowledged, message.kind != .confirm, let message = message.shown else { return }
        // A question is kept even while the field or a cue owns the shelf.
        if message.kind == .steer { question = message }
        if message.kind == .warn, phase == .typing || phase == .reviewing { missed = message }
        guard phase != .typing, phase != .reviewing else { return }
        if message.progress != nil {
            // An approved step waits until this line is seen on screen (`panelID`), so not even the hint about unsent
            // words may keep it away. The hint comes back when the step is over.
            guard message.progress == .working, phase == .acting, shelf?.progress == .working
                || message.panelID != nil && shelf?.words == Self.unsentHint else { return }
        }
        shelf = message
    }

    /// A host `takeover`: the person is driving now. Drops any cue and waits.
    mutating func tookOver(_ reason: TakeoverReason) {
        guard isLive, !pauseAcknowledged else { return }
        pendingConfirm = nil
        pendingActionID = nil
        phase = .held
        heldMessage = switch reason {
        // A planned task goes on by itself once the Mac is quiet; an exact command waits.
        // These words are true of both.
        case .pointer, .keyboard: ShelfMessage(.status, "Paused while you work · Type to continue")
        case .escape: ShelfMessage(.status, "Esc pressed · Type to continue")
        case .tapLost: ShelfMessage(.warn, "Input monitoring lost · Restart session")
        case .locked: ShelfMessage(.warn, "Mac locked · Restart session")
        }
        // Without input monitoring or an unlocked Mac the session is over, and so is its question.
        if reason == .tapLost || reason == .locked { question = nil }
        shelf = question ?? heldMessage
    }

    /// Say or type to continue. Only meaningful from `held`.
    func continueDriving() -> [IslandEffect] {
        phase == .held ? [.continueDriving] : []
    }

    /// A host `ended`: final line. Only `stop` leaves none.
    mutating func hostEnded(_ reason: EndReason) {
        guard phase != .idle else { return }
        finish()
        switch reason {
        case .stop:
            draft = ""
            boxOutlived = false
        // The Host sends this for its limit on actions only, so the task may well be unfinished.
        case .finished: shelf = ShelfMessage(.warn, "That's my limit for this session. Open it again to go on.")
        case .revoked: shelf = ShelfMessage(.warn, "Computer use was turned off.")
        case .accessChanged: shelf = ShelfMessage(.warn, "Full Access changed. Check the Driver menu before starting again.")
        case .timeout: shelf = ShelfMessage(.warn, "The session timed out. Open it again.")
        case .error: shelf = ShelfMessage(.warn, "Preview disconnected. Open it again to retry.")
        }
    }

    /// Command-Return while reviewing: approve once, back to live.
    mutating func confirmApproved() -> [IslandEffect] {
        guard phase == .reviewing, pendingConfirm?.approvable == true else { return [] }
        pendingConfirm = nil
        pendingActionID = nil
        phase = .ready
        shelf = ShelfMessage(.status, "Approved once")
        return []
    }

    /// Esc while reviewing: decline, back to live.
    mutating func confirmDeclined() -> [IslandEffect] {
        guard phase == .reviewing, pendingConfirm != nil else { return [] }
        pendingConfirm = nil
        pendingActionID = nil
        phase = .ready
        shelf = ShelfMessage(.status, "Declined")
        return []
    }

    /// Esc with no cue pending: close the field or retract the shelf.
    mutating func escape() -> [IslandEffect] {
        if canBecomeKey { return dismissText() }
        if phase == .reviewing { return confirmDeclined() }
        shelf = question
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

    /// A settings result is visible even outside a session.
    mutating func showNotice(_ words: String, kind: ShelfKind = .warn) {
        if phase == .idle { phase = .ended }
        guard phase != .typing, phase != .reviewing else { return }
        shelf = ShelfMessage(kind, words)
    }

    mutating func showSteer(_ words: String) {
        guard !muted, phase == .ready || phase == .listening || phase == .paused else { return }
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
        boxOutlived = false
        // Dismissing the last line of a session that ended by itself keeps the words. Stopping one drops them.
        if wasLive { draft = "" }
        return wasLive ? [.stop] : []
    }

    /// Runtime loss: ended, but the words say so.
    mutating func lost(_ words: String) -> [IslandEffect] { unavailable(words) }

    /// Words that were never sent stay for the next session. Only the person's Return sends them. Words that went out
    /// without an answer may have arrived, so they don't wait here to be sent again.
    private mutating func finish() {
        let sent = sentDraft != nil && draft.trimmingCharacters(in: .whitespacesAndNewlines) == sentDraft
        let words = sent ? "" : draft, typing = canBecomeKey
        self = IslandModel()
        phase = .ended
        draft = words
        draftIsOld = true
        boxOutlived = typing
    }

    private func draftMessage() -> ShelfMessage {
        let hint = muted ? "Type a correction · Mic muted" : "Type a correction"
        return ShelfMessage(.text, draftTooLong ? "Shorten the instruction" : hint)
    }
}
