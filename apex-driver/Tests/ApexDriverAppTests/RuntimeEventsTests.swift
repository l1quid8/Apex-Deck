import Foundation
import Testing
@testable import ApexDriverApp

private let action = String(repeating: "b", count: 32)

private func line(_ json: String) -> RuntimeLine { RuntimeEvent.classify(Data(json.utf8)) }
private func event(_ json: String) -> RuntimeEvent? {
    if case .event(let e) = line(json) { return e }
    return nil
}

struct RuntimeEventsTests {
    @Test func onlyStructuredProgressKeepsTheActingPanelCompact() throws {
        let body = #"{"kind":"status","spans":[{"text":"Switching tabs"}],"cue":null}"#
        let update = try #require(event(#"{"event":"progress","message":\#(body)}"#))
        guard case .shelf(let progress) = update else { Issue.record("Wrong event"); return }
        var m = IslandModel()
        _ = m.reveal()
        _ = m.reserved()
        _ = m.consentGiven()
        m.consentAccepted()
        m.hostShelf(progress)
        #expect(m.shelf == nil)
        m.driverPhase(.acting)
        m.hostShelf(progress)
        #expect(m.shelf?.words == "Switching tabs")
        #expect(m.shelf?.progress == .working)
        m.hostShelf(ShelfMessage(.status,"Switching tabs"))
        #expect(m.shelf?.progress == nil)
        m.hostShelf(progress)
        #expect(m.shelf?.progress == nil)
        m.driverPhase(.acting)
        m.hostShelf(ShelfMessage(.warn,"Wait"))
        m.hostShelf(progress)
        #expect(m.shelf?.kind == .warn)
        m.confirmRequested(actionID:action,message:.confirm("Switch?"))
        m.hostShelf(progress)
        #expect(m.shelf?.kind == .confirm)
        m.tookOver(.keyboard)
        m.hostShelf(progress)
        #expect(m.shelf?.progress == nil)
        for bad in [#"{"kind":"warn","spans":[{"text":"Wait"}]}"#,
                    #"{"kind":"status","spans":[{"text":"A"},{"text":"B"}]}"#,
                    #"{"kind":"confirm","spans":[{"text":"Switch?"}],"cue":"⌘↵ · Esc"}"#] {
            #expect(line(#"{"event":"progress","message":\#(bad)}"#) == .ignoredEvent)
        }
    }

