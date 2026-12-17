import Foundation

// MARK: - Provider seam (frozen inside this lane)

enum CloudProvider: String, Sendable { case openai, gemini }

struct CloudConnection: Equatable, Sendable {
    let url: URL
    let headers: [String: String]
}

enum ProviderTranscriptEvent: Equatable, Sendable {
    /// Incremental text; the route accumulates it into the partial.
    case delta(String)
    /// Utterance transcript done. `nil` ⇒ use the accumulated deltas.
    case completed(String?)
    case failed
}

/// One encoder/decoder per provider; the only place wire names live.
protocol CloudVoiceCodec: Sendable {
    var provider: CloudProvider { get }
    var sampleRate: Int { get }
    func connection(token: String) -> CloudConnection
    func setupMessages() -> [String]
    func audioMessage(pcm: Data) -> String
    func speechStartMessages() -> [String]
    func speechEndMessages() -> [String]
    func clearMessages() -> [String]
    func decode(_ text: String) -> [ProviderTranscriptEvent]
}

func json(_ object: [String: Any]) -> String {
    let data = (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])) ?? Data("{}".utf8)
    return String(decoding: data, as: UTF8.self)
}

func parseObject(_ text: String) -> [String: Any]? {
    (try? JSONSerialization.jsonObject(with: Data(text.utf8))) as? [String: Any]
}

// MARK: - PCM16 encoding + resampling

/// Stateful linear resampler (carries one sample across frames so there is no seam).
struct PCMResampler: Sendable {
    private let step: Double          // input samples consumed per output sample
    private var carry: Float?
    private var pos: Double = 0
    init(from: Int, to: Int) { step = Double(from) / Double(to) }

    mutating func process(_ input: [Float]) -> [Float] {
        if step == 1 { return input }
        var buf = input
        if let c = carry { buf.insert(c, at: 0) }
        guard buf.count >= 2 else { carry = buf.first; return [] }
        var out: [Float] = []
        out.reserveCapacity(Int(Double(buf.count) / step) + 1)
        let last = Double(buf.count - 1)
        while pos < last {
            let i = Int(pos), f = Float(pos - Double(i))
            out.append(buf[i] + (buf[i + 1] - buf[i]) * f)
            pos += step
        }
        pos -= last
        carry = buf[buf.count - 1]
        return out
    }
}

enum PCM16 {
    /// Little-endian signed 16-bit.
    static func encode(_ samples: [Float]) -> Data {
        var data = Data(capacity: samples.count * 2)
        for s in samples {
            let v = Int16((max(-1, min(1, s)) * 32767).rounded())
            data.append(UInt8(truncatingIfNeeded: v))
            data.append(UInt8(truncatingIfNeeded: v >> 8))
        }
        return data
    }
}

// MARK: - Route

protocol CloudVAD: Sendable {
    mutating func process(_ frame: AudioFrame) -> [VoiceActivity.Event]
}
extension VoiceActivity: CloudVAD {}

/// Cloud transcription only (§3.5). Audio leaves the Mac solely between local onset and
/// end (+ pre-roll); the local VAD gates sending and local spotting runs in parallel.
final class CloudVoiceRoute: VoiceRoute, @unchecked Sendable {
    var isCloud: Bool { true }

    /// 300 ms pre-roll + the 3 voiced frames (≈ 96 ms) the VAD needs before onset fires.
    static let preRollFrames = 13

    private let codec: any CloudVoiceCodec
    private let token: String
    private let transport: any WebSocketTransport
    private let makeVAD: @Sendable () -> any CloudVAD
    private let spotStop: @Sendable (String) -> Bool
    private let localStopRoute: (any VoiceRoute)?

    private struct Utterance { let epoch: UInt64; let id: UInt64; var text = "" }

