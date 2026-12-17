import AVFoundation
import Foundation
@preconcurrency import Speech

/// One recognition pass over a single utterance.
protocol SpeechTask: AnyObject, Sendable {
    func append(_ frame: AudioFrame)
    /// No more audio: let the recogniser deliver its final result.
    func finish()
    func cancel()
}

/// The recogniser behind `LocalSpeechRoute`, injectable so tests never touch
/// the Speech framework.
protocol SpeechEngine: Sendable {
    /// nil when on-device recognition can run; otherwise the `routeLost` reason.
    var unavailableReason: String? { get }
    /// `onResult(text, isFinal)` and `onError` may arrive on any thread.
    func makeTask(onResult: @escaping @Sendable (String, Bool) -> Void,
                  onError: @escaping @Sendable () -> Void) -> SpeechTask
}

enum LocalSpeechRouteError: Error { case unavailable(String) }

/// On-device speech route: local VAD decides when to listen, one recognition
/// request runs per utterance, and the stop spotter watches every transcript.
/// It never falls back to server recognition.
final class LocalSpeechRoute: VoiceRoute, @unchecked Sendable {
    static let preRollFrames = 10   // 300 ms ≈ 9.4 frames of 32 ms

    let isCloud = false
    private let stopOnly: Bool
    private let engine: SpeechEngine
    private let lock = NSLock()

    private var onEvent: (@Sendable (VoiceEvent) -> Void)?
    private var vad = VoiceActivity()
    private var spotter = StopSpotter()
    private var preRoll: [AudioFrame] = []
    private var currentEpoch: UInt64?
    private var floorEpoch: UInt64 = 0          // set by resetUtterance: older epochs are dead
    private var current: Utterance?
    private var running = false

    private final class Utterance: @unchecked Sendable {  // mutated only under the route lock
        let id: UInt64
        let epoch: UInt64
        var task: SpeechTask?
        var delivered = false      // a final or end already went out
        var cancelled = false      // abandoned: late results are dropped
        var audioOpen = true       // VAD has not ended the utterance yet
        init(id: UInt64, epoch: UInt64) { self.id = id; self.epoch = epoch }
    }

    init(stopOnly: Bool = false, engine: SpeechEngine = SystemSpeechEngine()) {
        self.stopOnly = stopOnly
        self.engine = engine
    }

    func start(onEvent: @escaping @Sendable (VoiceEvent) -> Void) throws {
        if let reason = engine.unavailableReason {
            onEvent(.routeLost(reason: reason))
            throw LocalSpeechRouteError.unavailable(reason)
        }
        lock.lock(); defer { lock.unlock() }
        self.onEvent = onEvent
        running = true
    }

    func accept(_ frame: AudioFrame) {
        var out: [VoiceEvent] = []
        var emit: (@Sendable (VoiceEvent) -> Void)?
        lock.lock()
        if running, frame.epoch >= floorEpoch {
            emit = onEvent
            if currentEpoch != frame.epoch {
                abandonLocked()
                preRoll.removeAll()
                spotter.resetUtterances()
                currentEpoch = frame.epoch
            }
            process(frame, into: &out)
        }
        lock.unlock()
        if let emit { for event in out { emit(event) } }
    }

    func resetUtterance(epoch: UInt64) {
        lock.lock(); defer { lock.unlock() }
        floorEpoch = max(floorEpoch, epoch)
        if let current, current.epoch < epoch { abandonLocked() }
        if currentEpoch.map({ $0 < epoch }) == true {
            preRoll.removeAll()
        }
    }

    func stop() {
        lock.lock(); defer { lock.unlock() }
        abandonLocked()
        running = false
        onEvent = nil
        preRoll.removeAll()
    }

    // MARK: - locked helpers

    private func abandonLocked() {
        current?.cancelled = true
        current?.task?.cancel()
        current = nil
        vad = VoiceActivity()
    }

