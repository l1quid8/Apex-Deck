import AppKit
import Observation

/// Owns the model, the key capture and the runtime calls. All UI rules live in
/// `IslandModel`; this only moves work across to the runtime.
@MainActor
@Observable
final class IslandController {
    private(set) var model = IslandModel()
    private(set) var copiedNote: String?

    @ObservationIgnored private let makeRuntime: @MainActor @Sendable () -> any IslandRuntime
    @ObservationIgnored private var runtime: (any IslandRuntime)?
    @ObservationIgnored private var work: Task<Void, Never>?
    @ObservationIgnored private var capture: KeyCapture?
    @ObservationIgnored private var lastEscape = ContinuousClock.now - .seconds(1)
    @ObservationIgnored private var copiedTask: Task<Void, Never>?
    @ObservationIgnored private var remembered: NSRunningApplication?
    @ObservationIgnored private var changed: (() -> Void)?
    /// Raised when the runtime is reserved and the native consent sheet is due.
    @ObservationIgnored var onNeedsConsent: (() -> Void)?

    init(makeRuntime: @escaping @MainActor @Sendable () -> any IslandRuntime = { UnavailableRuntime() }) {
        self.makeRuntime = makeRuntime
    }

    // MARK: Derived UI

    var isVisible: Bool { model.isVisible }
    var showsWings: Bool { model.showsWings }
    var canBecomeKey: Bool { model.canBecomeKey }
    var isActive: Bool { model.isActive }
    var shelf: ShelfMessage? { model.shelf }
    var draft: String { model.draft }
    var muted: Bool { model.muted }
    var paused: Bool { model.phase == .paused }
    var audioLabel: String { model.audioLabel }
    var target: String { model.target ?? "ApexDriver" }
    var isIdle: Bool { model.phase == .idle }
    var isLive: Bool { model.isLive }
    var isReviewing: Bool { model.phase == .reviewing }
    /// True when keys are being captured by the global tap rather than only
    /// while ApexDriver is the active app.
    var capturesGlobally: Bool { capture?.isGlobal == true }

    /// Called after every state change so the panel can re-lay out.
    func observe(_ handler: @escaping () -> Void) { changed = handler }

    /// The app name shows target, route and model state in the one shelf row.
    func showDetails() {
        guard model.isLive, model.phase != .typing else { return }
        let route = model.cloudAudio ? "Speech goes off this Mac" : "Speech stays on this Mac"
        let state = model.phase == .paused ? "Paused" : model.muted ? "Mic muted" : "Listening"
        model.showDetails([.text("\(target) · \(route) · \(state)")])
        touch()
    }

    func showShortcutConflict(_ words: String) {
        model.showShortcutNote(words)
        touch()
    }

    func showShortcutRegistered(_ words: String) {
        model.showShortcutNote(words)
        touch()
    }

    // MARK: Intents

    func reveal() {
        copiedNote = nil
        apply(model.reveal())
    }

    func toggleMute() { apply(model.toggleMute()) }

    func togglePause() { apply(model.togglePause()) }

    func openText() {
        // Remember who had focus before the panel takes key, never after.
        if model.phase == .ready || model.phase == .paused { rememberFrontmost() }
        apply(model.openText())
    }

    func updateDraft(_ value: String) {
        // SwiftUI observes the model directly; the panel frame does not change.
        model.updateDraft(value)
    }

    func submitDraft() {
        let before = model.phase
        apply(model.submitDraft())
        if before == .typing { focusTarget() }
    }

    func dismissText() {
        let before = model.phase
        apply(model.dismissText())
        if before == .typing { focusTarget() }
    }

    func stop() {
        guard model.phase != .idle else { return }
        work?.cancel()
        let wasTyping = model.phase == .typing
        copiedNote = nil
        copiedTask?.cancel()
        apply(model.stop())
        if wasTyping { focusTarget() }
    }

    func showReview(_ message: ShelfMessage) {
        guard model.phase != .reviewing else { return }
        apply(model.review(message))
    }

    func consentGiven() { apply(model.consentGiven()) }

    func consentDeclined() { apply(model.consentDeclined()) }

    func showStatus(_ words: String) {
        model.showStatus(words)
        touch()
    }

    func showSteer(_ words: String) {
        model.showSteer(words)
        touch()
    }

    func showWarning(_ words: String) {
        model.showWarning(words)
        touch()
    }

    /// Runtime loss or a failed call. Ends with an explanation, visible until
    /// dismissed with Stop or replaced by a fresh reveal.
    func endWithWarning(_ words: String) {
        guard model.phase != .idle else { return }
        let wasTyping = model.phase == .typing
        runtime = nil
        copiedNote = nil
        apply(model.lost(words))
        if wasTyping { focusTarget() }
    }

