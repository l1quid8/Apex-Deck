import Foundation
import Testing
@testable import ApexDriverApp

private final class FakeTransport: WebSocketTransport, @unchecked Sendable {
    private let lock = NSLock()
    private var _sent: [String] = []
    private(set) var connectedURL: URL?
    private(set) var headers: [String: String] = [:]
    private(set) var closed = false
    var onMessage: (@Sendable (String) -> Void)?
    var onClose: (@Sendable (String) -> Void)?
    var sent: [String] { lock.lock(); defer { lock.unlock() }; return _sent }
    func connect(url: URL, headers: [String: String],
                 onMessage: @escaping @Sendable (String) -> Void,
                 onClose: @escaping @Sendable (String) -> Void) {
        connectedURL = url; self.headers = headers
        self.onMessage = onMessage; self.onClose = onClose
    }
    func send(text: String) { lock.lock(); _sent.append(text); lock.unlock() }
    func close() { closed = true }
}

private final class Events: @unchecked Sendable {
    private let lock = NSLock()
    private var _all: [VoiceEvent] = []
    var all: [VoiceEvent] { lock.lock(); defer { lock.unlock() }; return _all }
    func add(_ e: VoiceEvent) { lock.lock(); _all.append(e); lock.unlock() }
}

private struct ScriptedVAD: CloudVAD {
    let script: [UInt64: [VoiceActivity.Event]]
    mutating func process(_ frame: AudioFrame) -> [VoiceActivity.Event] { script[frame.seq] ?? [] }
}

private final class FakeStopRoute: VoiceRoute, @unchecked Sendable {
    var isCloud: Bool { false }
    var onEvent: (@Sendable (VoiceEvent) -> Void)?
    private(set) var frames = 0
    func start(onEvent: @escaping @Sendable (VoiceEvent) -> Void) throws { self.onEvent = onEvent }
    func accept(_ frame: AudioFrame) { frames += 1 }
    func resetUtterance(epoch: UInt64) {}
    func stop() {}
}

private func frame(_ seq: UInt64, epoch: UInt64 = 1, level: Float = 0.1) -> AudioFrame {
    AudioFrame(epoch: epoch, seq: seq, hostTime: 0, samples: [Float](repeating: level, count: 512))
}

private func appendCount(_ sent: [String]) -> Int {
    sent.filter { $0.contains("input_audio_buffer.append") || $0.contains("\"audio\"") }.count
}

private func make(codec: any CloudVoiceCodec = OpenAIRealtimeCodec(),
                  script: [UInt64: [VoiceActivity.Event]] = [3: [.onset(utterance: 1)], 8: [.end(utterance: 1)]],
                  stop: @escaping @Sendable (String) -> Bool = { $0.lowercased().contains("stop") },
                  local: (any VoiceRoute)? = nil)
    throws -> (CloudVoiceRoute, FakeTransport, Events) {
    let t = FakeTransport(), ev = Events()
    let r = CloudVoiceRoute(codec: codec, token: "ek_test", transport: t,
                            makeVAD: { ScriptedVAD(script: script) }, spotStop: stop, localStopRoute: local)
    try r.start { ev.add($0) }
    return (r, t, ev)
}

@Suite struct CloudVoiceCodecTests {
    @Test func openAIEncodesSetupAndAudio() throws {
        let c = OpenAIRealtimeCodec()
        let setup = try #require(parseObject(c.setupMessages()[0]))
        #expect(setup["type"] as? String == "transcription_session.update")
        let session = try #require(setup["session"] as? [String: Any])
        #expect(session["input_audio_format"] as? String == "pcm16")
        #expect(session["turn_detection"] is NSNull)
        let a = try #require(parseObject(c.audioMessage(pcm: Data([1, 2]))))
        #expect(a["type"] as? String == "input_audio_buffer.append")
        #expect(a["audio"] as? String == "AQI=")
        #expect(c.speechEndMessages().first?.contains("input_audio_buffer.commit") == true)
        #expect(c.clearMessages().first?.contains("input_audio_buffer.clear") == true)
        let conn = c.connection(token: "tok")
        #expect(conn.headers["Authorization"] == "Bearer tok")
        #expect(c.sampleRate == 24_000)
    }