    private func process(_ frame: AudioFrame, into out: inout [VoiceEvent]) {
        let events = vad.process(frame)
        // Between utterances keep a short ring so the first syllable is not lost.
        let wasIdle = current == nil
        if wasIdle {
            preRoll.append(frame)
            if preRoll.count > Self.preRollFrames { preRoll.removeFirst() }
        } else if let current, current.audioOpen {
            current.task?.append(frame)
        }
        for event in events {
            switch event {
            case .onset(let id):
                let utterance = Utterance(id: id, epoch: frame.epoch)
                utterance.task = engine.makeTask(
                    onResult: { [weak self] text, isFinal in
                        self?.handleResult(text, isFinal: isFinal, utterance: utterance)
                    },
                    onError: { [weak self] in self?.handleError(utterance: utterance) })
                current = utterance
                for old in preRoll { utterance.task?.append(old) }   // includes this frame
                preRoll.removeAll()
                if !stopOnly { out.append(.onset(epoch: frame.epoch, utterance: id)) }
            case .end(let id):
                if let current, current.id == id {
                    current.audioOpen = false
                    current.task?.finish()
                }
            }
        }
    }

    private func handleResult(_ text: String, isFinal: Bool, utterance: Utterance) {
        var out: [VoiceEvent] = []
        var emit: (@Sendable (VoiceEvent) -> Void)?
        lock.lock()
        if running, !utterance.cancelled, !utterance.delivered,
           utterance.epoch == currentEpoch, utterance.epoch >= floorEpoch {
            emit = onEvent
            if let stop = spotter.ingest(text, epoch: utterance.epoch, utterance: utterance.id,
                                         currentEpoch: currentEpoch ?? utterance.epoch) {
                out.append(stop)
            }
            if !stopOnly {
                if isFinal {
                    utterance.delivered = true
                    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
                    out.append(trimmed.isEmpty
                        ? .end(epoch: utterance.epoch, utterance: utterance.id)
                        : .final(text: trimmed, epoch: utterance.epoch, utterance: utterance.id))
                } else {
                    out.append(.partial(text: text, epoch: utterance.epoch, utterance: utterance.id))
                }
            } else if isFinal {
                utterance.delivered = true
            }
            if isFinal, current === utterance { current = nil }
        }
        lock.unlock()
        if let emit { for event in out { emit(event) } }
    }

    private func handleError(utterance: Utterance) {
        var emit: (@Sendable (VoiceEvent) -> Void)?
        lock.lock()
        if running, !utterance.cancelled, !utterance.delivered, utterance.epoch == currentEpoch, utterance.epoch >= floorEpoch {
            utterance.delivered = true
            if !stopOnly { emit = onEvent }
            if current === utterance { current = nil }
        }
        lock.unlock()
        emit?(.end(epoch: utterance.epoch, utterance: utterance.id))
    }
}

// MARK: - Real recogniser (thin; exercised only on a live Mac)

final class SystemSpeechEngine: SpeechEngine, @unchecked Sendable {
    private let recognizer: SFSpeechRecognizer?

    init(locale: Locale = .current) { recognizer = SFSpeechRecognizer(locale: locale) }

    var unavailableReason: String? {
        guard let recognizer, recognizer.supportsOnDeviceRecognition else { return "on_device_unavailable" }
        guard SFSpeechRecognizer.authorizationStatus() == .authorized else { return "speech_not_authorized" }
        return nil
    }

    func makeTask(onResult: @escaping @Sendable (String, Bool) -> Void,
                  onError: @escaping @Sendable () -> Void) -> SpeechTask {
        let request = SFSpeechAudioBufferRecognitionRequest()
        request.requiresOnDeviceRecognition = true   // never server recognition
        request.shouldReportPartialResults = true
        let task = SFTask(request: request)
        task.recognition = recognizer?.recognitionTask(with: request) { result, error in
            if let result {
                onResult(result.bestTranscription.formattedString, result.isFinal)
            } else if error != nil {
                onError()
            }
        }
        if task.recognition == nil { onError() }
        return task
    }

    private final class SFTask: SpeechTask, @unchecked Sendable {
        let request: SFSpeechAudioBufferRecognitionRequest
        var recognition: SFSpeechRecognitionTask?
        private let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16_000,
                                           channels: 1, interleaved: false)!
        init(request: SFSpeechAudioBufferRecognitionRequest) { self.request = request }

        func append(_ frame: AudioFrame) {
            guard let buffer = AVAudioPCMBuffer(pcmFormat: format,
                                                frameCapacity: AVAudioFrameCount(frame.samples.count)),
                  let channel = buffer.floatChannelData?[0] else { return }
            buffer.frameLength = AVAudioFrameCount(frame.samples.count)
            frame.samples.withUnsafeBufferPointer { channel.update(from: $0.baseAddress!, count: frame.samples.count) }
            request.append(buffer)
        }
        func finish() { request.endAudio() }
        func cancel() { recognition?.cancel(); request.endAudio() }
    }
}
