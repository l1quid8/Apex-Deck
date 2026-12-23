import Foundation

// C4 voice types (swarm spec §3.5). Lane a1 is the only owner; everything else
// in the voice pipeline codes against these shapes.

/// 512 mono samples at 16 kHz = 32 ms.
struct AudioFrame: Sendable {
    let epoch: UInt64
    let seq: UInt64
    let hostTime: UInt64
    let samples: [Float]
}

enum VoiceEvent: Sendable, Equatable {
    case liveReady
    case onset(epoch: UInt64, utterance: UInt64)
    case partial(text: String, epoch: UInt64, utterance: UInt64)
    case final(text: String, epoch: UInt64, utterance: UInt64)
    /// Utterance ended with no usable final.
    case end(epoch: UInt64, utterance: UInt64)
    /// "stop" / "abort" / "cancel" spotted locally.
    case hardStop(epoch: UInt64)
    case routeLost(reason: String)
}

/// Local and cloud routes both implement this.
protocol VoiceRoute: AnyObject, Sendable {
    var isCloud: Bool { get }
    func start(onEvent: @escaping @Sendable (VoiceEvent) -> Void) throws
    /// Never blocks; drops when over its bound.
    func accept(_ frame: AudioFrame)
    /// Discard partial state for older epochs.
    func resetUtterance(epoch: UInt64)
    func stop()
}
