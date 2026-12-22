import Foundation
import Testing
@testable import ApexDriverApp

/// Decodes the host's own transcript (docs/apexdriver/fixtures/c3-host-lines.jsonl, which the Rust test
/// `apex_driver::tests::live::c3_transcript_matches_the_committed_fixture_the_app_decodes` asserts is exactly
/// what the host sends). A wire change on either side fails one of the two tests.
@Suite struct C3TranscriptTests {
    private static func lines() throws -> [Data] {
        // …/apex-driver/Tests/ApexDriverAppTests/C3TranscriptTests.swift → the repo root is four levels up.
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { root.deleteLastPathComponent() }
        let text = try String(contentsOf: root.appendingPathComponent("docs/apexdriver/fixtures/c3-host-lines.jsonl"), encoding: .utf8)
        return text.split(separator: "\n").map { Data($0.utf8) }
    }

    @Test func everyHostEventDecodesAndEveryReplyIsAKnownState() throws {
        let all = try Self.lines()
        #expect(all.count >= 20)
        var events = 0, replies = 0
        for line in all {
            let object = try #require(try JSONSerialization.jsonObject(with: line) as? [String: Any])
            if object["event"] != nil {
                events += 1
                guard case .event = RuntimeEvent.classify(line) else {
                    Issue.record("event not decoded: \(String(decoding: line, as: UTF8.self))"); continue
                }
            } else {
                replies += 1
                #expect(RuntimeEvent.classify(line) == .reply)
                let reply = try JSONDecoder().decode(RuntimeSession.Reply.self, from: line)
                #expect(reply.version == 1)
            }
        }
        #expect(events >= 12 && replies >= 10)
    }

    @Test func onlyManuallyApprovedProgressRequestsAPanelEcho() throws {
        var messages = [ShelfMessage]()
        for line in try Self.lines() {
            guard case .event(.shelf(let message)) = RuntimeEvent.classify(line),
                  message.progress != nil else { continue }
            messages.append(message)
        }
        #expect(messages.count == 2)
        #expect(messages.allSatisfy { $0.progress == .working && $0.words == "Switching tabs" })
        #expect(messages.compactMap { $0.panelID } == [String(repeating: "b", count: 32)])
    }

    /// By Feel: the host's own line for an `inspect` of a slider (a real transcript line, not a hand-written one)
    /// decodes to a draggable word carrying the helper's reading, followed by plain words.
    @Test func theHostsInspectLineDecodesToAnAdjustableWord() throws {
        var found: ShelfMessage?
        for line in try Self.lines() {
            guard case .event(.shelf(let message)) = RuntimeEvent.classify(line), !message.dials.isEmpty else { continue }
            found = message
        }
        let message = try #require(found, "the fixture has no shelf line with an adjust span")
        #expect(message.kind == .status && message.cue == nil)
        #expect(message.isValid && !message.hasCodeyText)
        #expect(message.spans == [.adjustable(id: "1:e3", text: "Warmth"), .text(" · drag to adjust")])
        let dial = try #require(message.dials["1:e3"])
        #expect(dial == DialState(ref: "e3", view: 1, value: 0.4, min: 0, max: 1))
        // The view-model drags it: from the helper's value, one word-width moves the full range.
        let gesture = DialGesture(state: dial, wordWidth: 100)
        #expect(gesture.value(forTranslation: 10) == 0.5)
        #expect(DialGesture.fraction(dial.value, in: dial) == 0.4)
        #expect(message.words == "Warmth · drag to adjust")
    }

    @Test func everyShelfSentenceFromTheHostIsPlainCopy() throws {
        for line in try Self.lines() {
            guard case .event(let event) = RuntimeEvent.classify(line) else { continue }
            switch event {
            case .shelf(let message), .confirm(_, let message):
                #expect(message.isValid && !message.hasCodeyText, "\(message.words)")
            default: break
            }
        }
    }
}

/// The other direction: what the app sends. `c3-app-lines.jsonl` is asserted here against the real
/// `RuntimeSession` encoder, and the Rust host test `app_lines_are_accepted_by_the_host_state_machine`
/// feeds the same lines to the host's parser and state machine.
@Suite struct C3AppLinesTests {
    private static let sid = String(repeating: "a", count: 64)

