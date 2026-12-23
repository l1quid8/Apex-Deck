import Foundation
import Testing
@testable import ApexDriverApp

private final class FakeRoute: VoiceRoute, @unchecked Sendable {
    var isCloud: Bool { false }
    private let lock = NSLock()
    private var _onEvent: (@Sendable (VoiceEvent) -> Void)?
    private(set) var resets: [UInt64] = []
    private(set) var stopped = 0
    func start(onEvent: @escaping @Sendable (VoiceEvent) -> Void) throws { lock.withLock { _onEvent = onEvent } }
    func accept(_ frame: AudioFrame) {}
    func resetUtterance(epoch: UInt64) { lock.withLock { resets.append(epoch) } }
    func stop() { lock.withLock { stopped += 1 } }
    func emit(_ e: VoiceEvent) { lock.withLock { _onEvent }?(e) }
}

private final class FakeMic: MicControl, @unchecked Sendable {
    private(set) var starts = 0
    private(set) var stops = 0
    var grant = true
    func start(completion: @escaping @Sendable (Bool) -> Void) { starts += 1; completion(grant) }
    func stop() { stops += 1 }
}

@MainActor
private final class Harness {
    let route = FakeRoute()
    let mic = FakeMic()
    let gate = AudioGate()
    var outputs: [SteeringOutput] = []
    var parts = VoiceEngineParts()
    init(speechAllowed: Bool = true) {
        let route = route, mic = mic, gate = gate
        parts.makeGate = { gate }
        parts.makeLocalRoute = { route }
        parts.makeMic = { _, _, _, _ in mic }
        parts.authorizeSpeech = { speechAllowed }
    }
    func engine() -> LiveVoiceEngine { LiveVoiceEngine(parts: parts) }
    func start(_ engine: LiveVoiceEngine, _ mode: VoiceMode = .local) throws {
        try engine.start(mode) { [self] in outputs.append($0) }
    }
    func settle() async { for _ in 0..<20 { await Task.yield(); try? await Task.sleep(for: .milliseconds(5)) } }
}

@MainActor
@Suite struct LiveVoiceEngineTests {
    @Test func localSpeechBecomesOnsetAndGoalNeverAnApproval() async throws {
        let h = Harness(); let e = h.engine()
        try h.start(e)
        await h.settle()
        #expect(h.mic.starts == 1)
        h.route.emit(.onset(epoch: 0, utterance: 1))
        h.route.emit(.final(text: "make it warmer", epoch: 0, utterance: 1))
        await h.settle()
        #expect(h.outputs.contains(.sendOnset(epoch: 0, utterance: 1)))
        #expect(h.outputs.contains(.sendGoal(text: "make it warmer", source: .speech, utterance: 1, epoch: 0)))
    }

    @Test func hardStopSurfacesAsSendStop() async throws {
        let h = Harness(); let e = h.engine()
        try h.start(e); await h.settle()
        h.route.emit(.hardStop(epoch: 0)); await h.settle()
        #expect(h.outputs.contains(.sendStop))
    }

    @Test func mutedSpeechCannotStopOrCommit() async throws {
        let h = Harness(); let e = h.engine()
        try h.start(e); await h.settle()
        e.setMuted(true)
        let epoch = h.gate.epoch
        #expect(epoch == 1 && h.route.resets == [1])
        h.route.emit(.hardStop(epoch: epoch)); h.route.emit(.final(text: "go", epoch: epoch, utterance: 1))
        await h.settle()
        #expect(h.outputs.isEmpty)
    }

    @Test func staleEpochEventsAreDroppedAfterMute() async throws {
        let h = Harness(); let e = h.engine()
        try h.start(e); await h.settle()
        h.route.emit(.onset(epoch: 0, utterance: 1)); await h.settle()
        e.setMuted(true); e.setMuted(false)
        h.outputs.removeAll()
        h.route.emit(.final(text: "late", epoch: 0, utterance: 1)); await h.settle()
        #expect(h.outputs.isEmpty)
    }