    private let lock = NSLock()
    private var onEvent: (@Sendable (VoiceEvent) -> Void)?
    private var running = false
    private var epoch: UInt64 = 0
    private var vad: any CloudVAD
    private var resampler: PCMResampler
    private var ring: [AudioFrame] = []
    private var speaking = false
    private var awaiting: [Utterance] = []   // sent, not yet final; head is oldest
    private var connectionGeneration: UInt64 = 0

    init(codec: any CloudVoiceCodec, token: String, transport: any WebSocketTransport,
         makeVAD: @escaping @Sendable () -> any CloudVAD = { VoiceActivity() },
         spotStop: @escaping @Sendable (String) -> Bool,
         localStopRoute: (any VoiceRoute)? = nil) {
        self.codec = codec
        self.token = token
        self.transport = transport
        self.makeVAD = makeVAD
        self.spotStop = spotStop
        self.localStopRoute = localStopRoute
        self.vad = makeVAD()
        self.resampler = PCMResampler(from: 16_000, to: codec.sampleRate)
    }

    func start(onEvent: @escaping @Sendable (VoiceEvent) -> Void) throws {
        lock.lock()
        guard !running else { lock.unlock(); return }
        running = true
        self.onEvent = onEvent
        let gen = connectionGeneration
        lock.unlock()

        let conn = codec.connection(token: token)
        transport.connect(url: conn.url, headers: conn.headers,
                          onMessage: { [weak self] in self?.handle(message: $0, generation: gen) },
                          onClose: { [weak self] reason in self?.lost(reason, generation: gen) })
        for m in codec.setupMessages() { transport.send(text: m) }
        // The on-device spotter only ever reports a hard stop; its route loss is not ours.
        try? localStopRoute?.start { [weak self] event in
            if case .hardStop = event { self?.emit(event) }
        }
    }

    func accept(_ frame: AudioFrame) {
        lock.lock()
        guard running, frame.epoch >= epoch else { lock.unlock(); return }
        var events: [VoiceEvent] = []
        var outgoing: [String] = []
        if frame.epoch > epoch { resetLocked(to: frame.epoch, outgoing: &outgoing) }

        ring.append(frame)
        if ring.count > Self.preRollFrames { ring.removeFirst(ring.count - Self.preRollFrames) }

        for ev in vad.process(frame) {
            switch ev {
            case .onset(let id):
                guard !speaking else { continue }
                speaking = true
                awaiting.append(Utterance(epoch: frame.epoch, id: id))
                events.append(.onset(epoch: frame.epoch, utterance: id))
                outgoing += codec.speechStartMessages()
                for f in ring { outgoing.append(audioMessage(f)) }
                ring.removeAll(keepingCapacity: true)
            case .end:
                guard speaking else { continue }
                speaking = false
                outgoing += codec.speechEndMessages()
            }
        }
        // Frames after the onset flush (the onset frame itself was sent from the ring).
        if speaking, events.isEmpty { outgoing.append(audioMessage(frame)); ring.removeAll(keepingCapacity: true) }
        let cb = onEvent
        let local = localStopRoute
        lock.unlock()

        for m in outgoing { transport.send(text: m) }
        for e in events { cb?(e) }
        local?.accept(frame)
    }

    func resetUtterance(epoch newEpoch: UInt64) {
        lock.lock()
        guard running, newEpoch >= epoch else { lock.unlock(); return }
        var outgoing: [String] = []
        resetLocked(to: newEpoch, outgoing: &outgoing)
        lock.unlock()
        for m in outgoing { transport.send(text: m) }
        localStopRoute?.resetUtterance(epoch: newEpoch)
    }

    func stop() {
        lock.lock()
        running = false
        onEvent = nil
        connectionGeneration &+= 1
        awaiting.removeAll(); ring.removeAll(); speaking = false
        lock.unlock()
        transport.close()
        localStopRoute?.stop()
    }

    // MARK: internals

