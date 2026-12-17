import Foundation
import Testing
@testable import ApexDriverApp

/// The state rules, without AppKit.
struct IslandModelTests {
    private func live() -> IslandModel {
        var model = IslandModel()
        _ = model.reveal()
        _ = model.reserved()
        _ = model.consentGiven()
        return model
    }

    @Test func idleDrawsNothing() {
        var model = IslandModel()
        #expect(!model.isVisible)
        #expect(!model.showsWings)
        #expect(model.shelf == nil)
        #expect(!model.canBecomeKey)
        #expect(model.stop().isEmpty)
    }

    @Test func revealReservesOnceAndRevealAgainIsQuiet() {
        var model = IslandModel()
        #expect(model.reveal() == [.reserve])
        #expect(model.isVisible)
        #expect(!model.showsWings)
        #expect(model.reveal().isEmpty)
        #expect(model.reveal().isEmpty)
    }

    @Test func wingsWaitForConsent() {
        var model = IslandModel()
        _ = model.reveal()
        #expect(!model.showsWings)
        #expect(model.toggleMute().isEmpty)
        _ = model.reserved()
        #expect(!model.showsWings)
        #expect(!model.canBecomeKey)
        #expect(model.consentGiven() == [.consent])
        #expect(model.showsWings)
        #expect(model.isLive)
        // A second consent is ignored.
        #expect(model.consentGiven().isEmpty)
    }

    @Test func consentDeclinedStops() {
        var model = IslandModel()
        _ = model.reveal()
        _ = model.reserved()
        #expect(model.consentDeclined() == [.stop])
        #expect(model.phase == .ended)
    }

    @Test func unavailableIsAWarningNotALiveSession() {
        var model = IslandModel()
        _ = model.reveal()
        _ = model.unavailable(UnavailableRuntime.recovery)
        #expect(model.phase == .ended)
        #expect(model.shelf?.kind == .warn)
        #expect(!model.isLive)
        #expect(!model.showsWings)
        // Reveal from ended retries.
        #expect(model.reveal() == [.reserve])
    }

    @Test func muteAndPauseOnlyWhenLive() {
        var model = live()
        #expect(model.toggleMute() == [.mute])
        #expect(model.muted)
        #expect(model.toggleMute() == [.unmute])
        #expect(!model.muted)
        #expect(model.togglePause() == [.pause])
        #expect(model.phase == .paused)
        #expect(model.toggleMute() == [.mute])
        #expect(model.togglePause() == [.resume])
        #expect(model.phase == .ready)
    }

    @Test func typingIsTheOnlyKeyPhase() {
        var model = live()
        #expect(!model.canBecomeKey)
        #expect(model.openText().isEmpty)
        #expect(model.canBecomeKey)
        #expect(model.phase == .typing)
        // Dispatch is suspended, so pause does nothing while typing.
        #expect(model.togglePause().isEmpty)
    }

    @Test func draftIsTrimmedBoundedAndSent() {
        var model = live()
        _ = model.openText()
        model.updateDraft(String(repeating: "a", count: 2000))
        #expect(model.draft.count == IslandModel.maxDraft)
        model.updateDraft("   ")
        #expect(model.submitDraft().isEmpty)
        model.updateDraft("  a little higher  ")
        #expect(model.submitDraft() == [.text("a little higher")])
        #expect(model.draft.isEmpty)
        #expect(model.phase == .ready)
        #expect(!model.canBecomeKey)
    }

    @Test func escapeKeepsTheDraft() {
        var model = live()
        _ = model.openText()
        model.updateDraft("move it up")
        #expect(model.escape().isEmpty)
        #expect(model.phase == .ready)
        #expect(model.draft == "move it up")
        _ = model.openText()
        #expect(model.draft == "move it up")
    }