    @Test func textModeMutesVoiceAndRestoresThePreference() async throws {
        let h = Harness(); let e = h.engine()
        try h.start(e); await h.settle()
        e.textBegan()
        #expect(h.gate.isMuted)
        e.textEnded()
        #expect(!h.gate.isMuted)
        e.setMuted(true); e.textBegan(); e.textEnded()
        #expect(h.gate.isMuted) // the person's own mute survives typing
    }

    @Test func unauthorizedSpeechFailsClosedWithoutStartingTheMic() async throws {
        let h = Harness(speechAllowed: false); let e = h.engine()
        try h.start(e); await h.settle()
        #expect(h.mic.starts == 0 && !e.isRunning)
        #expect(h.outputs.count == 1)
        if case .shelf(let m) = h.outputs[0] { #expect(m.kind == .warn && m.isValid && !m.hasCodeyText) } else { Issue.record("expected a shelf notice") }
    }

    @Test func cloudRouteIsMadeAsynchronouslyFromTheFactoryAndStartsTheMic() async throws {
        let h = Harness()
        let cloud = FakeRoute()
        h.parts.makeCloudRoute = { try await Task.sleep(for: .milliseconds(20)); return cloud }
        let e2 = h.engine()
        try h.start(e2, .cloud)
        #expect(e2.isRunning)
        await h.settle()
        #expect(h.mic.starts == 1 && cloud.stopped == 0 && h.route.stopped == 0)
        cloud.emit(.final(text: "go", epoch: 0, utterance: 1)); cloud.emit(.onset(epoch: 0, utterance: 1))
        e2.stop()
        #expect(cloud.stopped == 1 && !e2.isRunning)
    }

    @Test func aRefusedTokenFailsClosedAndNeverFallsBackToLocal() async throws {
        let h = Harness()
        h.parts.makeCloudRoute = { throw InstalledRuntime.Failure.unavailable }
        let e = h.engine()
        try h.start(e, .cloud)
        await h.settle()
        #expect(h.mic.starts == 0 && !e.isRunning)
        if case .shelf(let m) = h.outputs.first { #expect(m.kind == .warn && m.isValid && !m.hasCodeyText) } else { Issue.record("expected a notice") }
    }

    @Test func cloudWithoutAFactoryRefusesAndNeverUsesTheLocalRoute() async throws {
        let h = Harness(); let e = h.engine()
        #expect(throws: VoiceEngineError.cloudUnavailable) { try h.start(e, .cloud) }
        #expect(h.mic.starts == 0 && !e.isRunning)
    }

    @Test func micLossIsAWarningAndStopTearsEverythingDown() async throws {
        let h = Harness(); h.mic.grant = false; let e = h.engine()
        try h.start(e); await h.settle()
        #expect(h.outputs.contains { if case .shelf(let m) = $0 { return m.kind == .warn } else { return false } })
        e.stop()
        #expect(h.mic.stops == 1 && h.route.stopped >= 1 && !e.isRunning)
        h.outputs.removeAll()
        h.route.emit(.hardStop(epoch: 0)); await h.settle()
        #expect(h.outputs.isEmpty) // nothing after stop
    }
}

@MainActor
@Suite struct LiveInterruptionTests {
    @Test func newerOnsetBlocksTheOldFinalEvenBeforeNewWordsArrive() async throws {
        let h = Harness()
        let route = h.route
        h.parts.makeCloudRoute = { route }
        let engine = h.engine()
        try h.start(engine, .live)
        await h.settle()
        route.emit(.onset(epoch: 0, utterance: 1))
        route.emit(.onset(epoch: 0, utterance: 2))
        route.emit(.final(text: "old", epoch: 0, utterance: 1))
        route.emit(.final(text: "new", epoch: 0, utterance: 2))
        route.emit(.routeLost(reason: "screen"))
        await h.settle()
        #expect(!engine.isRunning)
        #expect(h.outputs.last == .sendStop)
        #expect(h.outputs.contains(.sendOnset(epoch: 0, utterance: 2)))
        #expect(!h.outputs.contains(.sendGoal(text: "old", source: .speech, utterance: 1, epoch: 0)))
        #expect(h.outputs.contains(.sendGoal(text: "new", source: .speech, utterance: 2, epoch: 0)))
    }
}
