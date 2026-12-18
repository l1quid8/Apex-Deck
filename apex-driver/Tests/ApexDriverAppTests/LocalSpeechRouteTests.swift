import Foundation
import Testing
@testable import ApexDriverApp

private final class FakeTask: SpeechTask, @unchecked Sendable {
    private let lock = NSLock()
    private(set) var frames = 0
    private(set) var finished = false
    private(set) var cancelled = false
    let onResult: @Sendable (String, Bool) -> Void
    let onError: @Sendable () -> Void
    init(onResult: @escaping @Sendable (String, Bool) -> Void, onError: @escaping @Sendable () -> Void) {
        self.onResult = onResult; self.onError = onError
    }
    func append(_ frame: AudioFrame) { lock.lock(); frames += 1; lock.unlock() }
    func finish() { finished = true }
    func cancel() { cancelled = true }
}

private final class FakeEngine: SpeechEngine, @unchecked Sendable {
    var unavailableReason: String?
    private(set) var tasks: [FakeTask] = []
    func makeTask(onResult: @escaping @Sendable (String, Bool) -> Void,
                  onError: @escaping @Sendable () -> Void) -> SpeechTask {
        let task = FakeTask(onResult: onResult, onError: onError)
        tasks.append(task)
        return task
    }
}

private final class Sink: @unchecked Sendable {
    private let lock = NSLock()
    private var items: [VoiceEvent] = []
    func add(_ e: VoiceEvent) { lock.lock(); items.append(e); lock.unlock() }
    var events: [VoiceEvent] { lock.lock(); defer { lock.unlock() }; return items }
}

struct LocalSpeechRouteTests {
    private func make(stopOnly: Bool = false) throws -> (LocalSpeechRoute, FakeEngine, Sink) {
        let engine = FakeEngine()
        let sink = Sink()
        let route = LocalSpeechRoute(stopOnly: stopOnly, engine: engine)
        try route.start { sink.add($0) }
        return (route, engine, sink)
    }

    private func speak(_ route: LocalSpeechRoute, epoch: UInt64 = 1, frames: Int = 3) {
        for _ in 0..<frames { route.accept(Synth.voiced(epoch)) }
    }

    @Test func refusesWithoutOnDeviceRecognitionAndNeverStartsATask() {
        let engine = FakeEngine()
        engine.unavailableReason = "on_device_unavailable"
        let sink = Sink()
        let route = LocalSpeechRoute(engine: engine)
        #expect(throws: LocalSpeechRouteError.self) { try route.start { sink.add($0) } }
        #expect(sink.events == [.routeLost(reason: "on_device_unavailable")])
        speak(route)
        #expect(engine.tasks.isEmpty)
    }

    @Test func onsetStartsOneTaskWithPreRollAndEmitsOnset() throws {
        let (route, engine, sink) = try make()
        for _ in 0..<4 { route.accept(Synth.quiet()) }
        speak(route)
        #expect(sink.events == [.onset(epoch: 1, utterance: 1)])
        #expect(engine.tasks.count == 1)
        #expect(engine.tasks[0].frames == 7)   // 4 quiet pre-roll + 3 voiced
        route.accept(Synth.voiced())
        #expect(engine.tasks[0].frames == 8)
    }

    @Test func preRollIsCappedAtThreeHundredMilliseconds() throws {
        let (route, engine, _) = try make()
        for _ in 0..<50 { route.accept(Synth.quiet()) }
        speak(route)
        #expect(engine.tasks[0].frames == LocalSpeechRoute.preRollFrames)
    }

    @Test func partialsAndFinalMapThrough() throws {
        let (route, engine, sink) = try make()
        speak(route)
        engine.tasks[0].onResult("open the", false)
        engine.tasks[0].onResult("  open the mail  ", true)
        #expect(sink.events == [.onset(epoch: 1, utterance: 1),
                                .partial(text: "open the", epoch: 1, utterance: 1),
                                .final(text: "open the mail", epoch: 1, utterance: 1)])
    }

    @Test func vadEndFinishesTheTaskAndStopsFeedingIt() throws {
        let (route, engine, _) = try make()
        speak(route)
        for _ in 0..<VoiceActivity.quietFrames { route.accept(Synth.quiet()) }
        #expect(engine.tasks[0].finished)
        let fed = engine.tasks[0].frames
        route.accept(Synth.quiet())
        #expect(engine.tasks[0].frames == fed)
    }

    @Test func emptyFinalBecomesEnd() throws {
        let (route, engine, sink) = try make()
        speak(route)
        engine.tasks[0].onResult("  ", true)
        #expect(sink.events.last == .end(epoch: 1, utterance: 1))
    }

    @Test func recogniserErrorWithoutFinalBecomesEndOnce() throws {
        let (route, engine, sink) = try make()
        speak(route)
        engine.tasks[0].onError()
        engine.tasks[0].onError()
        #expect(sink.events.filter { $0 == .end(epoch: 1, utterance: 1) }.count == 1)
    }

    @Test func stopInAPartialEmitsHardStopOnce() throws {
        let (route, engine, sink) = try make()
        speak(route)
        engine.tasks[0].onResult("stop", false)
        engine.tasks[0].onResult("stop it", true)
        #expect(sink.events.filter { $0 == .hardStop(epoch: 1) }.count == 1)
    }

    @Test func stopOnlyEmitsOnlyHardStop() throws {
        let (route, engine, sink) = try make(stopOnly: true)
        speak(route)
        engine.tasks[0].onResult("open the mail", false)
        engine.tasks[0].onResult("open the mail", true)
        #expect(sink.events.isEmpty)

        speak(route)   // second utterance needs an end first
        for _ in 0..<VoiceActivity.quietFrames { route.accept(Synth.quiet()) }
        speak(route)
        engine.tasks.last!.onResult("abort", false)
        #expect(sink.events == [.hardStop(epoch: 1)])
    }

    @Test func resetUtteranceCancelsTheTaskAndDropsLateResults() throws {
        let (route, engine, sink) = try make()
        speak(route, epoch: 1)
        route.resetUtterance(epoch: 2)
        #expect(engine.tasks[0].cancelled)
        engine.tasks[0].onResult("stop", false)
        engine.tasks[0].onResult("hello", true)
        #expect(sink.events == [.onset(epoch: 1, utterance: 1)])
    }

    @Test func framesFromADeadEpochAreIgnored() throws {
        let (route, engine, _) = try make()
        route.resetUtterance(epoch: 5)
        speak(route, epoch: 4)
        #expect(engine.tasks.isEmpty)
    }

    @Test func epochChangeCancelsTheOpenUtterance() throws {
        let (route, engine, sink) = try make()
        speak(route, epoch: 1)
        route.accept(Synth.quiet(2))
        #expect(engine.tasks[0].cancelled)
        engine.tasks[0].onResult("late words", true)
        #expect(sink.events == [.onset(epoch: 1, utterance: 1)])
    }

    @Test func stopCancelsAndSilencesTheRoute() throws {
        let (route, engine, sink) = try make()
        speak(route)
        route.stop()
        #expect(engine.tasks[0].cancelled)
        engine.tasks[0].onResult("hi", true)
        speak(route)
        #expect(sink.events == [.onset(epoch: 1, utterance: 1)])
        #expect(engine.tasks.count == 1)
    }

    @Test func isLocal() throws {
        let (route, _, _) = try make()
        #expect(!route.isCloud)
    }
}
