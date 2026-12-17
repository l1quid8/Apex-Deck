import Foundation

/// Energy + zero-crossing voice activity detector over 32 ms frames. Pure: no
/// clock, no audio APIs. Utterance IDs restart at 1 whenever the gate's epoch
/// changes, and an utterance cut off by an epoch change is dropped silently
/// (its end would carry a stale epoch anyway).
struct VoiceActivity: Sendable {
    enum Event: Equatable { case onset(utterance: UInt64), end(utterance: UInt64) }

    static let onsetFrames = 3          // ≈ 96 ms of voiced frames
    static let quietFrames = 22         // ≈ 700 ms of quiet (22 × 32 ms = 704 ms)
    static let minThreshold: Float = 0.01
    static let floorMultiplier: Float = 3
    static let maxZeroCrossingRate: Float = 0.45   // hiss/static crosses zero far more than speech

    private var epoch: UInt64?
    private var utterance: UInt64 = 0
    private var active = false
    private var voicedRun = 0
    private var quietRun = 0
    private var noiseFloor: Float = 0.003

    init() {}

    mutating func process(_ frame: AudioFrame) -> [Event] {
        if epoch != frame.epoch {
            epoch = frame.epoch
            utterance = 0
            active = false
            voicedRun = 0
            quietRun = 0
        }
        let (rms, zcr) = Self.measure(frame.samples)
        let voiced = rms > max(Self.minThreshold, noiseFloor * Self.floorMultiplier)
            && zcr < Self.maxZeroCrossingRate
        if !voiced { adaptFloor(to: rms) }

        var events: [Event] = []
        if active {
            if voiced {
                quietRun = 0
            } else {
                quietRun += 1
                if quietRun >= Self.quietFrames {
                    active = false
                    voicedRun = 0
                    quietRun = 0
                    events.append(.end(utterance: utterance))
                }
            }
        } else if voiced {
            voicedRun += 1
            if voicedRun >= Self.onsetFrames {
                active = true
                quietRun = 0
                utterance += 1
                events.append(.onset(utterance: utterance))
            }
        } else {
            voicedRun = 0
        }
        return events
    }

    /// Tracks quiet frames: down quickly (new quieter room), up slowly (so a
    /// loud-but-unvoiced burst does not raise the bar instantly).
    private mutating func adaptFloor(to rms: Float) {
        let alpha: Float = rms < noiseFloor ? 0.2 : 0.02
        noiseFloor += alpha * (rms - noiseFloor)
    }

    static func measure(_ samples: [Float]) -> (rms: Float, zcr: Float) {
        guard !samples.isEmpty else { return (0, 0) }
        var sum: Float = 0
        var crossings = 0
        var previous = samples[0]
        for sample in samples {
            sum += sample * sample
            if (sample >= 0) != (previous >= 0) { crossings += 1 }
            previous = sample
        }
        return ((sum / Float(samples.count)).squareRoot(),
                Float(crossings) / Float(samples.count))
    }
}