    @Test func confirmCapturesKeysAndResolvesBothWays() {
        var model = live()
        let cue = ShelfMessage.confirm("Click Export CSV in Safari")
        #expect(model.review(cue).isEmpty)
        #expect(model.phase == .reviewing)
        #expect(model.capturesConfirmKeys)
        #expect(!model.canBecomeKey)
        #expect(model.confirmApproved().isEmpty)
        #expect(model.phase == .ready)
        #expect(!model.capturesConfirmKeys)

        _ = model.review(cue)
        #expect(model.escape().isEmpty)
        #expect(model.phase == .ready)
        #expect(model.pendingConfirm == nil)
    }

    @Test func muteKeepsAPendingCue() {
        var model = live()
        _ = model.review(.confirm("Click Export CSV in Safari"))
        #expect(model.toggleMute() == [.mute])
        #expect(model.phase == .reviewing)
        #expect(model.shelf?.cue == ShelfMessage.confirmCue)
    }

    @Test func reviewNeedsAConfirmKind() {
        var model = live()
        _ = model.review(ShelfMessage(.status, "Listening"))
        #expect(model.phase == .ready)
        #expect(model.confirmApproved().isEmpty)
    }

    @Test func stopIsIdempotentAndEndsTheSession() {
        var model = live()
        #expect(model.stop() == [.stop])
        #expect(model.phase == .ended)
        #expect(model.stop().isEmpty)
        #expect(!model.isLive)
        #expect(model.shelf == nil)
        #expect(!model.muted)
        // Stopping retracts everything: a stopped session draws nothing.
        #expect(!model.isVisible)
        #expect(!model.isActive)
    }

    @Test func endedNoteStaysUntilDismissedThenHides() {
        var model = live()
        _ = model.lost(UnavailableRuntime.recovery)
        #expect(model.phase == .ended)
        #expect(model.isVisible)
        #expect(!model.isActive)
        // Stop doubles as dismiss: the note clears and the Island hides.
        #expect(model.stop().isEmpty)
        #expect(!model.isVisible)
        #expect(model.shelf == nil)
        // A fresh reveal still works after the note is gone.
        #expect(model.reveal() == [.reserve])
    }

    @Test func aPendingCueIsNotOverwrittenByStatusOrWarnings() {
        var model = live()
        let cue = ShelfMessage.confirm("Click Export CSV in Safari")
        _ = model.review(cue)
        model.showStatus("Thinking")
        model.showWarning("Target window moved")
        model.showDetails([.text("Safari")])
        #expect(model.phase == .reviewing)
        #expect(model.shelf == cue)
        // Speech onset withdraws the challenge and becomes the row.
        model.showSteer("Actually, put it on the right")
        #expect(model.phase == .ready)
        #expect(model.pendingConfirm == nil)
        #expect(model.shelf?.kind == .steer)
    }

    @Test func reviewIsIgnoredWhileTyping() {
        var model = live()
        _ = model.openText()
        _ = model.review(.confirm("Click Export CSV in Safari"))
        #expect(model.phase == .typing)
        #expect(model.canBecomeKey)
    }

    @Test func doubleEscapeIsAlwaysAvailable() {
        #expect(IslandModel().doubleEscapeStops == false)
        #expect(live().doubleEscapeStops)
        var paused = live()
        _ = paused.togglePause()
        #expect(paused.doubleEscapeStops)
    }

    @Test func lossEndsAndExplains() {
        var model = live()
        #expect(model.lost(UnavailableRuntime.recovery).isEmpty)
        #expect(model.phase == .ended)
        #expect(model.shelf?.kind == .warn)
    }

    @Test func shortcutNoticeShowsEvenWhenNothingIsLive() {
        var model = IslandModel()
        model.showShortcutNote("⌥Space is already in use")
        #expect(model.isVisible)
        #expect(model.shelf?.kind == .warn)
    }

    @Test func detailsAndAudioAreStructured() {
        var model = live()
        model.setTarget("Safari")
        model.setAudio(cloud: true)
        #expect(model.audioLabel == IslandModel.audioCloud)
        model.showDetails([.text("Safari · Speech goes off this Mac")])
        #expect(model.shelf?.spans.count == 1)
        model.setTarget("   ")
        #expect(model.target == nil)
    }
}
