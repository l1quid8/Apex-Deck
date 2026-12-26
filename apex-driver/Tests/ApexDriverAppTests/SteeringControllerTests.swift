import Testing
@testable import ApexDriverApp

@MainActor
@Suite struct SteeringControllerTests {
    func make(epoch: UInt64 = 1, muted: Bool = false) -> SteeringController {
        SteeringController(epoch: epoch, muted: muted)
    }

    func goals(_ out: [SteeringOutput]) -> [String] {
        out.compactMap { if case .sendGoal(let t, _, _, _) = $0 { return t } else { return nil } }
    }

    @Test func onsetSendsOnsetAndListeningShelf() {
        let c = make()
        let out = c.handle(.onset(epoch: 1, utterance: 1))
        #expect(out.first == .sendOnset(epoch: 1, utterance: 1))
        #expect(out.contains(.shelf(ShelfMessage(.status, "Listening · Actions paused"))))
    }

    @Test func staleEpochDiscarded() {
        let c = make(epoch: 2)
        #expect(c.handle(.onset(epoch: 1, utterance: 1)).isEmpty)
        #expect(c.handle(.partial(text: "hi", epoch: 1, utterance: 1)).isEmpty)
        #expect(c.handle(.final(text: "hi", epoch: 1, utterance: 1)).isEmpty)
        #expect(c.handle(.hardStop(epoch: 1)).isEmpty)
    }

    @Test func epochChangeResetsUtteranceNumbering() {
        let c = make()
        _ = c.handle(.final(text: "one", epoch: 1, utterance: 5))
        c.setEpoch(2)
        #expect(goals(c.handle(.final(text: "two", epoch: 2, utterance: 1))) == ["two"])
    }

    @Test func partialIsSteerShelfAndNeverCommits() {
        let c = make()
        let out = c.handle(.partial(text: "make it warmer", epoch: 1, utterance: 1))
        #expect(out == [.shelf(ShelfMessage(.steer, "make it warmer"))])
    }

    /// The person checks these words. "Listening…" in their place hid what was heard, and was untrue once it was sent.
    @Test func whatWasHeardIsShownWhateverNumbersAreInIt() {
        let c = make()
        let heard = ShelfMessage(.steer, "give them 12.5% off and text 5551234567")
        #expect(c.handle(.partial(text: heard.words, epoch: 1, utterance: 1)) == [.shelf(heard)])
        #expect(c.handle(.final(text: heard.words, epoch: 1, utterance: 1)).last == .shelf(heard))
        #expect(SteeringController.steerShelf("  ") == ShelfMessage(.steer, "Listening…"))
        let long = SteeringController.steerShelf(String(repeating: "word ", count: 60) + "20261222")
        #expect(long.isValid && long.words.hasPrefix("…word") && long.words.hasSuffix(" 20261222"))
    }

    @Test func exactlyOneFinalPerUtterance() {
        let c = make()
        #expect(goals(c.handle(.final(text: "go", epoch: 1, utterance: 1))) == ["go"])
        #expect(c.handle(.final(text: "go", epoch: 1, utterance: 1)).isEmpty)
        #expect(c.handle(.final(text: "other", epoch: 1, utterance: 1)).isEmpty)
        #expect(goals(c.handle(.final(text: "next", epoch: 1, utterance: 2))) == ["next"])
    }

    @Test func finalCarriesSpeechSourceAndIds() {
        let c = make()
        let out = c.handle(.final(text: " go ", epoch: 1, utterance: 3))
        #expect(out.first == .sendGoal(text: "go", source: .speech, utterance: 3, epoch: 1))
    }

    @Test func olderUtteranceDiscardedAfterNewerCommit() {
        let c = make()
        _ = c.handle(.final(text: "new", epoch: 1, utterance: 4))
        #expect(c.handle(.final(text: "old", epoch: 1, utterance: 3)).isEmpty)
        #expect(c.handle(.onset(epoch: 1, utterance: 3)).isEmpty)
    }

    @Test func endWithoutFinalClosesUtteranceAndRejectsLateFinal() {
        let c = make()
        _ = c.handle(.onset(epoch: 1, utterance: 1))
        _ = c.handle(.end(epoch: 1, utterance: 1))
        #expect(c.handle(.final(text: "late", epoch: 1, utterance: 1)).isEmpty)
    }

    @Test func emptyAndOversizedFinalsDoNotSendGoals() {
        let c = make()
        #expect(goals(c.handle(.final(text: "   ", epoch: 1, utterance: 1))).isEmpty)
        let big = String(repeating: "a", count: 1025)
        #expect(goals(c.handle(.final(text: big, epoch: 1, utterance: 2))).isEmpty)
        let max = String(repeating: "a", count: 1024)
        #expect(goals(c.handle(.final(text: max, epoch: 1, utterance: 3))).count == 1)
    }

    @Test func hardStopSendsStopAndBlocksPendingFinal() {
        let c = make()
        _ = c.handle(.onset(epoch: 1, utterance: 1))
        #expect(c.handle(.hardStop(epoch: 1)) == [.sendStop])
        #expect(c.handle(.final(text: "go on", epoch: 1, utterance: 1)).isEmpty)
        // even a later utterance cannot restart the stopped session
        #expect(c.handle(.final(text: "again", epoch: 1, utterance: 2)).isEmpty)
        #expect(c.commitTextAfterBegin("typed").isEmpty)
        c.reset()
        #expect(goals(c.handle(.final(text: "fresh", epoch: 1, utterance: 1))) == ["fresh"])
    }

