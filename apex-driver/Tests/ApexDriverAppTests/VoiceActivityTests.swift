import Foundation
import Testing
@testable import ApexDriverApp

/// Frames are synthetic: a sine for "speech", tiny noise for "quiet". No audio hardware.
enum Synth {
    static func frame(epoch: UInt64 = 1, seq: UInt64 = 0, amplitude: Float, hz: Float = 200) -> AudioFrame {
        let samples = (0..<512).map { i in amplitude * sin(2 * .pi * hz * Float(i) / 16_000) }
        return AudioFrame(epoch: epoch, seq: seq, hostTime: 0, samples: samples)
    }
    static func hiss(epoch: UInt64 = 1) -> AudioFrame {
        // Alternating sign: loud but crossing zero every sample.
        AudioFrame(epoch: epoch, seq: 0, hostTime: 0, samples: (0..<512).map { $0 % 2 == 0 ? 0.3 : -0.3 })
    }
    static func voiced(_ epoch: UInt64 = 1) -> AudioFrame { frame(epoch: epoch, amplitude: 0.2) }
    static func quiet(_ epoch: UInt64 = 1) -> AudioFrame { frame(epoch: epoch, amplitude: 0.001) }
}

struct VoiceActivityTests {
    private func run(_ vad: inout VoiceActivity, _ frames: [AudioFrame]) -> [VoiceActivity.Event] {
        frames.flatMap { vad.process($0) }
    }

    @Test func onsetFiresOnTheThirdVoicedFrame() {
        var vad = VoiceActivity()
        #expect(vad.process(Synth.voiced()).isEmpty)
        #expect(vad.process(Synth.voiced()).isEmpty)
        #expect(vad.process(Synth.voiced()) == [.onset(utterance: 1)])
        #expect(vad.process(Synth.voiced()).isEmpty)
    }

    @Test func aBlipShorterThanThreeFramesIsIgnored() {
        var vad = VoiceActivity()
        let events = run(&vad, [Synth.voiced(), Synth.voiced(), Synth.quiet(), Synth.voiced(), Synth.voiced(), Synth.quiet()])
        #expect(events.isEmpty)
    }

    @Test func endNeedsSevenHundredMillisecondsOfQuiet() {
        var vad = VoiceActivity()
        _ = run(&vad, Array(repeating: Synth.voiced(), count: 3))
        for _ in 0..<(VoiceActivity.quietFrames - 1) { #expect(vad.process(Synth.quiet()).isEmpty) }
        #expect(vad.process(Synth.quiet()) == [.end(utterance: 1)])
    }

    @Test func aShortPauseDoesNotEndTheUtterance() {
        var vad = VoiceActivity()
        _ = run(&vad, Array(repeating: Synth.voiced(), count: 3))
        let pause = run(&vad, Array(repeating: Synth.quiet(), count: 10) + [Synth.voiced()])
        #expect(pause.isEmpty)
        let more = run(&vad, Array(repeating: Synth.quiet(), count: VoiceActivity.quietFrames))
        #expect(more == [.end(utterance: 1)])
    }

    @Test func utteranceIDsIncreaseWithinAnEpoch() {
        var vad = VoiceActivity()
        var all: [VoiceActivity.Event] = []
        for _ in 0..<2 {
            all += run(&vad, Array(repeating: Synth.voiced(), count: 3))
            all += run(&vad, Array(repeating: Synth.quiet(), count: VoiceActivity.quietFrames))
        }
        #expect(all == [.onset(utterance: 1), .end(utterance: 1), .onset(utterance: 2), .end(utterance: 2)])
    }

    @Test func aNewEpochRestartsNumberingAndDropsTheOpenUtterance() {
        var vad = VoiceActivity()
        _ = run(&vad, Array(repeating: Synth.voiced(1), count: 3))
        // Quiet in the new epoch: no stale `end` for the cut-off utterance.
        let quiet = run(&vad, Array(repeating: Synth.quiet(2), count: VoiceActivity.quietFrames + 2))
        #expect(quiet.isEmpty)
        #expect(run(&vad, Array(repeating: Synth.voiced(2), count: 3)) == [.onset(utterance: 1)])
    }

    @Test func zeroCrossingHissIsNotSpeech() {
        var vad = VoiceActivity()
        #expect(run(&vad, Array(repeating: Synth.hiss(), count: 10)).isEmpty)
    }

    @Test func steadyLoudNoiseFloorDoesNotTriggerOnceAdapted() {
        var vad = VoiceActivity()
        // Low hum below the minimum threshold never triggers.
        #expect(run(&vad, Array(repeating: Synth.frame(amplitude: 0.008), count: 30)).isEmpty)
    }

    @Test func silenceNeverProducesEvents() {
        var vad = VoiceActivity()
        #expect(run(&vad, Array(repeating: Synth.quiet(), count: 100)).isEmpty)
    }

    @Test func emptyFrameIsHarmless() {
        var vad = VoiceActivity()
        #expect(vad.process(AudioFrame(epoch: 1, seq: 0, hostTime: 0, samples: [])).isEmpty)
    }
}
