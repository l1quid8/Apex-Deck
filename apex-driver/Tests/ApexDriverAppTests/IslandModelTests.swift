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
        model.consentAccepted()
        return model
    }

    @Test func onlyLocalProgressFitsInTheMenuBar() throws {
        let screen = CGRect(x:-1352,y:40,width:1352,height:878)
        func layout(margin: CGFloat = 29, notch: Bool = true) throws -> IslandLayout {
            try #require(IslandLayout(screen:screen,
                visibleFrame:CGRect(x:-1352,y:40,width:1352,height:878-margin),
                left:notch ? CGRect(x:-1352,y:889.5,width:593.5,height:28.5) : nil,
                right:notch ? CGRect(x:-593.5,y:889.5,width:593.5,height:28.5) : nil))
        }
        let menu = try layout()
        #expect(IslandRects.global(frame:menu.panelFrame(shelfOpen:false),primaryScreenHeight:878) == [-884,-40,416,28])
        #expect(menu.panelFrame(shelfOpen:true) == menu.exclusion)
        var model = live()
        model.driverPhase(.thinking)
        #expect(model.compactProgress(in:menu) == .thinking)
        for other in [try layout(margin:27.99),try layout(margin:0),try layout(notch:false)] {
            #expect(model.compactProgress(in:other) == nil)
        }
        model.driverPhase(.acting)
        #expect(model.compactProgress(in:menu) == .working)
        model.setAudio(cloud:true)
        #expect(model.compactProgress(in:menu) == nil)
        model.setAudio(cloud:false)
        for kind in [ShelfKind.status,.warn,.steer,.text] {
            model.driverPhase(.acting)
            model.hostShelf(ShelfMessage(kind,"Working on it…"))
            #expect(model.compactProgress(in:menu) == nil)
        }
        model.driverPhase(.thinking)
        model.confirmRequested(actionID:"test",message:.confirm("Continue?"))
        #expect(model.compactProgress(in:menu) == nil)
        #expect(model.shelf?.kind == .confirm)
        model.tookOver(.pointer)
        #expect(model.compactProgress(in:menu) == nil)
        _ = model.openText()
        #expect(model.compactProgress(in:menu) == nil)
    }

    @Test func takeoverWordsSayPausedAndEscapePromisesNothing() {
        for reason in [TakeoverReason.pointer, .keyboard] {
            var model = live()
            model.tookOver(reason)
            #expect(model.shelf?.words == "Paused while you work · Type to continue")
        }
        var model = live()
        model.tookOver(.escape)
        #expect(model.shelf?.words == "Esc pressed · Type to continue")
    }

    @Test func hostResumesFromHeldWithoutContinue() {
        for (next, phase) in [(DriverPhase.thinking, IslandPhase.thinking), (.acting, .acting)] {
            var model = live()
            model.tookOver(.pointer)
            model.driverPhase(.held)
            model.driverPhase(next)
            #expect(model.phase == phase && model.shelf?.progress != nil)
        }
    }

    @Test func unsentWordsSurviveAResumeAndOnlyReturnSendsThem() {
        for closedFirst in [false, true] {
            var model = live()
            model.tookOver(.keyboard)
            _ = model.openText()
            model.updateDraft("use the other one")
            if closedFirst { _ = model.dismissText() }
            model.driverPhase(.thinking)
            #expect(model.phase == .thinking && !model.canBecomeKey && model.draft == "use the other one")
            #expect(model.shelf?.words == IslandModel.unsentHint)
            model.driverPhase(.acting)
            #expect(model.shelf?.words == IslandModel.unsentHint && model.canOpenText)
            #expect(model.submitDraft().isEmpty)
            _ = model.openText()
            #expect(model.canBecomeKey && model.draft == "use the other one")
            #expect(model.submitDraft() == [.text("use the other one")])
            #expect(model.phase == .acting && model.shelf == nil)
        }
    }

    private static let endsByItself: [@Sendable (inout IslandModel) -> Void] = [
        { $0.hostEnded(.finished) }, { $0.hostEnded(.timeout) }, { $0.hostEnded(.revoked) }, { $0.hostEnded(.error) },
        { _ = $0.lost("Preview disconnected. Open it again to retry.") }
    ]

    @Test func unsentWordsWaitForTheNextSessionWhenThisOneEndsByItself() {
        for end in Self.endsByItself {
            for closedFirst in [false, true] {
                var model = live()
                _ = model.openText()
                model.updateDraft("tell her I'll be late")
                if closedFirst { _ = model.dismissText() }
                end(&model)
                #expect(model.phase == .ended && model.shelf?.kind == .warn && model.draft == "tell her I'll be late")
                #expect(model.submitDraft().isEmpty)
                // A try that fails, and dismissing the last line, are not the person throwing the words away.
                _ = model.reveal()
                _ = model.unavailable("Desktop busy. Try again when it’s free.")
                #expect(model.stop().isEmpty && !model.isVisible)
                #expect(model.reveal() == [.reserve])
                _ = model.reserved()
                #expect(model.consentGiven() == [.consent])
                model.consentAccepted()
                #expect(model.phase == .ready && !model.canBecomeKey, "nothing is sent for the person")
                _ = model.openText()
                #expect(model.submitDraft() == [.text("tell her I'll be late")])
                model.acknowledged(.text("tell her I'll be late"))
                end(&model)
                #expect(model.draft.isEmpty, "the Host has these words")
            }
        }
    }

    /// The Host may have acted on them already, so they mustn't wait in the box to be sent a second time.
    @Test func wordsThatWentOutWithoutAnAnswerAreNotOfferedAgain() {
        for end in Self.endsByItself {
            var sent = live()
            _ = sent.openText()
            sent.updateDraft("send it")
            #expect(sent.submitDraft() == [.text("send it")])
            var never = sent, changed = sent
            end(&sent)
            #expect(sent.draft.isEmpty)
            never.textWasNotSent()
            end(&never)
            #expect(never.draft == "send it", "these never left the Mac")
            _ = changed.openText()
            changed.updateDraft("send it to Sam")
            end(&changed)
            #expect(changed.draft == "send it to Sam", "these are new")
        }
    }

    @Test func aWarningThatComesWhileTypingOrReviewingShowsAfterwards() {
        let warning = ShelfMessage(.warn, "I couldn't check that click")
        for held in [false, true] {
            var typing = live()
            if held { typing.tookOver(.pointer) }
            _ = typing.openText()
            typing.hostShelf(warning)
            #expect(typing.shelf?.kind == .text)
            _ = typing.dismissText()
            #expect(typing.shelf == warning)
            _ = typing.openText()
            _ = typing.dismissText()
            #expect(typing.shelf != warning, "once")
        }
        for outcome in [ConfirmOutcome.approved, .declined, .expired, .invalidated] {
            var reviewing = live()
            reviewing.confirmRequested(actionID: "a", message: .confirm("Click Export CSV in Safari"))
            reviewing.hostShelf(warning)
            #expect(reviewing.shelf?.kind == .confirm)
            reviewing.confirmCleared(actionID: "a", outcome: outcome)
            #expect(reviewing.shelf == warning)
        }
        var answered = live()
        _ = answered.openText()
        answered.hostShelf(warning)
        answered.updateDraft("try again")
        _ = answered.submitDraft()
        #expect(answered.shelf == nil)
    }

    /// They say nothing about the task at hand, so they don't take the place of its progress until the box is opened again.
    @Test func wordsLeftFromAnEndedSessionDoNotHideTheNextOnesProgress() {
        var model = live()
        _ = model.openText()
        model.updateDraft("tell her I'll be late")
        model.hostEnded(.timeout)
        _ = model.reveal()
        _ = model.reserved()
        _ = model.consentGiven()
        model.consentAccepted()
        model.driverPhase(.thinking)
        #expect(model.shelf?.progress == .thinking)
        model.tookOver(.pointer)
        model.driverPhase(.acting)
        #expect(model.shelf?.progress == .working)
        _ = model.openText()
        #expect(model.draft == "tell her I'll be late")
        _ = model.dismissText()
        #expect(model.shelf?.words == IslandModel.unsentHint, "now they are this session's")
    }

    /// The Host does an approved step only once the Island says that this line is on screen.
    @Test func unsentWordsNeverHoldBackAStepThatWasApproved() throws {
        let action = String(repeating: "a", count: 32), panel = String(repeating: "b", count: 32)
        var model = live()
        model.driverPhase(.thinking)
        _ = model.openText()
        model.updateDraft("the other one")
        _ = model.dismissText()
        #expect(model.shelf?.words == IslandModel.unsentHint)
        model.confirmRequested(actionID: action, message: .confirm("Click “Send”?"))
        model.confirmCleared(actionID: action, outcome: .approved)
        model.driverPhase(.acting)
        #expect(model.shelf?.words == IslandModel.unsentHint)
        model.hostShelf(try #require(ShelfMessage(actionProgress: ShelfMessage(.status, "Clicking “Send”"))))
        #expect(model.shelf?.words == IslandModel.unsentHint, "only a line that a step waits for")
        model.hostShelf(try #require(ShelfMessage(actionProgress: ShelfMessage(.status, "Clicking “Send”"), panelID: panel)))
        #expect(model.shelf?.panelID == panel && model.shelf?.progress == .working)
        model.driverPhase(.ready)
        #expect(model.shelf?.words == IslandModel.unsentHint && model.draft == "the other one")
    }

    /// The rest of the sentence, and its Return, must not land in the app behind.
    @Test func theBoxKeepsTheKeyboardWhenTheSessionEndsUnderIt() {
        for end in Self.endsByItself {
            var model = live()
            _ = model.openText()
            model.updateDraft("tell her")
            end(&model)
            let ending = model.shelf
            #expect(ending?.kind == .warn && model.canBecomeKey && model.isVisible && !model.isLive)
            model.updateDraft("tell her I'll be late")
            #expect(model.draft == "tell her I'll be late" && model.shelf == ending, "why it ended stays on the shelf")
            #expect(!model.canSubmitDraft && model.submitDraft().isEmpty)
            for leave: (inout IslandModel) -> Void in [{ _ = $0.dismissText() }, { _ = $0.escape() }, { _ = $0.stop() }, { _ = $0.reveal() }] {
                var left = model
                leave(&left)
                #expect(!left.canBecomeKey && left.draft == "tell her I'll be late")
            }
            _ = model.dismissText()
            #expect(model.phase == .ended && model.shelf == ending)
            model.updateDraft("something else")
            #expect(model.draft == "tell her I'll be late", "the box is closed")

            var closed = live()
            _ = closed.openText()
            _ = closed.dismissText()
            end(&closed)
            #expect(!closed.canBecomeKey, "a box that was closed takes nothing")
        }
    }

    @Test func thePersonsOwnStopThrowsTheWordsAway() {
        for stop: (inout IslandModel) -> Void in [{ _ = $0.stop() }, { $0.hostEnded(.stop) }] {
            var model = live()
            _ = model.openText()
            model.updateDraft("never mind")
            stop(&model)
            #expect(model.phase == .ended && model.draft.isEmpty && !model.canBecomeKey && !model.isVisible)
        }
    }

    /// Live on 2026-12-22: a correction could only be typed after the mouse had stopped the task.
    @Test func aCorrectionCanBeTypedWhileATaskRuns() {
        for working in [DriverPhase.thinking, .acting] {
            var model = live()
            model.driverPhase(working)
            #expect(model.canOpenText)
            _ = model.openText()
            #expect(model.canBecomeKey)
            // The Host holds the task while the box is open. Esc leaves it held; Return sends the new words.
            model.driverPhase(.held)
            #expect(model.canBecomeKey, "the box stays open")
            model.updateDraft("skip the rest")
            var closed = model
            #expect(closed.dismissText().isEmpty && closed.phase == .held && closed.canOpenText)
            #expect(closed.shelf == ShelfMessage(.status, "Paused · Type to continue"), "nothing went wrong, and nothing was sent")
            #expect(model.submitDraft() == [.text("skip the rest")])
        }
        var asked = live()
        asked.driverPhase(.acting)
        _ = asked.stop()
        #expect(!asked.canOpenText)
    }

    @Test func aQuestionStaysUntilAnsweredOrNewWorkStarts() {
        let question = ShelfMessage(.steer, "Which report should I open: the draft or the final one?")
        var model = live()
        model.driverPhase(.thinking)
        model.hostShelf(question)
        #expect(model.canOpenText)
        model.driverPhase(.ready)
        #expect(model.shelf == question)
        _ = model.escape()
        model.tookOver(.pointer)
        #expect(model.shelf == question && model.canOpenText)
        _ = model.openText()
        _ = model.dismissText()
        #expect(model.shelf == question)
        _ = model.openText()
        model.updateDraft("the final one")
        #expect(model.submitDraft() == [.text("the final one")])
        #expect(model.question == nil)
        model.hostShelf(question)
        model.driverPhase(.thinking)
        #expect(model.question == nil && model.shelf?.progress == .thinking)
    }

    @Test func aFullLengthQuestionIsAccepted() {
        let words = String(repeating: "word ", count: 27) + "which"
        var model = live()
        model.hostShelf(ShelfMessage(.steer, words))
        #expect(words.count == 140 && model.question?.words == words)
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
        #expect(!model.isLive)
        model.consentAccepted()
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
        _ = model.unavailable(IslandModel.recovery)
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
        model.acknowledged(.mute)
        #expect(model.muted)
        #expect(model.toggleMute() == [.unmute])
        model.acknowledged(.unmute)
        #expect(!model.muted)
        #expect(model.togglePause() == [.pause])
        model.acknowledged(.pause)
        #expect(model.phase == .paused)
        #expect(model.toggleMute() == [.mute])
        model.acknowledged(.mute)
        #expect(model.togglePause() == [.resume])
        model.acknowledged(.resume)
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
        model.updateDraft("Earlier instruction")
        for value in [String(repeating: "a", count: 2000), String(repeating: "🌙", count: 257)] {
            model.updateDraft(value)
            #expect(model.draft == value && model.draftTooLong)
            #expect(!model.canSubmitDraft)
            #expect(model.submitDraft().isEmpty)
            #expect(model.canBecomeKey)
        }
        model.updateDraft("   ")
        #expect(model.submitDraft().isEmpty)
        model.updateDraft("  a little higher  ")
        #expect(model.submitDraft() == [.text("a little higher")])
        #expect(!model.canBecomeKey && !model.draft.isEmpty)
        model.acknowledged(.text("a little higher"))
        #expect(model.draft.isEmpty)
        #expect(model.phase == .ready)
        #expect(!model.canBecomeKey)
    }

    @Test func shortcutNeverQueuesTypingAcrossPauseOrDismissal() {
        var model = IslandModel()
        _ = model.reveal()
        #expect(model.acceptsTextRequest)
        _ = model.reserved()
        #expect(model.acceptsTextRequest)
        _ = model.consentGiven()
        #expect(model.acceptsTextRequest)
        model.consentAccepted()
        #expect(model.acceptsTextRequest)
        _ = model.openText()
        #expect(!model.acceptsTextRequest)
        _ = model.dismissText()
        model.acknowledged(.pause)
        #expect(!model.acceptsTextRequest)
        _ = model.stop()
        #expect(!model.acceptsTextRequest)
    }

    @Test func oversizedPasteRemainsEditableAcrossEscape() {
        var model = live()
        _ = model.openText()
        let limit = String(repeating: "🌙", count: 256)
        model.updateDraft(limit + "!")
        _ = model.dismissText()
        _ = model.openText()
        #expect(model.submitDraft().isEmpty)
        model.updateDraft(limit)
        #expect(model.canSubmitDraft)
        #expect(model.submitDraft() == [.text(limit)])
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

    @Test func aStepThatCannotBeShownWholeCannotBeApproved() {
        for screenTooSmall in [false, true] {
            var model = live()
            let words = screenTooSmall ? "Click Export CSV in Safari" : String(repeating: "x", count: ShelfMessage.maxConfirm + 1)
            model.confirmRequested(actionID: "a", message: .confirm(words))
            #expect(model.asks(about: "a") == screenTooSmall && !model.asks(about: "b") && !model.asks(about: nil))
            if screenTooSmall { model.questionDoesNotFit() }
            #expect(!model.asks(about: "a") && model.shelf == .tooLong && model.phase == .reviewing)
            #expect(model.confirmApproved().isEmpty && model.phase == .reviewing)
            #expect(model.escape().isEmpty && model.phase == .ready, "Esc still works")
        }
    }

    @Test func muteKeepsAPendingCue() {
        var model = live()
        _ = model.review(.confirm("Click Export CSV in Safari"))
        #expect(model.toggleMute() == [.mute])
        model.acknowledged(.mute)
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
        #expect(!model.isVisible)
        #expect(model.stop().isEmpty)
        #expect(!model.isLive)
        #expect(model.shelf == nil)
        #expect(!model.muted)
    }

    @Test func doubleEscapeIsAlwaysAvailable() {
        #expect(IslandModel().doubleEscapeStops == false)
        #expect(live().doubleEscapeStops)
        var paused = live()
        paused.acknowledged(.pause)
        #expect(paused.doubleEscapeStops)
    }

    @Test func lossEndsAndExplains() {
        var model = live()
        #expect(model.lost(IslandModel.recovery).isEmpty)
        #expect(model.phase == .ended)
        #expect(model.shelf?.kind == .warn)
    }

    @Test func shortcutNoticeShowsEvenWhenNothingIsLive() {
        var model = IslandModel()
        model.showNotice("⌥Space is already in use")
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

import Carbon.HIToolbox

struct IslandShortcutTests {
    @Test func requiresARealModifierAndReservesReviewKeys() {
        #expect(IslandShortcut.standard.isUsable)
        #if APEX_DRIVER_DEV
        #expect(IslandShortcut.standard.label == "⌃⌥Space")
        #else
        #expect(IslandShortcut.standard.label == "⌥Space")
        #endif
        #expect(IslandShortcut(keyCode: UInt32(kVK_Space), modifiers: UInt32(controlKey)).isUsable)
        #expect(!IslandShortcut(keyCode: UInt32(kVK_Space), modifiers: 0).isUsable)
        #expect(!IslandShortcut(keyCode: UInt32(kVK_ANSI_A), modifiers: UInt32(shiftKey)).isUsable)
        #expect(!IslandShortcut(keyCode: UInt32(kVK_Return), modifiers: UInt32(cmdKey)).isUsable)
        #expect(!IslandShortcut(keyCode: UInt32(kVK_Escape), modifiers: UInt32(optionKey)).isUsable)
    }
}