    @Test func requestStopWorksWhileMuted() {
        let c = make(muted: true)
        #expect(c.requestStop() == [.sendStop])
    }

    @Test func mutedVoiceProducesNothingAndCannotStop() {
        let c = make(muted: true)
        #expect(c.handle(.onset(epoch: 1, utterance: 1)).isEmpty)
        #expect(c.handle(.partial(text: "x", epoch: 1, utterance: 1)).isEmpty)
        #expect(c.handle(.final(text: "x", epoch: 1, utterance: 1)).isEmpty)
        #expect(c.handle(.hardStop(epoch: 1)).isEmpty)
        #expect(!c.isStopped)
    }

    @Test func muteMidUtteranceRejectsItsFinalAfterUnmute() {
        let c = make()
        _ = c.handle(.onset(epoch: 1, utterance: 1))
        _ = c.setMuted(true)
        _ = c.setMuted(false)
        #expect(c.handle(.final(text: "leak", epoch: 1, utterance: 1)).isEmpty)
        #expect(goals(c.handle(.final(text: "fresh", epoch: 1, utterance: 2))) == ["fresh"])
    }

    @Test func textModeSuspendsVoiceAndRestoresMute() {
        let c = make(muted: false)
        _ = c.handle(.onset(epoch: 1, utterance: 1))
        c.beginText()
        #expect(c.handle(.final(text: "voice", epoch: 1, utterance: 1)).isEmpty)
        let out = c.commitText("typed goal")
        #expect(out == [.sendGoal(text: "typed goal", source: .typed, utterance: nil, epoch: nil)])
        #expect(!c.isMuted)
        // the utterance that was in flight cannot supersede the text
        #expect(c.handle(.final(text: "older", epoch: 1, utterance: 1)).isEmpty)
    }

    @Test func textModeRestoresPriorMutedPreference() {
        let c = make(muted: true)
        c.beginText()
        c.discardText()
        #expect(c.isMuted)
        c.beginText()
        _ = c.setMuted(false)   // changed while typing becomes the preference
        _ = c.commitText("x")
        #expect(!c.isMuted)
    }

    @Test func discardedTextSendsNothing() {
        let c = make()
        c.beginText()
        c.discardText()
        #expect(c.commitText("late").isEmpty)
    }

    @Test func emptyTextRejected() {
        let c = make()
        c.beginText()
        #expect(goals(c.commitText("  ")).isEmpty)
    }

    @Test func hardStopStillWorksInTextModeFromNonVoice() {
        let c = make()
        c.beginText()
        #expect(c.requestStop() == [.sendStop])
    }

    @Test func routeLostWarnsWithoutChangingState() {
        let c = make()
        let out = c.handle(.routeLost(reason: "overflow"))
        #expect(out.count == 1)
        if case .shelf(let m) = out[0] { #expect(m.kind == .warn && m.isValid && !m.hasCodeyText) }
        #expect(!c.isStopped)
    }

    @Test func takeoverHoldsAndPromptsThenSpeechContinues() {
        let c = make()
        let out = c.handle(SteeringRuntimeEvent.takeover)
        #expect(out == [.phase(.held), .shelf(ShelfMessage(.status, "You took over · Say or type to continue"))])
        #expect(goals(c.handle(.final(text: "carry on", epoch: 1, utterance: 1))) == ["carry on"])
    }

    @Test func phaseEventsPassThroughAndEndedResets() {
        let c = make()
        #expect(c.handle(SteeringRuntimeEvent.phase(.thinking)) == [.phase(.thinking)])
        _ = c.requestStop()
        #expect(c.handle(SteeringRuntimeEvent.ended) == [.phase(.idle)])
        #expect(!c.isStopped)
    }

    /// §09 worked race: onset while an approval is pending, the final arrives, then "stop" before
    /// a second final. Hard stop ends it; the late final cannot restart it. Nothing here approves.
    @Test func workedRace() {
        let c = make()
        let onset = c.handle(.onset(epoch: 1, utterance: 1))
        #expect(onset.first == .sendOnset(epoch: 1, utterance: 1))   // fence closes before anything else
        #expect(goals(c.handle(.final(text: "the legend on the right", epoch: 1, utterance: 1))) == ["the legend on the right"])
        _ = c.handle(.onset(epoch: 1, utterance: 2))
        #expect(c.handle(.hardStop(epoch: 1)) == [.sendStop])
        #expect(c.handle(.final(text: "yes do it", epoch: 1, utterance: 2)).isEmpty)
    }

    @Test func noOutputEverApproves() {
        // SteeringOutput has no approval case; speech like "yes" is only ever a goal string.
        let c = make()
        let out = c.handle(.final(text: "yes approve it", epoch: 1, utterance: 1))
        #expect(goals(out) == ["yes approve it"])
    }
}

extension SteeringController {
    func commitTextAfterBegin(_ text: String) -> [SteeringOutput] {
        beginText()
        return commitText(text)
    }
}