    @Test func openAIDecodesCannedFrames() {
        let c = OpenAIRealtimeCodec()
        #expect(c.decode(#"{"type":"conversation.item.input_audio_transcription.delta","delta":"hel"}"#) == [.delta("hel")])
        #expect(c.decode(#"{"type":"conversation.item.input_audio_transcription.completed","transcript":"hello"}"#) == [.completed("hello")])
        #expect(c.decode(#"{"type":"error","error":{"message":"x"}}"#) == [.failed])
        #expect(c.decode(#"{"type":"session.created"}"#).isEmpty)
        #expect(c.decode("not json").isEmpty)
    }

    @Test func geminiEncodesAndDecodes() throws {
        let c = GeminiLiveCodec()
        let setup = try #require(parseObject(c.setupMessages()[0]))
        let s = try #require(setup["setup"] as? [String: Any])
        #expect(s["inputAudioTranscription"] != nil)
        let a = try #require(parseObject(c.audioMessage(pcm: Data([1, 2]))))
        let audio = try #require((a["realtimeInput"] as? [String: Any])?["audio"] as? [String: Any])
        #expect(audio["mimeType"] as? String == "audio/pcm;rate=16000")
        #expect(c.speechStartMessages()[0].contains("activityStart"))
        #expect(c.speechEndMessages()[0].contains("activityEnd"))
        #expect(c.clearMessages().isEmpty)
        #expect(c.connection(token: "tok").url.query == "access_token=tok")
        #expect(c.decode(#"{"serverContent":{"inputTranscription":{"text":"hi"}}}"#) == [.delta("hi")])
        #expect(c.decode(#"{"serverContent":{"turnComplete":true}}"#) == [.completed(nil)])
        #expect(c.decode(#"{"serverContent":{"modelTurn":{}}}"#).isEmpty)
        #expect(c.decode(#"{"error":{"code":1}}"#) == [.failed])
    }

    @Test func pcmEncodingAndResampling() {
        #expect(PCM16.encode([0, 1, -1, 2]) == Data([0, 0, 0xFF, 0x7F, 0x01, 0x80, 0xFF, 0x7F]))
        var r = PCMResampler(from: 16_000, to: 24_000)
        var total = 0
        for _ in 0..<10 { total += r.process([Float](repeating: 0.5, count: 512)).count }
        #expect(abs(total - 7680) <= 2)
        var same = PCMResampler(from: 16_000, to: 16_000)
        #expect(same.process([1, 2, 3]) == [1, 2, 3])
    }
}

@Suite struct CloudVoiceRouteTests {
    @Test func isCloudAndConnectsWithToken() throws {
        let (r, t, _) = try make()
        #expect(r.isCloud)
        #expect(t.headers["Authorization"] == "Bearer ek_test")
        #expect(t.sent.count == 1) // session setup only; no audio yet
    }

    @Test func noAudioSentBeforeOnset() throws {
        let (r, t, ev) = try make()
        for i in 0..<3 { r.accept(frame(UInt64(i))) }
        #expect(appendCount(t.sent) == 0)
        #expect(ev.all.isEmpty)
    }

    @Test func onsetFlushesPreRollThenStreamsUntilEndThenCommits() throws {
        let (r, t, ev) = try make()
        for i in 0...9 { r.accept(frame(UInt64(i))) }
        #expect(ev.all == [.onset(epoch: 1, utterance: 1)])
        // frames 0..3 were in the ring at onset (4), then 4..7 streamed (4) = 8 appends
        #expect(appendCount(t.sent) == 8)
        #expect(t.sent.contains { $0.contains("input_audio_buffer.commit") })
        // after end nothing more is sent
        let before = appendCount(t.sent)
        r.accept(frame(10)); r.accept(frame(11))
        #expect(appendCount(t.sent) == before)
    }

    @Test func preRollIsBounded() throws {
        let (r, t, _) = try make(script: [40: [.onset(utterance: 1)]])
        for i in 0...40 { r.accept(frame(UInt64(i))) }
        #expect(appendCount(t.sent) == CloudVoiceRoute.preRollFrames)
    }

