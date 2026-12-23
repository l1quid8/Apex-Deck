import AVFoundation
import Foundation

/// Thin OS wrapper: AVAudioEngine input tap → 16 kHz mono Float32 → 512-sample
/// frames → `AudioGate` → the active `VoiceRoute`. All bookkeeping is in
/// `AudioGate`/`FrameChunker` (tested); this file only talks to the hardware.
///
/// Privacy: no audio is ever written anywhere, and the permission prompt only
/// happens in `start` (the caller starts it only when voice ≠ off).
final class MicSession: @unchecked Sendable {
    enum StopReason: String, Sendable {
        case requested, locked, permissionLost = "permission_lost", noInput = "no_input", engineFailed = "engine_failed"
    }

    static let targetRate = 16_000.0

    private let gate: AudioGate
    private let route: VoiceRoute
    private let onStopped: @Sendable (StopReason) -> Void
    private let onRouteLost: @Sendable (String) -> Void
    // Serial: drains the gate into the route, off the real-time tap thread.
    private let drainQueue = DispatchQueue(label: "dev.apexdeck.driver.mic.drain")
    private let state = NSLock()
    private var retired = false
    private var running = false
    private var engine: AVAudioEngine?
    private var converter: AVAudioConverter?
    private var chunker = FrameChunker()
    private var observers: [NSObjectProtocol] = []
    private var lockObserver: NSObjectProtocol?

    init(gate: AudioGate, route: VoiceRoute,
         onRouteLost: @escaping @Sendable (String) -> Void,
         onStopped: @escaping @Sendable (StopReason) -> Void) {
        self.gate = gate
        self.route = route
        self.onRouteLost = onRouteLost
        self.onStopped = onStopped
    }

    /// Asks for microphone permission if undetermined, then starts the engine.
    /// `completion(true)` once the tap is running. Never starts when denied.
    func start(completion: @escaping @Sendable (Bool) -> Void) {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized: begin(completion)
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .audio) { [self] granted in
                granted ? begin(completion) : completion(false)
            }
        default: completion(false)
        }
    }

    func stop() { shutdown(.requested) }

    private func begin(_ completion: @Sendable (Bool) -> Void) {
        let ok: Bool = state.withLock {
            guard !retired else { return false }
            if running { return true }
            guard installTap() else { return false }
            running = true
            observeSystem()
            return true
        }
        completion(ok)
        if !ok { onStopped(.engineFailed) }
    }

    // Caller holds `state`.
    private func installTap() -> Bool {
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let hw = input.outputFormat(forBus: 0)
        guard hw.sampleRate > 0, hw.channelCount > 0,
              let target = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: Self.targetRate, channels: 1, interleaved: false),
              let converter = AVAudioConverter(from: hw, to: target) else { return false }
        input.installTap(onBus: 0, bufferSize: 1024, format: hw) { [weak self] buffer, _ in
            self?.handle(buffer: buffer, target: target)
        }
        do { try engine.start() } catch { input.removeTap(onBus: 0); return false }
        self.engine = engine
        self.converter = converter
        chunker.reset()
        return true
    }

    // Real-time-ish thread: convert, chunk, push. No route calls here.
    private func handle(buffer: AVAudioPCMBuffer, target: AVAudioFormat) {
        guard let converter = state.withLock({ self.converter }) else { return }
        let ratio = Self.targetRate / buffer.format.sampleRate
        let capacity = AVAudioFrameCount(Double(buffer.frameLength) * ratio) + 16
        guard let out = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: capacity) else { return }
        var supplied = false
        var err: NSError?
        converter.convert(to: out, error: &err) { _, status in
            if supplied { status.pointee = .noDataNow; return nil }
            supplied = true
            status.pointee = .haveData
            return buffer
        }
        guard err == nil, let ch = out.floatChannelData, out.frameLength > 0 else { return }
        let samples = Array(UnsafeBufferPointer(start: ch[0], count: Int(out.frameLength)))
        let now = mach_absolute_time()
        let frames = state.withLock { chunker.append(samples) }
        var pushed = false
        for frame in frames {
            switch gate.push(samples: frame, hostTime: now) {
            case .queued: pushed = true
            case .dropped: break
            case .overflow(let epoch):
                onRouteLost("overflow")
                route.resetUtterance(epoch: epoch)
            }
        }
        if pushed { drainQueue.async { [gate, route] in while let f = gate.pop() { route.accept(f) } } }
    }

    /// Device / sample-rate change: bump the epoch first, then rebuild the tap.
    private func configurationChanged() {
        let epoch = gate.deviceChanged()
        route.resetUtterance(epoch: epoch)
        guard AVCaptureDevice.authorizationStatus(for: .audio) == .authorized else { return shutdown(.permissionLost) }
        let ok: Bool = state.withLock {
            guard running else { return true }
            engine?.inputNode.removeTap(onBus: 0)
            engine?.stop()
            engine = nil; converter = nil
            return installTap()
        }
        if !ok { shutdown(.noInput) }
    }

    // Caller holds `state`.
    private func observeSystem() {
        let nc = NotificationCenter.default
        observers.append(nc.addObserver(forName: .AVAudioEngineConfigurationChange, object: nil, queue: nil) { [weak self] _ in
            self?.configurationChanged()
        })
        lockObserver = DistributedNotificationCenter.default().addObserver(
            forName: Notification.Name("com.apple.screenIsLocked"), object: nil, queue: nil) { [weak self] _ in
            self?.shutdown(.locked)
        }
    }

    private func shutdown(_ reason: StopReason) {
        let wasRunning: Bool = state.withLock {
            retired = true
            guard running else { return false }
            running = false
            engine?.inputNode.removeTap(onBus: 0)
            engine?.stop()
            engine = nil; converter = nil
            chunker.reset()
            observers.forEach(NotificationCenter.default.removeObserver)
            observers.removeAll()
            if let l = lockObserver { DistributedNotificationCenter.default().removeObserver(l) }
            lockObserver = nil
            return true
        }
        guard wasRunning else { return }
        gate.reset()
        route.stop()
        onStopped(reason)
    }
}
