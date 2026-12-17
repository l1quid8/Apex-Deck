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
    private(set) var previewDisabled = false
    private(set) var retryDisable = false
    private(set) var setting: RuntimeSession.Setting?
    @ObservationIgnored private var settingsWork: Task<Void, Never>?
    private let connections: InstalledRuntime.Connections
    @ObservationIgnored private var runtime: RuntimeSession?
    @ObservationIgnored private var attempt = UUID()
    @ObservationIgnored private var work: Task<Void, Never>?
    @ObservationIgnored private var retract: Task<Void, Never>?
    @ObservationIgnored private var lastEscape: ContinuousClock.Instant?
    @ObservationIgnored private var changed: (() -> Void)?
    @ObservationIgnored var onNeedsConsent: (() -> Void)?

    init(connections: InstalledRuntime.Connections = .installed) {
        self.connections = connections
    }

    var canBecomeKey: Bool { model.canBecomeKey }
    var shelf: ShelfMessage? { model.shelf }
    var draft: String { model.draft }
    var muted: Bool { model.muted }
    var paused: Bool { model.phase == .paused }
    var audioLabel: String { model.audioLabel }
    var target: String { model.target ?? "Preview" }
    var isLive: Bool { model.isLive }

    func observe(_ handler: @escaping () -> Void) { changed = handler }

    func reveal() {
        guard runtime == nil, setting == nil else { return }
        let id = UUID()
        attempt = id
        runtime = RuntimeSession(connections: connections) { [weak self] in
            Task { @MainActor in
                guard let self, self.attempt == id else { return }
                self.fail(InstalledRuntime.Failure.disconnected)
            }
        }
        apply(model.reveal())
    }

    func consentGiven() { apply(model.consentGiven()) }
    func consentDeclined() { apply(model.consentDeclined()) }
    func toggleMute() { if !busy { apply(model.toggleMute()) } }
    func togglePause() { if !busy { apply(model.togglePause()) } }
    func openText() { if !busy { apply(model.openText()) } }
    func updateDraft(_ value: String) { model.updateDraft(value) }
    func submitDraft() { if !busy { apply(model.submitDraft()) } }
    func dismissText() { apply(model.dismissText()) }
    func showDetails() {
        model.showDetails([.text("Local preview · No model or microphone")])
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
        runtime = nil
        work?.cancel()
        work = nil
        lastEscape = nil
        busy = false
    }

    private func fail(_ error: Error) {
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
        retract?.cancel()
        changed?()
        guard let shelf, model.phase == .ready || model.phase == .ended || model.phase == .paused else { return }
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
        case .consent: command = .consent
        case .pause: command = .pause
        case .resume: command = .resume
        case .mute: command = .mute
        case .unmute: command = .unmute
        case .text(let text): command = .text(text)
        }
        guard let runtime, !busy else { stop(); return }
        busy = true
        let id = attempt
        refresh() // Give up key focus before sending a typed command.
        guard attempt == id else { return } // Losing the display can stop synchronously.
        work = Task { [weak self] in
            do {
                try await runtime.perform(command)
                guard let self, self.attempt == id else { return }
                self.busy = false
                self.work = nil
                switch effect {
                case .reserve:
                    self.previewDisabled = false
                    _ = self.model.reserved()
                    self.refresh()
                    if self.attempt == id { self.onNeedsConsent?() }
                case .consent:
                    self.model.consentAccepted()
                    self.refresh()
                default:
                    self.model.acknowledged(effect)
                    self.refresh()
                }
            } catch {
                guard let self, self.attempt == id else { return }
                self.fail(error)
            }
        }
    }
}
