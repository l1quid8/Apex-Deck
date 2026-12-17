import Foundation

/// The testable core of the mic pipeline (swarm spec §3.5). It owns the epoch,
/// frame sequence numbers, utterance IDs and the bounded hand-off queue between
/// the real-time tap and the voice route. It never sees a route and never
/// touches audio hardware.
///
/// Rules:
/// - mute ⇒ epoch + 1, and every frame is dropped (before any route) until unmute.
/// - device / sample-rate change ⇒ epoch + 1, queued frames and partial state dropped.
/// - queue bound 64 frames (2 s). Overflow discards the whole in-progress
///   utterance (queue cleared, epoch + 1) and the caller reports `routeLost("overflow")`.
final class AudioGate: @unchecked Sendable {
    static let frameSamples = 512
    static let defaultCapacity = 64

    enum PushResult: Equatable, Sendable {
        case queued
        case dropped(muted: Bool)
        /// The queue was full. The utterance in progress is gone; `epoch` is the new one.
        case overflow(epoch: UInt64)
    }

    private let lock = NSLock()
    private let capacity: Int
    private var _epoch: UInt64 = 0
    private var _muted = false
    private var seq: UInt64 = 0
    private var utterance: UInt64 = 0
    private var queue: [AudioFrame] = []
    private var head = 0

    init(capacity: Int = AudioGate.defaultCapacity, startMuted: Bool = false) {
        precondition(capacity > 0)
        self.capacity = capacity
        self._muted = startMuted
        queue.reserveCapacity(capacity)
    }

    var epoch: UInt64 { lock.withLock { _epoch } }
    var isMuted: Bool { lock.withLock { _muted } }
    var queuedCount: Int { lock.withLock { queue.count - head } }

    /// Returns the epoch now in force. Muting an already muted gate changes nothing.
    @discardableResult
    func setMuted(_ muted: Bool) -> UInt64 {
        lock.withLock {
            if muted && !_muted { bump() }
            _muted = muted
            return _epoch
        }
    }

    /// Input device or sample rate changed: older partial state is invalid.
    @discardableResult
    func deviceChanged() -> UInt64 {
        lock.withLock { bump(); return _epoch }
    }

    /// Hard reset on session end so a later session starts clean.
    func reset() {
        lock.withLock { bump(); _muted = false }
    }

    /// Allocates the next utterance ID for the current epoch (IDs restart per epoch).
    func nextUtterance() -> UInt64 {
        lock.withLock { utterance += 1; return utterance }
    }

    /// Called from the tap path. Cheap and non-blocking apart from the short lock.
    func push(samples: [Float], hostTime: UInt64) -> PushResult {
        lock.withLock {
            if _muted { return .dropped(muted: true) }
            if queue.count - head >= capacity {
                bump()
                return .overflow(epoch: _epoch)
            }
            queue.append(AudioFrame(epoch: _epoch, seq: seq, hostTime: hostTime, samples: samples))
            seq += 1
            return .queued
        }
    }

    /// Consumer side. Frames of a dead epoch never come out.
    func pop() -> AudioFrame? {
        lock.withLock {
            while head < queue.count {
                let frame = queue[head]
                head += 1
                if head == queue.count { queue.removeAll(keepingCapacity: true); head = 0 }
                if frame.epoch == _epoch { return frame }
            }
            return nil
        }
    }

    private func bump() {
        _epoch += 1
        seq = 0
        utterance = 0
        queue.removeAll(keepingCapacity: true)
        head = 0
    }
}

/// Cuts arbitrary-length 16 kHz mono buffers into exact 512-sample frames.
struct FrameChunker {
    private var pending: [Float] = []

    mutating func append(_ samples: [Float]) -> [[Float]] {
        pending.append(contentsOf: samples)
        var out: [[Float]] = []
        var start = 0
        while pending.count - start >= AudioGate.frameSamples {
            out.append(Array(pending[start..<start + AudioGate.frameSamples]))
            start += AudioGate.frameSamples
        }
        if start > 0 { pending.removeFirst(start) }
        return out
    }

    /// Drop a partial frame (device change, mute): it belongs to the old epoch.
    mutating func reset() { pending.removeAll(keepingCapacity: true) }
}