    @Test func decodesEveryEvent() {
        #expect(event(#"{"event":"phase","phase":"thinking"}"#) == .phase(.thinking))
        #expect(event(#"{"version":1,"event":"takeover","reason":"tap_lost"}"#) == .takeover(.tapLost))
        #expect(event(#"{"event":"ended","reason":"finished"}"#) == .ended(.finished))
        #expect(event(#"{"event":"confirm_cleared","action_id":"\#(action)","outcome":"expired"}"#)
                == .confirmCleared(actionID: action, outcome: .expired))
        let shelf = #"{"kind":"status","spans":[{"text":"Looking around"}],"cue":null}"#
        #expect(event(#"{"event":"shelf","message":\#(shelf)}"#) == .shelf(ShelfMessage(.status, "Looking around")))
        let confirm = #"{"kind":"confirm","spans":[{"text":"Press the seven"}],"cue":"⌘↵ · Esc"}"#
        #expect(event(#"{"event":"confirm","action_id":"\#(action)","message":\#(confirm)}"#)
                == .confirm(actionID: action, message: .confirm("Press the seven")))
    }

    @Test func repliesAreNotEvents() {
        #expect(line(#"{"version":1,"state":"ready","seq":3}"#) == .reply)
        #expect(line(#"{"event":"phase","phase":"held","seq":3}"#) == .reply)
        #expect(line("not json") == .reply)
    }

    @Test(arguments: [
        #"{"event":"warp","x":1}"#,                                        // unknown event
        #"{"event":"phase","phase":"dancing"}"#,                          // unknown value
        #"{"event":"phase","phase":"held","extra":1}"#,                    // extra key
        #"{"event":"phase"}"#,                                             // missing key
        #"{"version":2,"event":"phase","phase":"held"}"#,                  // wrong version
        #"{"event":"takeover","reason":"mind_control"}"#,
        #"{"event":"confirm_cleared","action_id":"ABC","outcome":"approved"}"#,
        #"{"event":"confirm_cleared","action_id":"\#(action)","outcome":"maybe"}"#,
        #"{"event":"ended","reason":7}"#,
    ])
    func malformedEventsAreIgnored(json: String) {
        #expect(line(json) == .ignoredEvent)
    }

    @Test func shelfCopyRulesApplyToHostText() {
        // Codey text, a confirm without its cue, and a plain shelf carrying a cue are all dropped.
        let codey = #"{"kind":"status","spans":[{"text":"Click at 128, 74"}],"cue":null}"#
        let bareConfirm = #"{"kind":"confirm","spans":[{"text":"Press it"}],"cue":null}"#
        let cuedStatus = #"{"kind":"status","spans":[{"text":"Hello"}],"cue":"⌘↵ · Esc"}"#
        for message in [codey, bareConfirm, cuedStatus] {
            #expect(line(#"{"event":"shelf","message":\#(message)}"#) == .ignoredEvent)
        }
        // A shelf event can never be a confirm cue.
        let confirm = #"{"kind":"confirm","spans":[{"text":"Press it"}],"cue":"⌘↵ · Esc"}"#
        #expect(line(#"{"event":"shelf","message":\#(confirm)}"#) == .ignoredEvent)
    }

    private func sent(_ kind: ShelfKind, _ words: String) -> RuntimeLine {
        let cue = kind == .confirm ? #""⌘↵ · Esc""# : "null"
        let body = #"{"kind":"\#(kind.rawValue)","spans":[{"text":"\#(words)"}],"cue":\#(cue)}"#
        return line(kind == .confirm ? #"{"event":"confirm","action_id":"\#(action)","message":\#(body)}"#
                                     : #"{"event":"shelf","message":\#(body)}"#)
    }

    /// The helper listens for ⌘↵ before the cue is sent, so a cue dropped here could be approved unseen.
    @Test(arguments: ["Type “5551234567”?", "Click “Pay $19.99”?", "Which invoice, 20261222 or 20261223?",
                      "Give them 15% off?", "Send 1,250 of them?", "Use #ff8800, 12 px wide?"])
    func whatMustBeAnsweredOrKnownIsNeverDroppedForHowItReads(_ words: String) {
        #expect(sent(.confirm, words) == .event(.confirm(actionID: action, message: .confirm(words))))
        #expect(sent(.steer, words) == .event(.shelf(ShelfMessage(.steer, words))))
        #expect(sent(.warn, words) == .event(.shelf(ShelfMessage(.warn, words))))
        #expect(sent(.status, words) == .ignoredEvent)
    }

    @Test func whatMustBeSeenIsShortenedAndChatterThatLongIsDropped() throws {
        let long = String(repeating: "word ", count: 60) + "end?"
        guard case .event(.confirm(_, let step)) = sent(.confirm, long) else { Issue.record("the step was dropped"); return }
        #expect(step.words == long && step.approvable, "a step to approve is never shortened")
        for kind in [ShelfKind.steer, .warn] {
            let shown: ShelfMessage
            switch sent(kind, long) {
            case .event(.confirm(_, let message)), .event(.shelf(let message)): shown = message
            default: Issue.record("\(kind) was dropped"); continue
            }
            #expect(shown.kind == kind && shown.isValid && shown.words.hasSuffix("word…"))
        }
        #expect(sent(.status, long) == .ignoredEvent)
    }

    @Test func shelfJSONAdjustSpansBecomeDials() throws {
        let json = #"""
        {"kind":"status","spans":[{"text":"Making it "},
         {"text":"a little warmer","adjust":{"ref":"e3","view":21,"value":0.42,"min":0,"max":1}}],"cue":null}
        """#
        let message = try JSONDecoder().decode(ShelfMessage.self, from: Data(json.utf8))
        #expect(message.spans == [.text("Making it "), .adjustable(id: "21:e3", text: "a little warmer")])
        #expect(message.dials["21:e3"] == DialState(ref: "e3", view: 21, value: 0.42, min: 0, max: 1))
        #expect(message.words == "Making it a little warmer")
        #expect(message.isValid && !message.hasCodeyText)
        // Round trip.
        let again = try JSONDecoder().decode(ShelfMessage.self, from: JSONEncoder().encode(message))
        #expect(again == message)
    }

    @Test(arguments: [
        #"{"kind":"status","spans":[{"text":"x","adjust":{"ref":"e3","view":21,"value":2,"min":0,"max":1}}],"cue":null}"#,
        #"{"kind":"status","spans":[{"text":"x","adjust":{"ref":"3","view":21,"value":0.5,"min":0,"max":1}}],"cue":null}"#,
        #"{"kind":"status","spans":[{"text":"x","adjust":{"ref":"e3","view":0,"value":0.5,"min":0,"max":1}}],"cue":null}"#,
        #"{"kind":"status","spans":[{"text":"x","adjust":{"ref":"e3","view":1,"value":0.5,"min":1,"max":1}}],"cue":null}"#,
        #"{"kind":"status","spans":[{"text":"x","adjust":{"ref":"e3","view":1,"value":0.5,"min":0,"max":1,"x":1}}],"cue":null}"#,
        #"{"kind":"whisper","spans":[{"text":"x"}],"cue":null}"#,
        #"{"kind":"status","spans":[{"text":"x","bold":true}],"cue":null}"#,
        #"{"kind":"status","spans":[{"text":"x"}],"cue":null,"extra":1}"#,
    ])
    func badShelfJSONThrows(json: String) {
        #expect(throws: (any Error).self) { try JSONDecoder().decode(ShelfMessage.self, from: Data(json.utf8)) }
    }

    @Test func tallyCounts() {
        let tally = EventTally()
        tally.ignore(); tally.ignore()
        #expect(tally.ignored == 2)
    }
}

struct IslandEventModelTests {
    private func live() -> IslandModel {
        var m = IslandModel()
        _ = m.reveal(); _ = m.reserved(); _ = m.consentGiven(); m.consentAccepted()
        return m
    }

    @Test func phasesDriveTheIsland() {
        var m = live()
        m.driverPhase(.listening)
        #expect(m.phase == .listening)
        #expect(m.shelf?.words == "Listening · Actions paused")
        m.driverPhase(.thinking); #expect(m.phase == .thinking)
        m.driverPhase(.acting); #expect(m.phase == .acting)
        #expect(!m.canAdjust && !m.canPeek)
        m.driverPhase(.paused); #expect(m.phase == .paused && m.canAdjust)
        m.driverPhase(.ready); #expect(m.phase == .ready && m.shelf == nil)
    }

    @Test func confirmShowsCueAndClearsOnlyForItsAction() {
        var m = live()
        m.driverPhase(.thinking)
        m.confirmRequested(actionID: action, message: .confirm("Press the seven"))
        #expect(m.phase == .reviewing && m.capturesConfirmKeys)
        #expect(m.shelf?.cue == "⌘↵ · Esc")
        // A phase event cannot dismiss the cue, and neither can another action's clear.
        m.driverPhase(.acting)
        m.confirmCleared(actionID: String(repeating: "c", count: 32), outcome: .approved)
        #expect(m.phase == .reviewing)
        m.confirmCleared(actionID: action, outcome: .approved)
        #expect(m.phase == .ready && m.pendingConfirm == nil)
        #expect(m.shelf?.words == "Approved once")
    }

    @Test func muteReleasesListeningAndIgnoresALateOnset() {
        var m = live()
        m.driverPhase(.listening)
        #expect(m.toggleMute() == [.mute])
        #expect(!m.muted && m.phase == .listening)
        m.acknowledged(.mute)
        m.driverPhase(.listening)
        #expect(m.muted && m.phase == .ready && m.shelf?.words == "Preview muted")
        #expect(m.acceptsTextRequest)
        m.acknowledged(.unmute)
        m.driverPhase(.listening)
        #expect(m.phase == .listening)
    }

    @Test func typingCanReplaceSpeechAndEscapeDoesNotRestartIt() {
        var m = live()
        m.driverPhase(.listening)
        m.showSteer("I didn't catch that · Say it again or type")
        #expect(m.shelf?.words.contains("didn't catch") == true)
        #expect(m.acceptsTextRequest)
        _ = m.openText()
        #expect(m.canBecomeKey)
        m.updateDraft("type test")
        m.driverPhase(.listening)
        #expect(m.dismissText().isEmpty)
        #expect(m.phase == .ready && m.draft == "type test")
        m.tookOver(.pointer)
        #expect(m.acceptsTextRequest)
        _ = m.openText()
        _ = m.dismissText()
        #expect(m.phase == .held)
    }

    @Test func pauseIsAvailableWhileTheIslandIsWorking() {
        for phase in [DriverPhase.thinking, .listening, .acting, .held] {
            var m = live()
            m.driverPhase(phase)
            #expect(m.togglePause() == [.pause])
        }
    }

    @Test func pausingACueWaitsForAcknowledgementAndIgnoresLateEvents() {
        var m = live()
        m.confirmRequested(actionID: action, message: .confirm("Click Apply?"))
        #expect(m.togglePause() == [.pause])
        #expect(m.capturesConfirmKeys && m.pendingActionID == action)
        // The host can acknowledge before confirm_cleared reaches the main actor.
        m.acknowledged(.pause)
        #expect(!m.capturesConfirmKeys && m.pendingConfirm == nil && m.pendingActionID == nil)
        m.confirmCleared(actionID: action, outcome: .invalidated)
        m.driverPhase(.paused)
        m.driverPhase(.listening)
        m.tookOver(.pointer)
        m.driverPhase(.held)
        m.driverPhase(.ready)
        m.confirmRequested(actionID: action, message: .confirm("Click Apply?"))
        #expect(m.phase == .paused && m.shelf?.words == "Paused")
        #expect(m.togglePause() == [.resume])
        m.acknowledged(.resume)
        #expect(m.phase == .ready && m.shelf == nil && m.pendingActionID == nil)
        m.driverPhase(.thinking)
        #expect(m.phase == .thinking)
    }

    @Test func invalidConfirmIsRefused() {
        var m = live()
        for bad in [ShelfMessage(.status, "Hi"), ShelfMessage(.confirm, "Press it"), .confirm("  ")] {
            m.confirmRequested(actionID: action, message: bad)
            #expect(m.phase == .ready && m.shelf == nil)
        }
    }

    @Test func numbersInACueAQuestionOrAnEndingReachTheShelf() {
        var m = live()
        m.driverPhase(.acting)
        m.hostShelf(ShelfMessage(.status, "Typing “5551234567”"))
        #expect(m.shelf?.progress == .working, "chatter keeps the filter")
        let cue = ShelfMessage.confirm("Type “5551234567”?")
        m.confirmRequested(actionID: action, message: cue)
        #expect(m.phase == .reviewing && m.shelf == cue && m.pendingConfirm == cue)
        m.confirmCleared(actionID: action, outcome: .declined)
        let question = ShelfMessage(.steer, "Which invoice, 20261222 or 20261223?")
        m.hostShelf(question)
        #expect(m.shelf == question && m.question == question)
        let ending = ShelfMessage(.warn, "“$19.99” isn't in this window.")
        m.hostShelf(ending)
        #expect(m.shelf == ending)
    }

    @Test func confirmClosesTheTextField() {
        var m = live()
        _ = m.openText()
        m.updateDraft("warmer")
        m.confirmRequested(actionID: action, message: .confirm("Press it"))
        #expect(m.phase == .reviewing && !m.canBecomeKey)
        m.confirmCleared(actionID: action, outcome: .declined)
        #expect(m.shelf?.words == "Declined")
    }

    @Test func uncertainDeliveryKeepsTheWarningInsteadOfClaimingTakeover() {
        var m = live()
        m.tookOver(.pointer)
        m.driverPhase(.acting)
        let warning = ShelfMessage(.warn, "I'm not sure that worked — paused")
        m.hostShelf(warning)
        m.driverPhase(.held)
        #expect(m.phase == .held && m.shelf == warning)
        _ = m.openText()
        #expect(m.dismissText().isEmpty && m.shelf == warning)
        m.driverPhase(.ready)
        m.driverPhase(.held)
        #expect(m.shelf?.words == "Check the result before trying again.")
    }

    @Test func takeoverReasonSurvivesHeldAndCancellingText() {
        for (reason, hint) in [(TakeoverReason.pointer, "Paused"), (.keyboard, "Paused"),
                               (.escape, "Esc"), (.tapLost, "monitoring"), (.locked, "locked")] {
            var m = live()
            m.confirmRequested(actionID: action, message: .confirm("Press it"))
            m.tookOver(reason)
            m.driverPhase(.held)
            m.confirmCleared(actionID: action, outcome: .invalidated)
            let notice = m.shelf
            #expect(notice?.words.contains(hint) == true)
            #expect(m.pendingActionID == nil && !m.capturesConfirmKeys)
            _ = m.openText()
            #expect(m.dismissText().isEmpty && m.shelf == notice)
        }
    }

    @Test func takeoverHoldsThenContinues() {
        var m = live()
        m.confirmRequested(actionID: action, message: .confirm("Press it"))
        m.tookOver(.pointer)
        #expect(m.phase == .held && m.pendingConfirm == nil && !m.capturesConfirmKeys)
        #expect(m.shelf?.words == "Paused while you work · Type to continue")
        #expect(m.continueDriving() == [.continueDriving])
        #expect(!m.canAdjust)
        // Text can be opened from held and returns there.
        _ = m.openText()
        #expect(m.phase == .typing)
        _ = m.dismissText()
        #expect(m.phase == .held)
        m.driverPhase(.thinking)
        #expect(m.continueDriving().isEmpty)
    }

    @Test func endedReturnsToIdleOrNotice() {
        for (reason, hidden) in [(EndReason.stop, true), (.finished, false), (.revoked, false)] {
            var m = live()
            m.driverPhase(.acting)
            m.hostEnded(reason)
            #expect(m.phase == .ended && !m.isLive)
            #expect(m.isVisible == !hidden)
            #expect(m.shelf?.hasCodeyText != true)
        }
    }

    /// The Host ends a session as finished for one reason only: its limit on actions.
    @Test func theSessionLimitIsNotCalledDone() {
        var m = live()
        m.driverPhase(.acting)
        m.hostShelf(ShelfMessage(.status, "That's my limit for this session"))
        m.hostEnded(.finished)
        #expect(m.shelf == ShelfMessage(.warn, "That's my limit for this session. Open it again to go on."))
        #expect(m.phase == .ended && m.shelf?.isValid == true)
    }

    @Test func hostShelfNeverOverwritesTextOrReview() {
        var m = live()
        m.hostShelf(ShelfMessage(.status, "Looking"))
        #expect(m.shelf?.words == "Looking")
        _ = m.openText()
        m.hostShelf(ShelfMessage(.status, "Other"))
        #expect(m.shelf?.kind == .text)
    }
}

private let sid = String(repeating: "a", count: 64)

private func pair() throws -> (client: RuntimeSocket, server: RuntimeSocket) {
    var ends = [Int32](repeating: -1, count: 2)
    guard socketpair(AF_UNIX, SOCK_STREAM, 0, &ends) == 0 else { throw InstalledRuntime.Failure.unavailable }
    return (try RuntimeSocket(taking: ends[0]), try RuntimeSocket(taking: ends[1]))
}

private final class Inbox: @unchecked Sendable {
    private let lock = NSLock()
    private var items: [RuntimeEvent] = []
    func add(_ e: RuntimeEvent) { lock.withLock { items.append(e) } }
    var all: [RuntimeEvent] { lock.withLock { items } }
}

struct RuntimeSessionEventTests {
    private func start(_ inbox: Inbox) async throws -> (RuntimeSession, RuntimeSocket, RuntimeSocket) {
        let daemon = try pair(), helper = try pair()
        let session = RuntimeSession(connections: .init(
            service: { daemon.client }, activate: {}, helper: { helper.client }
        ), onEvent: { event, _ in inbox.add(event) }, onLoss: {})
        func answer(_ state: String) throws {
            try daemon.server.sendLine(Data(#"{"version":1,"state":"\#(state)","session":"\#(sid)"}"#.utf8) + [10])
        }
        let r1 = Task.detached { _ = try daemon.server.nextLine(timeout: .seconds(15)); try answer("reserved") }
        try await session.perform(.reserve); try await r1.value
        let r2 = Task.detached { _ = try daemon.server.nextLine(timeout: .seconds(15)); try answer("ready") }
        try await session.perform(.consent); try await r2.value
        return (session, daemon.server, helper.server)
    }

    @Test func pendingTakeoverPreventsStaleTextWithoutConsumingASequence() async throws {
        let inbox = Inbox()
        let (session, daemon, helper) = try await start(inbox)
        defer { session.stop(); _ = helper }
        let takeover = Data(#"{"event":"takeover","reason":"keyboard"}"#.utf8) + [10]
        try daemon.sendLine(takeover)
        for _ in 0..<100 where inbox.all.isEmpty { try await Task.sleep(for:.milliseconds(2)) }
        #expect(inbox.all == [.takeover(.keyboard)])
        // The reader has seen takeover but the submitting UI still has its
        // previous state. The only request on this socket must be Pause.
        let peer = Task.detached { () -> (String?,Int?) in
            let request = try daemon.nextLine(timeout:.seconds(2))
            let data = try JSONSerialization.jsonObject(with:request) as? [String:Any]
            let op = data?["op"] as? String
            let answer = op == "pause" ? "paused" : "ready"
            try daemon.sendLine(Data(#"{"version":1,"state":"\#(answer)","session":"\#(sid)","seq":2}"#.utf8) + [10])
            return (op,data?["seq"] as? Int)
        }
        do {
            try await session.perform(.text("old draft"))
            Issue.record("Sent stale draft")
        } catch is RuntimeSession.TextSuperseded {
            try await session.perform(.pause)
        }
        let (op,seq) = try await peer.value
        #expect(op == "pause" && seq == 2)
    }

    @Test func bufferedTakeoverAndLaterGeometryChangeEachInvalidateOnlyTheOlderDraft() async throws {
        let inbox = Inbox()
        let (session, daemon, helper) = try await start(inbox)
        defer { session.stop(); _ = helper }
        let initial = session.textFence(observedEvents:0)
        let updating = Task { try await session.perform(.islandRects([[11,0,400,28]])) }
        let first = try await Task.detached { try daemon.nextLine(timeout:.seconds(2)) }.value
        let initialMessage = try JSONSerialization.jsonObject(with:first) as? [String:Any]
        #expect(initialMessage?["op"] as? String == "island_rects")
        let submitting = Task { try await session.perform(.text("interrupted"),textFence:initial) }
        try daemon.sendLine(Data(#"{"event":"takeover","reason":"pointer"}"#.utf8) + [10])
        try daemon.sendLine(Data(#"{"version":1,"state":"ready","session":"\#(sid)","seq":2}"#.utf8) + [10])
        try await updating.value
        await #expect(throws: RuntimeSession.TextSuperseded.self) { try await submitting.value }
        #expect(inbox.all == [.takeover(.pointer)])
        let afterTakeover = session.textFence(observedEvents:1)
        session.invalidateQueuedText()
        await #expect(throws: RuntimeSession.TextSuperseded.self) {
            try await session.perform(.text("previous geometry"),textFence:afterTakeover)
        }
        #expect(!daemon.hasPendingInput())
        let peer = Task.detached {
            let line = try daemon.nextLine(timeout:.seconds(2))
            let current = try JSONSerialization.jsonObject(with:line) as? [String:Any]
            #expect(current?["text"] as? String == "new draft")
            #expect(current?["seq"] as? Int == 3)
            #expect(current?["events"] == nil && current?["local"] == nil)
            try daemon.sendLine(Data(#"{"version":1,"state":"ready","session":"\#(sid)","seq":3}"#.utf8) + [10])
        }
        try await session.perform(.text("new draft"),textFence:session.textFence(observedEvents:1))
        try await peer.value
    }

    @Test func idleEventsAreDeliveredAndUnknownOnesCounted() async throws {
        let inbox = Inbox()
        let (session, daemon, _) = try await start(inbox)
        try daemon.sendLine(Data(#"{"event":"phase","phase":"listening"}"#.utf8) + [10])
        try daemon.sendLine(Data(#"{"event":"mystery"}"#.utf8) + [10])
        for _ in 0..<100 where inbox.all.isEmpty || session.ignoredEvents.ignored == 0 {
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(inbox.all == [.phase(.listening)])
        #expect(session.ignoredEvents.ignored == 1)
        // The session is still usable: an event is not a revocation.
        let reply = Task.detached { _ = try daemon.nextLine(timeout: .seconds(15))
            try daemon.sendLine(Data(#"{"version":1,"state":"ready","session":"\#(sid)","seq":2}"#.utf8) + [10]) }
        try await session.perform(.continueDriving)
        try await reply.value
        session.stop()
    }

    @Test func eventsInterleaveWithRepliesAndNewOpsEncodeExactly() async throws {
        let inbox = Inbox()
        let (session, daemon, _) = try await start(inbox)
        let peer = Task.detached { () -> [Data] in
            var seen: [Data] = []
            for _ in 0..<3 {
                let line = try daemon.nextLine(timeout: .seconds(15))
                let request = try #require(try JSONSerialization.jsonObject(with: line) as? [String: Any])
                seen.append(line)
                // An event lands between the request and its reply.
                try daemon.sendLine(Data(#"{"event":"phase","phase":"thinking"}"#.utf8) + [10])
                try daemon.sendLine(Data(#"{"version":1,"state":"ready","session":"\#(sid)","seq":\#(request["seq"] as! Int)}"#.utf8) + [10])
            }
            return seen
        }
        try await session.perform(.goal("Warm it up", source: .speech, utterance: 4, epoch: 2))
        try await session.perform(.dial(ref: "e3", view: 21, op: .set, value: 0.4))
        try await session.perform(.onset(epoch: 2, utterance: 5))
        let seen = try await peer.value.map {
            try #require(try JSONSerialization.jsonObject(with: $0) as? [String: Any])
        }
        #expect(seen[0]["op"] as? String == "goal" && seen[0]["source"] as? String == "speech")
        #expect(seen[0]["utterance"] as? Int == 4 && seen[0]["epoch"] as? Int == 2 && seen[0]["text"] as? String == "Warm it up")
        #expect(seen[1]["op"] as? String == "dial" && seen[1]["dial_op"] as? String == "set")
        #expect(seen[1]["ref"] as? String == "e3" && seen[1]["view"] as? Int == 21 && seen[1]["value"] as? Double == 0.4)
        #expect(seen[2]["op"] as? String == "onset" && seen[2]["epoch"] as? Int == 2)
        #expect(inbox.all.count == 3)
        session.stop()
    }

    @Test func voiceTokenIsRequestedByRouteAndARefusalThrows() async throws {
        let (session, daemon, _) = try await start(Inbox())
        let peer = Task.detached { () -> [String] in
            var routes: [String] = []
            for extra in [#","token":"ek_test","expires_at":1800000000,"model":"gpt-4o-transcribe""#, #","refused":"unavailable""#] {
                let line = try daemon.nextLine(timeout: .seconds(15))
                let request = try #require(try JSONSerialization.jsonObject(with: line) as? [String: Any])
                #expect(request["op"] as? String == "voice_token")
                routes.append(request["route"] as? String ?? "")
                try daemon.sendLine(Data(#"{"version":1,"state":"ready","session":"\#(sid)","seq":\#(request["seq"] as! Int)\#(extra)}"#.utf8) + [10])
            }
            return routes
        }
        let minted = try await session.voiceToken(.openai)
        #expect(minted == .init(token: "ek_test", expiresAt: 1_800_000_000, model: "gpt-4o-transcribe"))
        await #expect(throws: InstalledRuntime.Failure.unavailable) { try await session.voiceToken(.gemini) }
        #expect(try await peer.value == ["openai", "gemini"])
        session.stop()
    }

    /// The host may take up to 10 s to mint; a 2.5 s answer is a success, not a lost session.
    @Test func aSlowVoiceTokenIsWaitedFor() async throws {
        #expect(RuntimeSession.replyTimeout("voice_token") > .seconds(10))
        #expect(RuntimeSession.replyTimeout("dial") > .seconds(3))
        #expect(RuntimeSession.replyTimeout("mute") == .seconds(2))
        let (session, daemon, _) = try await start(Inbox())
        let peer = Task.detached {
            let line = try daemon.nextLine(timeout: .seconds(15))
            let request = try #require(try JSONSerialization.jsonObject(with: line) as? [String: Any])
            try await Task.sleep(for: .milliseconds(2500))
            try daemon.sendLine(Data(#"{"version":1,"state":"ready","session":"\#(sid)","seq":\#(request["seq"] as! Int),"token":"ek_slow","expires_at":1800000000,"model":"m"}"#.utf8) + [10])
        }
        let minted = try await session.voiceToken(.openai)
        #expect(minted.token == "ek_slow")
        try await peer.value
        session.stop()
    }

    @Test func invalidNewOpsAreRefusedBeforeAnythingIsSent() async throws {
        let (session, daemon, _) = try await start(Inbox())
        for bad in [RuntimeSession.Command.goal("", source: .typed, utterance: nil, epoch: nil),
                    .goal("hi", source: .speech, utterance: nil, epoch: nil),
                    .dial(ref: "x1", view: 1, op: .begin, value: nil),
                    .dial(ref: "e1", view: 1, op: .set, value: nil),
                    .dial(ref: "e1", view: 1, op: .set, value: .infinity),
                    .islandRects(Array(repeating: [0, 0, 1, 1], count: 5))] {
            await #expect(throws: InstalledRuntime.Failure.invalidInput) { try await session.perform(bad) }
        }
        #expect(!daemon.hasPendingInput())
        session.stop()
    }

    @Test func profilesReplyIsParsedStrictly() throws {
        let ok = Data(#"{"version":1,"state":"profiles","profiles":[{"id":"ab","name":"Qwen","level":"preview"}]}"#.utf8)
        #expect(try RuntimeSession.parseProfiles(ok) == [.init(id: "ab", name: "Qwen", level: "preview")])
        for bad in [#"{"version":1,"state":"profiles","profiles":[{"id":"ab","name":"Q","level":"none"}]}"#,
                    #"{"version":1,"state":"profiles","profiles":[{"id":"ab","name":"Q","level":"preview","x":1}]}"#,
                    #"{"version":1,"state":"ready","profiles":[]}"#] {
            #expect(throws: (any Error).self) { try RuntimeSession.parseProfiles(Data(bad.utf8)) }
        }
    }

    @Test func islandRectsAreGlobalTopLeftAndRoundedOutward() {
        let r = IslandRects.global(frame: CGRect(x: 100.4, y: 1000.5, width: 200.2, height: 40), primaryScreenHeight: 1080)
        #expect(r == [100, 39, 201, 40 + 1])
    }
}

@MainActor
private final class FakeEngine: VoiceEngine {
    var started: [VoiceMode] = []
    var stops = 0
    var fail = false
    var output: (@MainActor (SteeringOutput) -> Void)?
    func start(_ mode: VoiceMode, output: @escaping @MainActor (SteeringOutput) -> Void) throws {
        if fail { throw InstalledRuntime.Failure.unavailable }
        started.append(mode); self.output = output
    }
    func stop() { stops += 1 }
}

@MainActor
struct VoiceCoordinatorTests {
    @Test func micOnlyWhenVoiceIsNotOffAndOutputsReachTheRuntime() {
        let engine = FakeEngine()
        var sent: [RuntimeSession.Command] = []
        var stopped = 0
        let v = VoiceCoordinator(engine: engine, send: { sent.append($0) }, steer: { _ in }, stopSession: { stopped += 1 })
        #expect(v.begin(.off) && engine.started.isEmpty && !v.running)
        #expect(v.begin(.local) && engine.started == [.local] && v.running)
        engine.output?(.sendOnset(epoch: 1, utterance: 2))
        engine.output?(.sendGoal(text: "warmer", source: .speech, utterance: 2, epoch: 1))
        engine.output?(.sendStop)
        #expect(sent.count == 2 && stopped == 1)
        v.end()
        #expect(engine.stops == 1 && !v.running)
        engine.output?(.sendOnset(epoch: 1, utterance: 3))
        #expect(sent.count == 2) // nothing after the session ends
    }

    @Test func failedOrMissingEngineNeverFallsBackToAnotherRoute() {
        let engine = FakeEngine(); engine.fail = true
        let v = VoiceCoordinator(engine: engine, send: { _ in }, steer: { _ in }, stopSession: {})
        #expect(!v.begin(.cloud) && !v.running && v.mode == .off)
        let none = VoiceCoordinator(engine: nil, send: { _ in }, steer: { _ in }, stopSession: {})
        #expect(!none.begin(.local))
    }
}