    @Test func partialsAndFinalMapToEpochAndUtterance() throws {
        let (r, t, ev) = try make()
        for i in 0...9 { r.accept(frame(UInt64(i))) }
        t.onMessage?(#"{"type":"conversation.item.input_audio_transcription.delta","delta":"open "}"#)
        t.onMessage?(#"{"type":"conversation.item.input_audio_transcription.delta","delta":"notes"}"#)
        t.onMessage?(#"{"type":"conversation.item.input_audio_transcription.completed","transcript":"open notes"}"#)
        #expect(ev.all == [.onset(epoch: 1, utterance: 1),
                           .partial(text: "open", epoch: 1, utterance: 1),
                           .partial(text: "open notes", epoch: 1, utterance: 1),
                           .final(text: "open notes", epoch: 1, utterance: 1)])
    }

    @Test func emptyFinalBecomesEnd() throws {
        let (r, t, ev) = try make()
        for i in 0...9 { r.accept(frame(UInt64(i))) }
        t.onMessage?(#"{"type":"conversation.item.input_audio_transcription.completed","transcript":"  "}"#)
        #expect(ev.all.last == .end(epoch: 1, utterance: 1))
    }

    @Test func hardStopSpottedOnCloudTranscript() throws {
        let (r, t, ev) = try make()
        for i in 0...9 { r.accept(frame(UInt64(i))) }
        t.onMessage?(#"{"type":"conversation.item.input_audio_transcription.delta","delta":"stop"}"#)
        #expect(ev.all.contains(.hardStop(epoch: 1)))
    }

    @Test func localStopRouteGetsEveryFrameAndItsHardStopIsForwarded() throws {
        let local = FakeStopRoute()
        let (r, _, ev) = try make(local: local)
        for i in 0..<5 { r.accept(frame(UInt64(i))) }
        #expect(local.frames == 5)
        local.onEvent?(.hardStop(epoch: 1))
        local.onEvent?(.routeLost(reason: "x"))   // must not kill the cloud route
        #expect(ev.all == [.onset(epoch: 1, utterance: 1), .hardStop(epoch: 1)])
    }

    @Test func epochChangeClearsBufferAndDropsOldTranscripts() throws {
        let (r, t, ev) = try make()
        for i in 0...5 { r.accept(frame(UInt64(i))) }     // speaking, mid-utterance
        r.resetUtterance(epoch: 2)                          // mute / device change
        #expect(t.sent.contains { $0.contains("input_audio_buffer.clear") })
        t.onMessage?(#"{"type":"conversation.item.input_audio_transcription.completed","transcript":"late"}"#)
        t.onMessage?(#"{"type":"conversation.item.input_audio_transcription.delta","delta":"late"}"#)
        #expect(ev.all == [.onset(epoch: 1, utterance: 1)])   // nothing for the old epoch
        // old-epoch frames are ignored
        let n = t.sent.count
        r.accept(frame(6, epoch: 1))
        #expect(t.sent.count == n)
    }

    @Test func frameWithNewEpochResetsToo() throws {
        let (r, t, ev) = try make()
        for i in 0...5 { r.accept(frame(UInt64(i))) }
        r.accept(frame(0, epoch: 2))
        #expect(t.sent.contains { $0.contains("input_audio_buffer.clear") })
        t.onMessage?(#"{"type":"conversation.item.input_audio_transcription.completed","transcript":"late"}"#)
        #expect(ev.all == [.onset(epoch: 1, utterance: 1)])
    }

    @Test func providerErrorAndCloseBecomeRouteLost() throws {
        let (r, t, ev) = try make()
        t.onMessage?(#"{"type":"error"}"#)
        #expect(ev.all == [.routeLost(reason: "provider_error")])
        let (r2, t2, ev2) = try make()
        defer { r2.stop() }
        t2.onClose?("transport_error")
        #expect(ev2.all == [.routeLost(reason: "transport_error")])
        r.accept(frame(0))
        #expect(appendCount(t.sent) == 0)   // dead route sends nothing
    }

    @Test func stopClosesTransportAndSilencesCallbacks() throws {
        let (r, t, ev) = try make()
        for i in 0...5 { r.accept(frame(UInt64(i))) }
        r.stop()
        #expect(t.closed)
        t.onMessage?(#"{"type":"conversation.item.input_audio_transcription.completed","transcript":"x"}"#)
        t.onClose?("late")
        #expect(ev.all == [.onset(epoch: 1, utterance: 1)])
    }

    @Test func geminiSendsActivityMarkersAndFinishesOnTurnComplete() throws {
        let (r, t, ev) = try make(codec: GeminiLiveCodec())
        for i in 0...9 { r.accept(frame(UInt64(i))) }
        #expect(t.sent.contains { $0.contains("activityStart") })
        #expect(t.sent.contains { $0.contains("activityEnd") })
        t.onMessage?(#"{"serverContent":{"inputTranscription":{"text":"hello "}}}"#)
        t.onMessage?(#"{"serverContent":{"inputTranscription":{"text":"there"}}}"#)
        t.onMessage?(#"{"serverContent":{"turnComplete":true}}"#)
        #expect(ev.all.last == .final(text: "hello there", epoch: 1, utterance: 1))
    }
}

private final class FakeScreen: ScreenFeed, @unchecked Sendable {
    var send: (@Sendable (Data) -> Void)?
    var lost: (@Sendable () -> Void)?
    var stopped = false
    func start(frame: @escaping @Sendable (Data) -> Void, lost: @escaping @Sendable () -> Void) {
        send = frame
        self.lost = lost
    }
    func stop() { stopped = true }
}

@Suite struct LiveMediaTests {
    @Test func oneSocketCarriesVideoAndSilentAudioButRemoteSpeechNeverBecomesAnAction() throws {
        let ws = FakeTransport(), mic = FakeStopRoute(), screen = FakeScreen(), events = Events()
        let route = LiveMediaRoute(token: "fake", screen: screen, speech: mic, transport: ws)
        try route.start { events.add($0) }
        defer { route.stop() }
        route.accept(frame(1))
        #expect(screen.send == nil)
        #expect(ws.sent.count == 1)
        #expect(ws.sent[0].contains("proactiveVideo"))
        ws.onMessage?(#"{"setupComplete":{}}"#)
        route.accept(frame(2))
        #expect(mic.frames == 0)
        screen.send?(Data([1,2,3]))
        route.accept(frame(3, epoch: 0, level: 0))
        route.accept(frame(4, epoch: 0, level: 0))
        screen.send?(Data([4,5,6]))
        #expect(mic.frames == 2)
        #expect(ws.sent.filter { $0.contains("video") }.count == 2)
        #expect(appendCount(ws.sent) == 2)
        ws.onMessage?(#"{"serverContent":{"inputTranscription":{"text":"click Send"},"turnComplete":true}}"#)
        #expect(events.all == [.liveReady])
        for i in 5...7 { route.accept(frame(UInt64(i), epoch: 0)) }
        #expect(events.all == [.liveReady, .onset(epoch: 0, utterance: 1)])
        mic.onEvent?(.onset(epoch: 0, utterance: 1))
        #expect(events.all.count == 2)
        mic.onEvent?(.final(text: "choose the other window", epoch: 0, utterance: 1))
        #expect(events.all.last == .final(text: "choose the other window", epoch: 0, utterance: 1))
        ws.onMessage?(#"{"toolCall":{"functionCalls":[{"name":"stop_driver","id":"1"}]}}"#)
        #expect(events.all.last == .hardStop(epoch: 0))
        #expect(ws.closed && screen.stopped)
    }

    @Test(arguments: ["stop", "disconnect", "capture", "change", "invalidTool", "startup"])
    func failureAndStopRetireEveryCallback(_ fault: String) throws {
        let ws = FakeTransport(), mic = FakeStopRoute(), screen = FakeScreen(), events = Events()
        let route = LiveMediaRoute(token: "fake", screen: screen, speech: mic, transport: ws)
        try route.start { events.add($0) }
        if fault != "startup" {
            ws.onMessage?(#"{"setupComplete":{}}"#)
            route.accept(frame(1))
            screen.send?(Data([1]))
        }
        switch fault {
        case "disconnect": ws.onClose?("disconnected")
        case "capture": screen.lost?()
        case "change": route.resetUtterance(epoch: 1)
        case "invalidTool": ws.onMessage?(#"{"toolCall":{"functionCalls":[{"name":"click"}]}}"#)
        default: route.stop()
        }
        let messages = ws.sent, heard = events.all
        #expect(ws.closed && screen.stopped)
        ws.onMessage?(#"{"setupComplete":{}}"#)
        mic.onEvent?(.final(text:"late", epoch: 0, utterance: 1))
        route.accept(frame(2))
        screen.send?(Data([2]))
        #expect(ws.sent == messages)
        #expect(events.all == heard)
    }

    @Test func filterAndConsent() {
        for forbidden in ["", "com.1password.app", "com.apple.Passwords", "com.apple.SecurityAgent",
                          "dev.apexdeck.driver.practice", "com.bitwarden.desktop", "com.apple.loginwindow"] {
            #expect(!LiveScreen.allowed(forbidden))
        }
        #expect(LiveScreen.allowed("com.apple.TextEdit"))
        let text = ConsentCopy.text(voice: .live, provider: .openai, modelName: "Planner", decide: true, supervised: true)
        for required in ["Google Gemini Live", "continuous microphone", "main display", "charges", "Planner", "⌘↵"] {
            #expect(text.contains(required))
        }
    }
}