    /// Double Escape, from anywhere, always wins.
    func escapePressed() {
        let now = ContinuousClock.now
        if now - lastEscape < .milliseconds(400) {
            lastEscape = now - .seconds(1)
            stop()
            return
        }
        lastEscape = now
        guard model.phase != .idle, model.phase != .ended else { return }
        if model.phase == .typing {
            dismissText()
        } else if model.phase == .reviewing {
            apply(model.confirmDeclined())
        }
        // Otherwise the first Escape only inhibits: no session effect here.
    }

    /// Command-Return while a cue is pending approves once.
    func confirmApproved() { apply(model.confirmApproved()) }

    /// Copies the shelf sentence. A copied note is not codey text.
    func copyShelf() {
        guard let message = model.shelf else { return }
        let board = NSPasteboard.general
        board.clearContents()
        board.setString(message.words, forType: .string)
        copiedNote = "Copied"
        touch()
        copiedTask?.cancel()
        copiedTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(1.4))
            guard !Task.isCancelled else { return }
            self?.copiedNote = nil
            self?.touch()
        }
    }

    func setTarget(_ name: String?) {
        model.setTarget(name)
    }

    func setAudio(cloud: Bool) {
        model.setAudio(cloud: cloud)
    }

    // MARK: Runtime

    /// Runs a model change that has no runtime effects.
    private func touch() {
        syncCapture()
        changed?()
    }

    private func apply(_ effects: [IslandEffect]) {
        syncCapture()
        changed?()
        for effect in effects { run(effect) }
    }

    private func run(_ effect: IslandEffect) {
        switch effect {
        case .reserve:
            work?.cancel()
            let runtime = makeRuntime()
            self.runtime = runtime
            work = Task { [weak self] in
                do {
                    try await runtime.reserve()
                    guard !Task.isCancelled else { return }
                    self?.enterConsent()
                } catch {
                    guard !Task.isCancelled else { return }
                    self?.endWithWarning(UnavailableRuntime.recovery)
                }
            }
        case .stop:
            // Stop is local: the runtime call is fired and never awaited. The
            // model has already ended, the capture and the panel follow.
            let closing = runtime
            runtime = nil
            Task { await closing?.stop() }
        case .consent, .pause, .resume, .mute, .unmute, .text:
            guard let runtime else { return }
            work = Task { [weak self] in
                do {
                    switch effect {
                    case .consent:
                        try await runtime.consent()
                        // Say plainly that this session is not listening or
                        // acting; only the interface is being exercised.
                        if runtime is PreviewRuntime { self?.showStatus("Preview only · Listening") }
                    case .pause: try await runtime.pause()
                    case .resume: try await runtime.resume()
                    case .mute: try await runtime.setMuted(true)
                    case .unmute: try await runtime.setMuted(false)
                    case .text(let value): try await runtime.send(text: value)
                    default: break
                    }
                } catch {
                    guard !Task.isCancelled else { return }
                    await runtime.stop()
                    self?.endWithWarning(UnavailableRuntime.recovery)
                }
            }
        }
    }

    private func enterConsent() {
        guard model.phase == .reserving else { return }
        apply(model.reserved())
        // The consent sheet is native and separate from the Island.
        onNeedsConsent?()
    }

    /// Session-scoped capture: Escape and the confirm cue's Command-Return
    /// while it makes sense, nothing otherwise.
    private func syncCapture() {
        let wanted = KeyRules.captures(phase: model.phase)
        guard wanted || capture != nil else { return }
        let capture = self.capture ?? {
            let made = KeyCapture(phase: { [weak self] in self?.model.phase ?? .idle },
                                  onEscape: { [weak self] in self?.escapePressed() },
                                  onConfirm: { [weak self] in self?.confirmApproved() })
            self.capture = made
            return made
        }()
        capture.setActive(wanted)
    }

    /// Gives key focus back to the app the user was in. No Deck window is
    /// touched: this only reactivates whatever was frontmost before typing.
    private func focusTarget() {
        guard let front = remembered else { return }
        remembered = nil
        front.activate()
    }

    /// Remembered only when the Island actually takes key, never otherwise.
    func rememberFrontmost() {
        if remembered == nil { remembered = NSWorkspace.shared.frontmostApplication }
    }
}

/// The narrow event sink the runtime adapter reports through. The adapter may
/// call this from any thread; events land on the main actor in order.
extension IslandController: IslandRuntimeDelegate {
    nonisolated func runtime(_ event: IslandRuntimeEvent) {
        Task { @MainActor [weak self] in self?.receive(event) }
    }

    func receive(_ event: IslandRuntimeEvent) {
        switch event {
        case .reserved:
            enterConsent()
        case .target(let name):
            setTarget(name)
        case .audio(let cloud):
            setAudio(cloud: cloud)
        case .status(let words):
            showStatus(words)
        case .steer(let words):
            showSteer(words)
        case .warning(let words):
            showWarning(words)
        case .review(let message):
            showReview(message)
        case .ended(let words):
            endWithWarning(words)
        }
    }
}