    /// Mute / device change / explicit reset: clear provider buffer, forget everything older.
    private func resetLocked(to newEpoch: UInt64, outgoing: inout [String]) {
        if speaking || !awaiting.isEmpty { outgoing += codec.clearMessages() }
        epoch = newEpoch
        vad = makeVAD()
        resampler = PCMResampler(from: 16_000, to: codec.sampleRate)
        ring.removeAll(); speaking = false; awaiting.removeAll()
    }

    private func audioMessage(_ frame: AudioFrame) -> String {
        // Called under lock; resampler state is lock-protected.
        let samples = resampler.process(frame.samples)
        return codec.audioMessage(pcm: PCM16.encode(samples))
    }

    private func emit(_ event: VoiceEvent) {
        lock.lock(); let cb = running ? onEvent : nil; lock.unlock()
        cb?(event)
    }

    private func lost(_ reason: String, generation: UInt64) {
        lock.lock()
        guard running, generation == connectionGeneration else { lock.unlock(); return }
        running = false
        let cb = onEvent
        onEvent = nil
        lock.unlock()
        cb?(.routeLost(reason: reason))
    }

    private func handle(message: String, generation: UInt64) {
        let decoded = codec.decode(message)
        guard !decoded.isEmpty else { return }
        var events: [VoiceEvent] = []
        var failed = false
        lock.lock()
        guard running, generation == connectionGeneration else { lock.unlock(); return }
        for item in decoded {
            switch item {
            case .failed:
                failed = true
            case .delta(let d):
                guard !awaiting.isEmpty else { continue }   // stale (reset/mute) ⇒ dropped
                awaiting[0].text += d
                let u = awaiting[0]
                let text = u.text.trimmingCharacters(in: .whitespacesAndNewlines)
                if spotStop(text) { events.append(.hardStop(epoch: u.epoch)) }
                events.append(.partial(text: text, epoch: u.epoch, utterance: u.id))
            case .completed(let full):
                guard !awaiting.isEmpty else { continue }
                // Gemini keeps the turn open while speaking; only finish ended utterances.
                if speaking, awaiting.count == 1 { continue }
                let u = awaiting.removeFirst()
                let text = (full ?? u.text).trimmingCharacters(in: .whitespacesAndNewlines)
                if text.isEmpty {
                    events.append(.end(epoch: u.epoch, utterance: u.id))
                } else {
                    if spotStop(text) { events.append(.hardStop(epoch: u.epoch)) }
                    events.append(.final(text: text, epoch: u.epoch, utterance: u.id))
                }
            }
        }
        let cb = onEvent
        if failed { running = false; onEvent = nil }
        lock.unlock()
        for e in events { cb?(e) }
        if failed { cb?(.routeLost(reason: "provider_error")) }
    }
}

// MARK: - SWARM-STUB(a1): C4 types, §3.5 verbatim. Delete when a1's VoiceTypes.swift merges.
struct AudioFrame: Sendable { let epoch: UInt64; let seq: UInt64; let hostTime: UInt64; let samples: [Float] }
enum VoiceEvent: Sendable, Equatable {
    case onset(epoch: UInt64, utterance: UInt64)
    case partial(text: String, epoch: UInt64, utterance: UInt64)
    case final(text: String, epoch: UInt64, utterance: UInt64)
    case end(epoch: UInt64, utterance: UInt64)
    case hardStop(epoch: UInt64)
    case routeLost(reason: String)
}
protocol VoiceRoute: AnyObject, Sendable {
    var isCloud: Bool { get }
    func start(onEvent: @escaping @Sendable (VoiceEvent) -> Void) throws
    func accept(_ frame: AudioFrame)
    func resetUtterance(epoch: UInt64)
    func stop()
}

// MARK: - SWARM-STUB(a2): frozen shape of VoiceActivity. Delete when a2's VoiceActivity.swift merges.
struct VoiceActivity: Sendable {
    enum Event: Equatable, Sendable { case onset(utterance: UInt64), end(utterance: UInt64) }
    init() {}
    mutating func process(_ frame: AudioFrame) -> [VoiceActivity.Event] { [] }
}