    private static func fixtureLines() throws -> [String] {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { root.deleteLastPathComponent() }
        let text = try String(contentsOf: root.appendingPathComponent("docs/apexdriver/fixtures/c3-app-lines.jsonl"), encoding: .utf8)
        return text.split(separator: "\n").map(String.init)
    }

    private static func canonical(_ line: Data) throws -> String {
        let object = try JSONSerialization.jsonObject(with: line)
        return String(decoding: try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]), as: UTF8.self)
    }

    private static func pair() throws -> (client: RuntimeSocket, server: RuntimeSocket) {
        var ends = [Int32](repeating: -1, count: 2)
        guard socketpair(AF_UNIX, SOCK_STREAM, 0, &ends) == 0 else { throw InstalledRuntime.Failure.unavailable }
        return (try RuntimeSocket(taking: ends[0]), try RuntimeSocket(taking: ends[1]))
    }

    @Test func theSessionEncoderProducesExactlyTheCommittedLines() async throws {
        let daemon = try Self.pair(), helper = try Self.pair()
        let session = RuntimeSession(connections: .init(service: { daemon.client }, activate: {}, helper: { helper.client }),
                                     onEvent: { _, _ in }, onLoss: {})
        session.setConsentOptions(.init(profile: "profile-1", voice: .local))
        let commands: [(RuntimeSession.Command, String)] = [
            (.reserve, "reserved"), (.consent, "ready"),
            (.goal("press the blue adapter", source: .typed, utterance: nil, epoch: nil), "ready"),
            (.goal("warmer please", source: .speech, utterance: 3, epoch: 2), "ready"),
            (.onset(epoch: 2, utterance: 4), "ready"), (.continueDriving, "ready"),
            (.dial(ref: "e3", view: 21, op: .begin, value: nil), "ready"),
            (.dial(ref: "e3", view: 21, op: .set, value: 0.5), "ready"),
            (.dial(ref: "e3", view: 21, op: .end, value: nil), "ready"),
            (.islandRects([[10, 20, 300, 40]]), "ready"),
            (.pause, "paused"), (.resume, "ready"), (.mute, "ready"), (.unmute, "ready"), (.text("hello"), "ready"),
            (.voiceToken(.openai), "ready"),
            (.islandRects([[25, 0, 400, 28]], panelID: String(repeating: "b", count: 32)), "ready"),
        ]
        let sid = Self.sid
        let peer = Task.detached { () -> [String] in
            var seen: [String] = []
            for (_, state) in commands {
                let line = try daemon.server.nextLine(timeout: .seconds(15))
                seen.append(try Self.canonical(line))
                let request = try #require(try JSONSerialization.jsonObject(with: line) as? [String: Any])
                let echo = (request["seq"] as? Int).map { #","seq":\#($0)"# } ?? ""
                try daemon.server.sendLine(Data(#"{"version":1,"state":"\#(state)","session":"\#(sid)"\#(echo)}"#.utf8) + [10])
            }
            return seen
        }
        for (command, _) in commands { try await session.perform(command) }
        var seen = try await peer.value
        session.stop()

        // Settings-opening ops (own connection, no session, no seq).
        let settings = try Self.pair()
        let caps = Task.detached { () -> String in
            let line = try settings.server.nextLine(timeout: .seconds(15))
            try settings.server.sendLine(Data(#"{"version":1,"state":"enabled"}"#.utf8) + [10])
            return try Self.canonical(line)
        }
        try await RuntimeSession.setCapability("decide", on: true, connections: .init(service: { settings.client }, activate: {}, helper: { helper.client }))
        seen.append(try await caps.value)
        let profiles = try Self.pair()
        let listed = Task.detached { () -> String in
            let line = try profiles.server.nextLine(timeout: .seconds(15))
            try profiles.server.sendLine(Data(#"{"version":1,"state":"profiles","profiles":[]}"#.utf8) + [10])
            return try Self.canonical(line)
        }
        _ = try await RuntimeSession.profiles(connections: .init(service: { profiles.client }, activate: {}, helper: { helper.client }))
        seen.append(try await listed.value)

        let expected = try Self.fixtureLines().map { try Self.canonical(Data($0.utf8)) }
        #expect(seen == expected)
    }
}
