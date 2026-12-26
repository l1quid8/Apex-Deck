import Darwin
import Foundation
import SwiftUI
import os
import Testing
@testable import ApexDriverApp

private let nonce = String(repeating: "a", count: 64)
private typealias Failure = InstalledRuntime.Failure

private struct Pair: Sendable {
    let client: RuntimeSocket
    let server: RuntimeSocket

    init() throws {
        var ends = [Int32](repeating: -1, count: 2)
        guard socketpair(AF_UNIX, SOCK_STREAM, 0, &ends) == 0 else { throw Failure.unavailable }
        client = try RuntimeSocket(taking: ends[0])
        server = try RuntimeSocket(taking: ends[1])
    }

    func answer(_ state: String, session: String = nonce, version: Int = 1, extra: [String: Any] = [:]) throws {
        var object: [String: Any] = ["version": version, "state": state, "session": session]
        for (key, value) in extra { object[key] = value }
        let reply = try JSONSerialization.data(withJSONObject: object)
        try server.sendLine(reply + [10])
    }

    func request() throws -> [String: Any] {
        let data = try server.reply(timeout: .seconds(15))
        return try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
    }
}

private struct Fixture: Sendable {
    let daemon: Pair
    let helper: Pair
    let client: RuntimeSession
    let loss = DispatchSemaphore(value: 0)

    init(hint: @escaping @Sendable () -> TargetMemory.Snapshot? = { nil }) throws {
        let daemon = try Pair(), helper = try Pair(), lost = loss
        self.daemon = daemon
        self.helper = helper
        client = RuntimeSession(connections: .init(
            service: { daemon.client }, activate: { Issue.record("unexpected launch") }, helper: { helper.client }
        ), targetHint: hint, onLoss: { lost.signal() })
    }

    func waitForLoss(timeout: DispatchTime = .now() + 1) async -> Bool {
        await withCheckedContinuation { continuation in
            DispatchQueue.global().async { continuation.resume(returning: loss.wait(timeout: timeout) == .success) }
        }
    }

    func step(_ command: RuntimeSession.Command, _ op: String, _ state: String, seq: Int? = nil,
              session: String = nonce, version: Int = 1) async throws {
        let peer = Task.detached {
            let message = try daemon.request()
            #expect(message["version"] as? Int == 1)
            #expect(message["op"] as? String == op)
            #expect(message["seq"] as? Int == seq)
            #expect(message["session"] as? String == (seq == nil ? nil : nonce))
            if case .text(let value) = command { #expect(message["text"] as? String == value) }
            else { #expect(message["text"] == nil) }
            try daemon.answer(state, session: session, version: version)
        }
        try await client.perform(command)
        try await peer.value
    }
}

struct RuntimeSessionTests {
    /// Every goal carries the app the person was in at Option+Space, read fresh at send time, so a
    /// second goal after a new Option+Space targets the new app. No hint means no fields at all.
    @Test func goalsCarryTheCurrentAppHintAndNothingElseDoes() async throws {
        let box = OSAllocatedUnfairLock<TargetMemory.Snapshot?>(initialState: nil)
        let f = try Fixture(hint: { box.withLock { $0 } })
        try await f.step(.reserve, "reserve", "reserved")
        try await f.step(.consent, "consent", "ready", seq: 1)
        func goal(_ seq: Int) async throws -> [String: Any] {
            let peer = Task.detached { () -> Data in
                let data = try f.daemon.server.reply(timeout: .seconds(15))
                try f.daemon.answer("ready")
                return data
            }
            try await f.client.perform(.goal("press it", source: .typed, utterance: nil, epoch: nil))
            return try #require(try JSONSerialization.jsonObject(with: try await peer.value) as? [String: Any])
        }
        let none = try await goal(2)
        #expect(none["app_pid"] == nil && none["app_bundle"] == nil && none["app_window"] == nil)
        box.withLock { $0 = .init(pid: 412, bundle: "com.apple.systempreferences", window: 77) }
        let first = try await goal(3)
        #expect(first["app_pid"] as? Int == 412)
        #expect(first["app_bundle"] as? String == "com.apple.systempreferences")
        #expect(first["app_window"] as? Int == 77)
        box.withLock { $0 = .init(pid: 9, bundle: "com.apple.Safari", window: nil) }
        let second = try await goal(4)
        #expect(second["app_pid"] as? Int == 9 && second["app_bundle"] as? String == "com.apple.Safari")
        #expect(second["app_window"] == nil)
        f.client.stop()
    }

    @Test func rememberedAppIsTheFrontOneNeverTheDriverItself() {
        let rows = [TargetMemory.WindowRow(pid: 7, number: 300, layer: 25), .init(pid: 7, number: 301, layer: 0), .init(pid: 8, number: 302, layer: 0)]
        let ok = TargetMemory.snapshot(frontPID: 7, bundle: "com.apple.Safari", ownPID: 1, rows: rows)
        #expect(ok == TargetMemory.Snapshot(pid: 7, bundle: "com.apple.Safari", window: 301))
        #expect(TargetMemory.snapshot(frontPID: 1, bundle: "dev.apexdeck.driver", ownPID: 1, rows: rows) == nil)
        #expect(TargetMemory.snapshot(frontPID: 7, bundle: "dev.apexdeck.driver", ownPID: 1, rows: rows) == nil)
        #expect(TargetMemory.snapshot(frontPID: 7, bundle: nil, ownPID: 1, rows: rows) == nil)
        // System Settings and Finder are apps like any other. A front app with no window still counts.
        #expect(TargetMemory.snapshot(frontPID: 9, bundle: "com.apple.systempreferences", ownPID: 1, rows: rows)?.window == nil)
        #expect(TargetMemory.snapshot(frontPID: 9, bundle: "com.apple.finder", ownPID: 1, rows: rows)?.bundle == "com.apple.finder")
    }

    @Test func helperAlreadyClosedAtReserveDoesNotPublishAnIdleLoss() async throws {
        let f = try Fixture()
        f.helper.server.interrupt()
        await #expect(throws: Failure.disconnected) { try await f.step(.reserve, "reserve", "reserved") }
        #expect(await !f.waitForLoss(timeout: .now() + 0.05))
    }

    @Test func stopDuringInitialLookupSkipsActivation() async throws {
        let (started, signal) = AsyncStream<Void>.makeStream()
        let release = DispatchSemaphore(value: 0)
        let client = RuntimeSession(connections: .init(
            service: {
                signal.yield(())
                guard release.wait(timeout: .now() + 2) == .success else { throw Failure.disconnected }
                throw Failure.unavailable
            },
            activate: { Issue.record("activated after Stop") },
            helper: { Issue.record("connected after Stop"); throw Failure.unavailable }
        ), onLoss: { Issue.record("reported a deliberate Stop as runtime loss") })
        let attempt = Task { try await client.perform(.reserve) }
        var iterator = started.makeAsyncIterator()
        _ = await iterator.next()
        client.stop()
        release.signal()
        await #expect(throws: Failure.cancelled) { try await attempt.value }
    }

    @Test func coldStartRetriesOnlyBeforeReservation() async throws {
        let started = OSAllocatedUnfairLock(initialState: false)
        let daemon = try Pair(), helper = try Pair()
        let client = RuntimeSession(connections: .init(
            service: {
                guard started.withLock({ $0 }) else { throw Failure.unavailable }
                return daemon.client
            }, activate: {
                started.withLock { value in
                    #expect(!value)
                    value = true
                }
            }, helper: { helper.client }
        ), onLoss: {})
        let responder = Task.detached {
            let request = try daemon.request()
            #expect(Set(request.keys) == ["op", "version"])
            try daemon.answer("reserved")
        }
        try await client.perform(.reserve)
        try await responder.value
        daemon.server.interrupt()
        await #expect(throws: (any Error).self) { try await client.perform(.consent) }
        await #expect(throws: Failure.cancelled) { try await client.perform(.reserve) }
    }

    @Test func refusesConsentWithoutVerifiedStopChannel() async throws {
        let daemon = try Pair()
        let client = RuntimeSession(connections: .init(
            service: { daemon.client }, activate: { Issue.record("unexpected launch") },
            helper: { throw Failure.untrusted }
        ), onLoss: {})
        let responder = Task.detached {
            _ = try daemon.request()
            try daemon.answer("reserved")
        }
        await #expect(throws: Failure.untrusted) { try await client.perform(.reserve) }
        try await responder.value
        await #expect(throws: Failure.cancelled) { try await client.perform(.consent) }
        #expect(throws: Failure.disconnected) { try daemon.server.reply(timeout: .milliseconds(100)) }
    }

    @Test func rejectsOversizedAndTrailingFrames() throws {
        for line in [Data(repeating: 65, count: 4096) + [10], Data("{}\n{}\n".utf8)] {
            let pair = try Pair()
            try pair.server.sendLine(line)
            #expect(throws: Failure.invalidReply) { try pair.client.reply(timeout: .seconds(1)) }
        }
    }

    @Test func oneOwnerWithOrderedCommands() async throws {
        let f = try Fixture()
        try await f.step(.reserve, "reserve", "reserved")
        try await f.step(.consent, "consent", "ready", seq: 1)
        try await f.step(.pause, "pause", "paused", seq: 2)
        try await f.step(.resume, "resume", "ready", seq: 3)
        try await f.step(.mute, "mute", "ready", seq: 4)
        try await f.step(.text("A little warmer"), "text", "ready", seq: 5)
        try await f.step(.unmute, "unmute", "ready", seq: 6)
        f.client.stop()
        f.client.stop()
        let stop = try f.helper.request()
        #expect(stop["method"] as? String == "driver/stop")
        #expect((stop["params"] as? [String: Any])?["session"] as? String == nonce)
        #expect(!f.helper.server.hasPendingInput())
        await #expect(throws: Failure.cancelled) { try await f.client.perform(.reserve) }
    }

    @Test func stopBypassesBlockedDaemon() async throws {
        let f = try Fixture()
        try await f.step(.reserve, "reserve", "reserved")
        let pending = Task { try await f.client.perform(.consent) }
        let read = Task.detached { try f.daemon.request()["op"] as? String }
        let op = try await read.value
        #expect(op == "consent")
        f.client.stop()
        let stop = try f.helper.server.reply(timeout: .milliseconds(250))
        #expect(String(decoding: stop, as: UTF8.self).contains("driver"))
        await #expect(throws: (any Error).self) { try await pending.value }
    }

    @Test func invalidPanelGeometryNeverConsumesASequenceNumber() async throws {
        let f = try Fixture()
        defer { f.client.stop() }
        try await f.step(.reserve, "reserve", "reserved")
        try await f.step(.consent, "consent", "ready", seq: 1)
        let panel = String(repeating: "a", count: 32)
        let invalid: [RuntimeSession.Command] = [
            .islandRects([[5, 8, 0, 28]]), .islandRects([[5, 8, 200, 0]]),
            .islandRects([[0, 0, 1, 2], [1, 2, -1, 3]]),
            .islandRects([], panelID: panel), .islandRects([[0, 0, 4, 0]], panelID: panel)
        ]
        for command in invalid {
            await #expect(throws: Failure.invalidInput) { try await f.client.perform(command) }
            #expect(!f.daemon.server.hasPendingInput())
            #expect(!f.helper.server.hasPendingInput())
        }
        try await f.step(.islandRects([]), "island_rects", "ready", seq: 2)
        try await f.step(.islandRects([[-10, -8, 1, 1]], panelID: panel), "island_rects", "ready", seq: 3)
    }

    @Test func queuedPanelAcknowledgementBehindPauseIsSupersededWithoutEndingSession() async throws {
        let f = try Fixture()
        defer { f.client.stop() }
        try await f.step(.reserve, "reserve", "reserved")
        try await f.step(.consent, "consent", "ready", seq:1)
        let paused = Task { try await f.client.perform(.pause) }
        let op = try await Task.detached { try f.daemon.request()["op"] as? String }.value
        #expect(op == "pause")
        let echo = Task {
            try await f.client.perform(.islandRects([[10,0,416,28]],panelID:String(repeating:"a",count:32)))
        }
        try f.daemon.answer("paused")
        try await paused.value
        try await echo.value
        #expect(!f.daemon.server.hasPendingInput())
        try await f.step(.resume,"resume","ready",seq:3)
    }

    @Test func helperLossInterruptsBlockedDaemonReply() async throws {
        let f = try Fixture()
        try await f.step(.reserve, "reserve", "reserved")
        try await f.step(.consent, "consent", "ready", seq: 1)
        let pending = Task { try await f.client.perform(.pause) }
        let op = try await Task.detached { try f.daemon.request()["op"] as? String }.value
        #expect(op == "pause")
        f.helper.server.interrupt()
        // The loss callback must beat the two-second daemon reply timeout.
        #expect(await f.waitForLoss())
        #expect(f.daemon.server.hasPendingInput())
        await #expect(throws: (any Error).self) { try await pending.value }
        await #expect(throws: Failure.cancelled) { try await f.client.perform(.resume) }
    }

    @Test(arguments: [true, false]) func idleDisconnectRevokes(daemon: Bool) async throws {
        let f = try Fixture()
        try await f.step(.reserve, "reserve", "reserved")
        (daemon ? f.daemon : f.helper).server.interrupt()
        #expect(await f.waitForLoss())
        await #expect(throws: Failure.cancelled) { try await f.client.perform(.consent) }
    }

    @Test func noTextBeforeConsentOrAfterExpiry() async throws {
        let f = try Fixture()
        try await f.step(.reserve, "reserve", "reserved")
        await #expect(throws: Failure.cancelled) { try await f.client.perform(.text("test")) }
        let g = try Fixture()
        try await g.step(.reserve, "reserve", "reserved")
        await #expect(throws: Failure.invalidReply) {
            try await g.step(.consent, "consent", "ready", seq: 1, session: String(repeating: "c", count: 64))
        }
        await #expect(throws: Failure.cancelled) { try await g.client.perform(.text("test")) }
    }

    @Test func rejectedReservations() async throws {
        let a = try Fixture(), b = try Fixture(), c = try Fixture()
        await #expect(throws: Failure.busy) { try await a.step(.reserve, "reserve", "busy") }
        await #expect(throws: Failure.invalidReply) { try await b.step(.reserve, "reserve", "reserved", session: "thread") }
        await #expect(throws: Failure.invalidReply) { try await c.step(.reserve, "reserve", "reserved", version: 2) }
    }

    @Test func sizeLimitIsInBytes() async throws {
        let f = try Fixture()
        try await f.step(.reserve, "reserve", "reserved")
        try await f.step(.consent, "consent", "ready", seq: 1)
        try await f.step(.text(String(repeating: "é", count: 512)), "text", "ready", seq: 2)
        for value in ["", "   \t\n", String(repeating: "é", count: 513)] {
            await #expect(throws: Failure.invalidInput) { try await f.client.perform(.text(value)) }
            #expect(!f.daemon.server.hasPendingInput())
            #expect(!f.helper.server.hasPendingInput())
            #expect(await f.waitForLoss(timeout: .now()) == false)
        }
        try await f.step(.text("A little warmer"), "text", "ready", seq: 3)
    }

    @Test(arguments: ["busy", "unavailable", "unexpected"])
    func commandErrorRevokesWithoutMaskingReason(reply: String) async throws {
        let f = try Fixture()
        try await f.step(.reserve, "reserve", "reserved")
        let reason: Failure = reply == "busy" ? .busy : reply == "unavailable" ? .unavailable : .invalidReply
        await #expect(throws: reason) {
            try await f.step(.consent, "consent", reply, seq: 1)
        }
        #expect(try f.helper.request()["method"] as? String == "driver/stop")
        #expect(await !f.waitForLoss(timeout: .now()))
        await #expect(throws: Failure.cancelled) { try await f.client.perform(.consent) }
    }

    @Test func endedReplyRevokesOnce() async throws {
        let f = try Fixture()
        try await f.step(.reserve, "reserve", "reserved")
        await #expect(throws: Failure.disconnected) {
            try await f.step(.consent, "consent", "ended", seq: 1)
        }
        #expect(await f.waitForLoss())
        f.client.stop()
        #expect(await f.waitForLoss(timeout: .now()) == false)
        await #expect(throws: Failure.cancelled) { try await f.client.perform(.consent) }
    }

    @Test func activationDistinguishesMissingFromUnsafeInstall() throws {
        let fm = FileManager.default
        let path = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        #expect(throws: Failure.unavailable) { try InstalledRuntime.checkLocation(path.path, activating: true) }
        #expect(throws: Failure.untrusted) { try InstalledRuntime.checkLocation(path.path) }
        try fm.createSymbolicLink(atPath: path.path, withDestinationPath: "/bin/launchctl")
        defer { try? fm.removeItem(at: path) }
        #expect(throws: Failure.untrusted) { try InstalledRuntime.checkLocation(path.path, activating: true) }
    }

    @Test func activationChecksExitAndSpawnFailures() throws {
        func job(_ path: String) -> Process {
            let process = Process()
            process.executableURL = URL(fileURLWithPath: path)
            return process
        }
        try InstalledRuntime.runActivation(job("/usr/bin/true"))
        #expect(throws: Failure.unavailable) { try InstalledRuntime.runActivation(job("/usr/bin/false")) }
        #expect(throws: Failure.unavailable) { try InstalledRuntime.runActivation(job("/missing-activation-job")) }
    }

    @Test func failedActivationDoesNotRetryService() async throws {
        let attempts = OSAllocatedUnfairLock(initialState: 0)
        let client = RuntimeSession(connections: .init(
            service: {
                attempts.withLock { $0 += 1 }
                throw Failure.unavailable
            }, activate: { throw Failure.unavailable },
            helper: { Issue.record("unexpected helper connection"); throw Failure.unavailable }
        ), onLoss: { Issue.record("no reservation to lose") })
        await #expect(throws: Failure.unavailable) { try await client.perform(.reserve) }
        #expect(attempts.withLock { $0 } == 1)
    }

    @Test func noLaunchForUntrustedPeer() async throws {
        let client = RuntimeSession(connections: .init(
            service: { throw Failure.untrusted }, activate: { Issue.record("restarted") },
            helper: { Issue.record("connected"); throw Failure.unavailable }
        ), onLoss: {})
        await #expect(throws: Failure.untrusted) { try await client.perform(.reserve) }
    }

    @Test func wrongSignedPeer() throws {
        let pair = try Pair()
        for peer in [InstalledRuntime.Peer.service, .helper] {
            #expect(throws: Failure.untrusted) { try InstalledRuntime.verify(pair.client.fd, as: peer) }
        }
    }

    @Test func selectsOnlyExistingStoresWithoutFollowingMarkerLinks() throws {
        let fm = FileManager.default
        let home = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let desktop = home.appendingPathComponent("Library/Application Support/dev.apexdeck.app")
        try fm.createDirectory(at: desktop, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: home) }
        let marker = desktop.appendingPathComponent("shared-store-v1.json")
        #expect(try InstalledRuntime.serviceSocket(home: home) == desktop.appendingPathComponent("driver.sock"))
        #expect(!fm.fileExists(atPath: marker.path))
        let fixture = Data(#"{"version":1,"store":"legacy-cli"}"#.utf8)
        try fixture.write(to: marker)
        #expect(throws: Failure.unavailable) { try InstalledRuntime.serviceSocket(home: home) }
        try fm.createDirectory(at: home.appendingPathComponent(".apex"), withIntermediateDirectories: true)
        #expect(try InstalledRuntime.serviceSocket(home: home) == home.appendingPathComponent(".apex/driver.sock"))
        let source = home.appendingPathComponent("other")
        try fm.moveItem(at: marker, to: source)
        try fm.createSymbolicLink(at: marker, withDestinationURL: source)
        #expect(throws: Failure.unavailable) { try InstalledRuntime.serviceSocket(home: home) }
    }
}

/// Exercise the shell through the wire protocol, including asynchronous loss
/// while no button is pressed. Nothing here connects to the installed runtime.
@MainActor
struct IslandControllerTests {
    private func waitUntil(_ ready: () -> Bool) async throws {
        let end = ContinuousClock.now + .seconds(15)
        while !ready() {
            guard ContinuousClock.now < end else { throw Failure.disconnected }
            try await Task.sleep(for: .milliseconds(2))
        }
    }

    private func reserve(defaults: UserDefaults = .standard,
                         settings: RuntimeSession.Capabilities = .init()) async throws -> (IslandController, Pair, Pair) {
        let daemon = try Pair(), helper = try Pair()
        let ui = IslandController(connections: .init(service: { daemon.client }, activate: {
            Issue.record("unexpected launch")
        }, helper: { helper.client }), defaults: defaults)
        ui.readSettings = {
            if defaults.string(forKey: "driverVoice") == "live" {
                return ([.init(id: "live-test", name: "Planner", level: "supervised")], settings)
            }
            return ([], settings)
        }
        var prompts = 0
        ui.onNeedsConsent = { prompts += 1 }
        ui.reveal()
        ui.reveal()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "reserve")
        #expect(prompts == 0)
        try daemon.answer("reserved")
        try await waitUntil { ui.model.phase == .consent }
        #expect(prompts == 1)
        #expect(!ui.isLive)
        #expect(!daemon.server.hasPendingInput())
        return (ui, daemon, helper)
    }

    @Test func disabledPreviewCannotReserveOrOpenConsent() async throws {
        let daemon = try Pair()
        let ui = IslandController(connections: .init(service: { daemon.client },
            activate: { Issue.record("unexpected activation") },
            helper: { Issue.record("unexpected helper"); throw Failure.unavailable }))
        ui.onNeedsConsent = { Issue.record("unexpected consent") }
        ui.reveal()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "reserve")
        try daemon.server.sendLine(Data(#"{"version":1,"state":"disabled"}"#.utf8) + [10])
        try await waitUntil { ui.previewDisabled }
        #expect(!ui.isLive && ui.shelf?.words.contains("Turn on Preview") == true)
    }

    @Test(arguments: RuntimeSession.Setting.allCases)
    func nativeSettingHasNoSessionOrAuthorityPayload(_ action: RuntimeSession.Setting) async throws {
        let daemon = try Pair()
        let ui = IslandController(connections: .init(service: { daemon.client },
            activate: { Issue.record("unexpected activation") },
            helper: { Issue.record("unexpected helper"); throw Failure.unavailable }))
        ui.changeSetting(action)
        ui.reveal()
        try await waitUntil { daemon.server.hasPendingInput() }
        let request = try daemon.request()
        #expect(request.count == 2)
        #expect(request["op"] as? String == action.rawValue)
        #expect(request["version"] as? Int == 1)
        let state = action == .enable ? "enabled" : "disabled"
        try daemon.server.sendLine(JSONSerialization.data(withJSONObject: ["version": 1, "state": state] as [String: Any]) + [10])
        try await waitUntil { ui.setting == nil }
        #expect(ui.previewDisabled == (action != .enable))
        #expect(ui.shelf?.kind == .status && !ui.isLive)
    }

    @Test func emergencyStopsLocallyBeforeWaitingForSettingsAndWarnsIfNotSaved() async throws {
        let daemon = try Pair(), helper = try Pair(), settings = try Pair()
        let next = OSAllocatedUnfairLock(initialState: false)
        let ui = IslandController(connections: .init(service: {
            next.withLock { $0 ? settings.client : daemon.client }
        }, activate: { Issue.record("unexpected activation") }, helper: { helper.client }))
        ui.reveal()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request()
        try daemon.answer("reserved")
        try await waitUntil { ui.model.phase == .consent }
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request()
        next.withLock { $0 = true }
        ui.changeSetting(.emergency)
        #expect(helper.server.hasPendingInput())
        #expect(try helper.request()["method"] as? String == "driver/stop")
        #expect(!ui.model.isVisible)
        try await waitUntil { settings.server.hasPendingInput() }
        #expect(try settings.request()["op"] as? String == "emergency")
        try settings.server.sendLine(Data(#"{"version":1,"state":"save_failed"}"#.utf8) + [10])
        try await waitUntil { ui.setting == nil }
        #expect(ui.previewDisabled && ui.retryDisable && ui.shelf?.kind == .warn)
        #expect(ui.shelf?.words.contains("restarting") == true)
    }

    @Test func declineReleasesBeforeReturning() async throws {
        let (ui, daemon, helper) = try await reserve()
        ui.consentDeclined()
        #expect(!ui.model.isVisible)
        #expect(helper.server.hasPendingInput())
        #expect(try helper.request()["method"] as? String == "driver/stop")
        #expect(daemon.server.hasPendingInput())
    }

    @Test func lossDuringConsentCannotBeAcceptedLater() async throws {
        let (ui, daemon, helper) = try await reserve()
        helper.server.interrupt()
        try await waitUntil { ui.model.phase == .ended }
        ui.consentGiven()
        #expect(!ui.isLive)
        #expect(ui.shelf?.kind == .warn)
        #expect(throws: Failure.disconnected) { try daemon.server.reply(timeout: .milliseconds(100)) }
    }

    @Test func refusedConsentKeepsTheRecoveryMessage() async throws {
        let (ui, daemon, helper) = try await reserve()
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "consent")
        try daemon.answer("busy")
        try await waitUntil { ui.model.phase == .ended }
        #expect(try helper.request()["method"] as? String == "driver/stop")
        #expect(ui.shelf?.words.contains("busy") == true)
    }

    @Test func stopInterruptsPendingConsent() async throws {
        let (ui, daemon, helper) = try await reserve()
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "consent")
        #expect(!ui.isLive)
        ui.stop()
        #expect(helper.server.hasPendingInput())
        #expect(try helper.request()["method"] as? String == "driver/stop")
        await Task.yield()
        #expect(!ui.model.isVisible)
    }

    /// Negron (review 2): the host ends a goal with `phase: ready` and then its sentence. Replayed in that
    /// order, the final sentence and a By Feel word must both survive, and the word must outlast the
    /// 3 s auto-hide that plain status sentences get (hiding it mid-drag would revert the drag).
    @Test func theHostsEndOfGoalOrderKeepsTheSentenceAndTheDraggableWord() async throws {
        let (ui, daemon, _) = try await reserve()
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "consent")
        try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }

        ui.handle(.phase(.thinking))
        ui.handle(.phase(.ready))
        ui.handle(.shelf(ShelfMessage(.status, "All done")))
        #expect(ui.model.phase == .ready && ui.shelf?.words == "All done")

        let dial = DialState(ref: "e3", view: 1, value: 0.4, min: 0, max: 1)
        let word = ShelfMessage(.status, [.adjustable(id: "1:e3", text: "Warmth"), .text(" · drag to adjust")],
                                dials: ["1:e3": dial])
        ui.handle(.phase(.thinking))
        ui.handle(.phase(.ready))
        ui.handle(.shelf(word))
        #expect(ui.shelf == word)
        try await Task.sleep(for: .milliseconds(3400))
        #expect(ui.shelf == word, "a draggable word must not auto-hide")
    }

    @Test func refusedDialRetiresTheWordWithoutEndingTheSession() async throws {
        let (ui, daemon, _) = try await reserve()
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request()
        try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }
        let dial = DialState(ref: "e3", view: 1, value: 24, min: 8, max: 72)
        ui.handle(.shelf(ShelfMessage(.status, [.adjustable(id: "1:e3", text: "Size")],
                                      dials: ["1:e3": dial])))
        ui.dial(.end, for: dial)
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["dial_op"] as? String == "end")
        try daemon.answer("ready", extra: ["refused": "not_allowed"])
        try await waitUntil { ui.shelf?.kind == .warn }
        #expect(ui.shelf?.dials.isEmpty == true)
        #expect(ui.isLive && ui.model.phase == .ready)
        ui.togglePause()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "pause")
        try daemon.answer("paused")
        try await waitUntil { ui.paused }
        ui.stop()
    }

    @Test func pauseDuringApprovalSendsPauseAndResumeDoesNotReplayTheAction() async throws {
        let (ui, daemon, _) = try await reserve()
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request()
        try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }

        ui.handle(.phase(.listening))
        ui.openText()
        let command = "Type test into Note without submitting"
        ui.updateDraft(command)
        ui.submitDraft()
        try await waitUntil { daemon.server.hasPendingInput() }
        let request = try daemon.request()
        #expect(request["op"] as? String == "text" && request["text"] as? String == command)
        try daemon.answer("ready")
        let id = String(repeating: "a", count: 32)
        let cue = #"{"version":1,"event":"confirm","action_id":"\#(id)","message":{"kind":"confirm","spans":[{"text":"Type into “Note”?"}],"cue":"⌘↵ · Esc"}}"#
        try daemon.server.sendLine(Data(cue.utf8) + [10])
        try await waitUntil { !ui.busy && ui.model.pendingActionID == id }
        #expect(ui.model.pendingConfirm?.words == "Type into “Note”?")
        ui.togglePause()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "pause")
        #expect(ui.model.pendingActionID == id && !ui.paused)
        try daemon.answer("paused")
        try await waitUntil { ui.paused && !ui.busy }
        ui.handle(.confirmCleared(actionID: id, outcome: .invalidated))
        ui.handle(.phase(.paused))
        ui.handle(.phase(.listening))
        #expect(ui.paused && ui.model.pendingActionID == nil)

        ui.togglePause()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "resume")
        try daemon.answer("ready")
        try await waitUntil { ui.model.phase == .ready && !ui.busy }
        #expect(ui.shelf == nil && !daemon.server.hasPendingInput())
        ui.stop()
    }

    @Test func correctionFieldKeepsItsFrameBetweenKeyboardChunks() async throws {
        let (ui, daemon, helper) = try await reserve()
        defer { ui.stop(); _ = helper }
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request()
        try daemon.answer("ready")
        try await waitUntil { !ui.busy }
        ui.openText()

        _ = NSApplication.shared
        let row = NSHostingView(rootView: TextRow(controller: ui))
        row.frame = NSRect(x: 0, y: 0, width: 415, height: IslandLayout.shelfHeight)
        func editor(in view: NSView) -> NSTextField? {
            if let field = view as? NSTextField, field.isEditable { return field }
            for child in view.subviews {
                if let field = editor(in: child) { return field }
            }
            return nil
        }
        func fieldFrame() throws -> NSRect {
            row.layoutSubtreeIfNeeded()
            let field = try #require(editor(in: row))
            return field.convert(field.bounds, to: row)
        }
        let empty = try fieldFrame()
        #expect(!empty.isEmpty)
        // Background entry rechecks the original AX frame every 16 UTF-16 units.
        for draft in ["select Blue cabl", "select Blue cable", ""] {
            ui.updateDraft(draft)
            row.rootView = TextRow(controller: ui)
            let current = try fieldFrame()
            #expect(current == empty)
        }
        #expect(!daemon.server.hasPendingInput())
    }

    /// The real field in a window that is never shown. What is typed on must not reach the app behind, and nothing is sent.
    @Test func theFieldKeepsTheKeysWhenTheSessionEndsUnderIt() async throws {
        let screen = CGRect(x: 0, y: 0, width: 1440, height: 900)
        let layout = try #require(IslandLayout(screen: screen, visibleFrame: screen, left: nil, right: nil))
        _ = NSApplication.shared
        for leave in [#selector(NSResponder.insertNewline(_:)), #selector(NSResponder.cancelOperation(_:))] {
            let (ui, daemon, helper) = try await reserve()
            defer { ui.stop(); _ = helper }
            ui.consentGiven()
            try await waitUntil { daemon.server.hasPendingInput() }
            _ = try daemon.request()
            try daemon.answer("ready")
            try await waitUntil { !ui.busy }
            ui.openText()

            let window = NSWindow(contentRect: layout.panelFrame(shelfOpen: true), styleMask: .borderless, backing: .buffered, defer: true)
            window.isReleasedWhenClosed = false
            let island = NSHostingView(rootView: IslandView(controller: ui, layout: layout, shelfOpen: true))
            window.contentView = island
            func draw() async throws {
                island.rootView = IslandView(controller: ui, layout: layout, shelfOpen: ui.shelf != nil)
                island.layoutSubtreeIfNeeded()
                try await Task.sleep(for: .milliseconds(50))
            }
            func field(in view: NSView) -> NSTextField? {
                (view as? NSTextField).flatMap { $0.isEditable ? $0 : nil } ?? view.subviews.lazy.compactMap { field(in: $0) }.first
            }
            try await draw()
            let box = try #require(field(in: island))
            try #require(window.makeFirstResponder(box))
            let keys = try #require(window.firstResponder as? NSTextView)
            let end = NSRange(location: NSNotFound, length: 0)
            keys.insertText("tell her", replacementRange: end)
            #expect(ui.draft == "tell her")

            ui.handle(.ended(.timeout))
            try await draw()
            #expect(window.firstResponder === keys && ui.canBecomeKey)
            keys.insertText(" I'll be late", replacementRange: end)
            try await draw()
            #expect(ui.draft == "tell her I'll be late" && ui.shelf?.words == "The session timed out. Open it again.")
            keys.doCommand(by: leave)
            #expect(!ui.canBecomeKey && ui.draft == "tell her I'll be late" && ui.shelf?.kind == .warn)
            try await draw()
            #expect(field(in: island) == nil)
            #expect(throws: Failure.disconnected) { try daemon.request() }
        }
    }

    @Test func aBoxThePersonLeftDoesNotOutliveItsSession() async throws {
        for keys in [true, false] {
            let (ui, daemon, helper) = try await reserve()
            defer { ui.stop() }
            ui.consentGiven()
            try await waitUntil { daemon.server.hasPendingInput() }
            _ = try daemon.request()
            try daemon.answer("ready")
            try await waitUntil { !ui.busy }
            ui.boxHasKeys = { keys }
            ui.openText()
            ui.updateDraft("tell her")
            helper.server.interrupt()
            try await waitUntil { ui.model.phase == .ended }
            #expect(ui.canBecomeKey == keys && ui.draft == "tell her" && ui.shelf?.kind == .warn)
            guard keys else { continue }
            // Hiding the sentence would give the keyboard back in the middle of theirs.
            ui.showShortcutNote("ApexDriver will open at login.", kind: .status)
            try await Task.sleep(for: .milliseconds(3400))
            #expect(ui.canBecomeKey && ui.shelf != nil)
        }
    }

    #if DEBUG
    @Test func practiceWaitsForActivationAndCancelsDelayedKeyboard() async throws {
        let (ui, daemon, helper) = try await reserve()
        defer { ui.stop(); _ = helper }
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request()
        try daemon.answer("ready")
        try await waitUntil { !ui.busy }

        var front = false
        ui.practiceIsFront = { front }
        ui.focusPractice = {}
        ui.openText()
        #expect(!ui.canBecomeKey)
        front = true
        try await waitUntil { ui.canBecomeKey }
        ui.updateDraft("select Blue cable")
        ui.dismissText()
        front = false
        ui.openText()
        _ = ui.escapePressed()
        front = true
        try await Task.sleep(for: .milliseconds(60))
        #expect(!ui.canBecomeKey && !daemon.server.hasPendingInput())
        #expect(ui.draft == "select Blue cable")

        front = false
        ui.openText()
        try await waitUntil { ui.shelf?.kind == .warn }
        #expect(!ui.canBecomeKey && !daemon.server.hasPendingInput())
        #expect(ui.draft == "select Blue cable")

        ui.openText()
        ui.stop()
        front = true
        try await Task.sleep(for: .milliseconds(60))
        #expect(!ui.canBecomeKey && !ui.isLive)
    }

    @Test func practiceKeyboardRestoresTheFixtureOnlyOnExplicitOpen() async throws {
        let (ui, daemon, helper) = try await reserve()
        defer { ui.stop(); _ = helper }
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request()
        try daemon.answer("ready")
        try await waitUntil { !ui.busy }

        var front = false
        var activations = 0
        ui.practiceIsFront = { front }
        ui.focusPractice = { activations += 1; front = true }
        ui.openText()
        #expect(activations == 1 && ui.canBecomeKey)
        ui.updateDraft("select Blue cable")
        front = false // switching away while typing must still block submission
        ui.submitDraft()
        #expect(activations == 1 && !ui.canBecomeKey && !daemon.server.hasPendingInput())
        ui.openText()
        #expect(activations == 2 && ui.draft == "select Blue cable")
        ui.dismissText()
        ui.openText()
        #expect(activations == 2 && !daemon.server.hasPendingInput())
        ui.stop()
        front = false
        ui.openText()
        #expect(activations == 2 && !ui.canBecomeKey)
    }

    @Test func practiceNeedsFocusAndReturnReleaseBeforeSendingOnce() async throws {
        let (ui, daemon, helper) = try await reserve()
        defer { ui.stop(); _ = helper }
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request()
        try daemon.answer("ready")
        try await waitUntil { !ui.busy }

        ui.practiceIsFront = { false }
        ui.openText()
        ui.updateDraft("select Blue cable")
        ui.submitDraft()
        #expect(ui.draft == "select Blue cable" && !ui.canBecomeKey)
        #expect(ui.shelf?.kind == .warn && !daemon.server.hasPendingInput())

        ui.practiceIsFront = { true }
        var held = true
        ui.practiceReturnDown = { held }
        ui.openText()
        ui.submitDraft()
        try await Task.sleep(for: .milliseconds(75))
        #expect(ui.canBecomeKey && !daemon.server.hasPendingInput())
        ui.dismissText()
        ui.openText()
        held = false
        try await Task.sleep(for: .milliseconds(30))
        #expect(ui.canBecomeKey && !daemon.server.hasPendingInput())

        held = true
        ui.submitDraft()
        ui.updateDraft("select Blue adapter")
        held = false
        try await Task.sleep(for: .milliseconds(30))
        #expect(ui.canBecomeKey && !daemon.server.hasPendingInput())

        held = true
        ui.submitDraft()
        ui.submitDraft()
        try await Task.sleep(for: .milliseconds(30))
        #expect(!daemon.server.hasPendingInput())
        held = false
        try await waitUntil { daemon.server.hasPendingInput() }
        let request = try daemon.request()
        #expect(request["op"] as? String == "text")
        #expect(request["text"] as? String == "select Blue adapter")
        try daemon.answer("ready")
        try await waitUntil { !ui.busy }
        #expect(ui.draft.isEmpty && !daemon.server.hasPendingInput())
    }
    #endif

    @Test func typingMutePauseAndDoubleEscape() async throws {
        let (ui, daemon, helper) = try await reserve()
        func accept(_ op: String, _ state: String, seq: Int) async throws {
            try await waitUntil { daemon.server.hasPendingInput() }
            let request = try daemon.request()
            #expect(request["op"] as? String == op)
            #expect(request["seq"] as? Int == seq)
            #expect(ui.busy)
            switch op {
            case "text":
                #expect(request["text"] as? String == "A little warmer")
                #expect(!ui.canBecomeKey && ui.draft == "A little warmer")
            case "mute": #expect(!ui.muted)
            case "pause": #expect(!ui.paused)
            case "resume": #expect(ui.paused)
            default: break
            }
            try daemon.answer(state)
            try await waitUntil { !ui.busy }
        }
        ui.consentGiven()
        try await accept("consent", "ready", seq: 1)
        ui.toggleMute()
        try await accept("mute", "ready", seq: 2)
        ui.togglePause()
        ui.togglePause()
        try await accept("pause", "paused", seq: 3)
        ui.openText()
        #expect(ui.paused && !ui.canBecomeKey)
        ui.togglePause()
        try await accept("resume", "ready", seq: 4)
        ui.openText()
        ui.updateDraft("A little warmer")
        let start = ContinuousClock.now
        #expect(ui.escapePressed(at: start))
        #expect(!ui.canBecomeKey && ui.draft == "A little warmer")
        ui.openText()
        ui.submitDraft()
        #expect(!ui.canBecomeKey && ui.shelf == nil)
        try await accept("text", "ready", seq: 5)
        #expect(ui.muted && ui.draft.isEmpty)
        ui.escapePressed(at: start + .seconds(1))
        #expect(ui.isLive)
        ui.escapePressed(at: start + .milliseconds(1250))
        #expect(!ui.model.isVisible)
        #expect(try helper.request()["method"] as? String == "driver/stop")
    }

    @Test func busyAllowsExplicitRetry() async throws {
        let first = try Pair(), second = try Pair()
        let retry = OSAllocatedUnfairLock(initialState: false)
        let ui = IslandController(connections: .init(service: {
            retry.withLock { $0 ? second.client : first.client }
        }, activate: { Issue.record("unexpected launch") }, helper: { throw Failure.untrusted }))
        ui.reveal()
        try await waitUntil { first.server.hasPendingInput() }
        _ = try first.request()
        try first.answer("busy")
        try await waitUntil { ui.model.phase == .ended }
        #expect(ui.shelf?.words.contains("busy") == true)
        retry.withLock { $0 = true }
        ui.reveal()
        try await waitUntil { second.server.hasPendingInput() }
        #expect(try second.request()["op"] as? String == "reserve")
        ui.stop()
    }

    // MARK: review fixes

    private func voiceDefaults(_ mode: String) -> UserDefaults {
        let suite = "dev.apexdeck.driver.tests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite)!
        defaults.removePersistentDomain(forName: suite)
        defaults.set(mode, forKey: "driverVoice")
        return defaults
    }

    @Test(arguments: ["ok","other","unsigned","takeover","warning","wrongPhase","notPresented","lateFrame"])
    func onlyTheDisplayedFrameForThisClearedApprovalIsEchoed(_ mode: String) async throws {
        let (ui, daemon, helper) = try await reserve(defaults: voiceDefaults("off"))
        defer { ui.stop(); _ = helper }
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request()
        try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }
        let id = String(repeating:"b",count:32)
        let requested = mode == "other" ? String(repeating:"a",count:32) : id
        let rects = [[10,0,416,28]]
        ui.updateIslandRects(rects)
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "island_rects")
        try daemon.answer("ready")
        if mode != "unsigned" {
            ui.handle(.confirm(actionID:id,message:.confirm("Switch?")))
            ui.handle(.confirmCleared(actionID:id,outcome:.approved))
        }
        if mode != "wrongPhase" { ui.handle(.phase(.acting)) }
        if mode == "takeover" { ui.handle(.takeover(.keyboard)) }
        if mode == "warning" { ui.handle(.shelf(ShelfMessage(.warn,"Check the window"))) }
        guard case .event(let event) = RuntimeEvent.classify(Data(
            #"{"version":1,"event":"progress","panel_id":"\#(requested)","message":{"kind":"status","spans":[{"text":"Switching tabs"}],"cue":null}}"#.utf8))
        else { Issue.record("Missing presentation request"); return }
        ui.handle(event)
        ui.updateIslandRects(rects, presented:mode != "notPresented")
        if mode == "lateFrame" {
            ui.updateIslandRects([[10,0,416,66]])
            try await waitUntil { daemon.server.hasPendingInput() }
            #expect(try daemon.request()["panel_id"] == nil)
            try daemon.answer("ready")
        }
        if mode == "ok" {
            try await waitUntil { daemon.server.hasPendingInput() }
            let ack = try daemon.request()
            #expect(ack["op"] as? String == "island_rects")
            #expect(ack["panel_id"] as? String == id)
            #expect(ack["rects"] as? [[Int]] == rects)
            try daemon.answer("ready")
            ui.updateIslandRects(rects, presented:true)
        }
        try await Task.sleep(for:.milliseconds(30))
        #expect(!daemon.server.hasPendingInput())
    }

    /// The Host takes ⌘↵ for a step only after this, so it is said for the step on screen, whole, and again if one was lost.
    @Test(arguments: ["shown","notPresented","tooLong","cleared"])
    func aStepToApproveIsReportedOnceItIsOnScreen(_ mode: String) async throws {
        let (ui, daemon, helper) = try await reserve(defaults: voiceDefaults("off"))
        defer { ui.stop(); _ = helper }
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request()
        try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }
        let id = String(repeating: "b", count: 32), rects = [[10, 0, 416, 28]]
        ui.updateIslandRects(rects, presented: true)
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["panel_id"] == nil)
        try daemon.answer("ready")
        let words = mode == "tooLong" ? String(repeating: "x", count: ShelfMessage.maxConfirm + 1) : "Switch?"
        ui.handle(.confirm(actionID: id, message: .confirm(words)))
        if mode == "cleared" { ui.handle(.confirmCleared(actionID: id, outcome: .expired)) }
        for _ in 0..<(mode == "shown" ? 2 : 1) {
            ui.updateIslandRects(rects, presented: mode != "notPresented")
            guard mode == "shown" else { break }
            try await waitUntil { daemon.server.hasPendingInput() }
            let shown = try daemon.request()
            #expect(shown["op"] as? String == "island_rects" && shown["panel_id"] as? String == id)
            #expect(shown["rects"] as? [[Int]] == rects)
            try daemon.answer("ready")
        }
        try await Task.sleep(for: .milliseconds(30))
        #expect(!daemon.server.hasPendingInput())
        #expect(ui.model.phase == (mode == "cleared" ? .ready : .reviewing))
    }

    @Test(arguments: ["send","takeover","geometry","pause","stop","failure"])
    func typedGoalWaitsForTheActualPanelFrame(_ mode: String) async throws {
        let (ui, daemon, helper) = try await reserve(defaults: voiceDefaults("off"))
        defer { ui.stop(); _ = helper }
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request()
        try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }
        ui.openText()
        ui.updateDraft("test input")
        ui.updateIslandRects([[468,0,416,66]])
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "island_rects")
        // Dismissing typing changes the panel before the previous bounds
        // have been acknowledged. Text must not skip ahead of this update.
        ui.updateIslandRects([[468,0,416,28]])
        ui.submitDraft()
        try await Task.sleep(for: .milliseconds(20))
        try daemon.answer("ready")
        try await waitUntil { daemon.server.hasPendingInput() }
        let frame = try daemon.request()
        try #require(frame["op"] as? String == "island_rects")
        #expect(frame["rects"] as? [[Int]] == [[468,0,416,28]])
        switch mode {
        case "stop":
            ui.stop()
            #expect(!ui.isLive && !ui.busy)
            return
        case "failure":
            try daemon.answer("ended")
            try await waitUntil { !ui.isLive && !ui.busy }
            return
        case "pause": ui.togglePause()
        case "takeover": ui.handle(.takeover(.keyboard))
        case "geometry": ui.updateIslandRects([[468,0,416,66]])
        default: break
        }
        try daemon.answer("ready")
        if mode != "takeover" {
            try await waitUntil { daemon.server.hasPendingInput() }
            let next = try daemon.request()
            let expected = mode == "pause" ? "pause" : mode == "geometry" ? "island_rects" : "text"
            try #require(next["op"] as? String == expected)
            if mode == "send" { #expect(next["text"] as? String == "test input") }
            try daemon.answer(mode == "pause" ? "paused" : "ready")
        }
        try await waitUntil { !ui.busy }
        try await Task.sleep(for:.milliseconds(25))
        #expect(!daemon.server.hasPendingInput())
        if mode == "takeover" { #expect(ui.model.phase == .held) }
        if mode == "pause" { #expect(ui.paused) }
        #expect(ui.draft == (mode == "send" ? "" : "test input"))
    }

    @Test func typingDuringListeningDropsASpeechGoalWaitingBehindOnset() async throws {
        let engine = MuteEngine()
        let (ui, daemon, _) = try await reserve(defaults: voiceDefaults("local"))
        ui.voiceEngine = engine
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request(); try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }

        engine.output?(.sendOnset(epoch: 1, utterance: 1))
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "onset")
        ui.handle(.phase(.listening))
        engine.output?(.sendGoal(text: "stale", source: .speech, utterance: 1, epoch: 1))
        ui.openText()
        #expect(ui.canBecomeKey)
        ui.updateDraft("type test")
        ui.dismissText()
        #expect(ui.model.phase == .ready)
        try daemon.answer("ready")

        // A later command on the same queue must be next, even after Esc.
        ui.updateIslandRects([[0, 0, 200, 32]])
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "island_rects")
        try daemon.answer("ready")
        ui.openText()
        ui.submitDraft()
        try await waitUntil { daemon.server.hasPendingInput() }
        let typed = try daemon.request()
        #expect(typed["op"] as? String == "text" && typed["text"] as? String == "type test")
        try daemon.answer("ready")
        try await waitUntil { !ui.busy }
        ui.stop()
    }

    /// Mute closes the audio gate at once; the host hears about it afterwards.
    @Test func muteClosesTheAudioGateBeforeTheHostReplies() async throws {
        let engine = MuteEngine()
        let (ui, daemon, _) = try await reserve(defaults: voiceDefaults("local"))
        ui.voiceEngine = engine
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "consent")
        try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }
        #expect(engine.started == [.local])
        ui.handle(.phase(.listening))
        ui.toggleMute()
        // The host has not answered `mute` yet.
        #expect(engine.muted == [true])
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "mute")
        #expect(!ui.muted)
        try daemon.answer("ready")
        try await waitUntil { ui.muted }
        ui.handle(.phase(.listening))
        #expect(ui.model.canOpenText && ui.model.phase == .ready)
        ui.openText()
        #expect(ui.canBecomeKey && ui.muted)
    }

    /// Pressing Mute while another command is in flight is not dropped: the gate closes now and the
    /// host is told as soon as the earlier command is answered.
    @Test func muteDuringACommandInFlightIsDeferredNotDropped() async throws {
        let engine = MuteEngine()
        let (ui, daemon, _) = try await reserve(defaults: voiceDefaults("local"))
        ui.voiceEngine = engine
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request(); try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }
        ui.openText(); ui.updateDraft("warmer"); ui.submitDraft()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "text")
        ui.toggleMute()
        #expect(engine.muted == [true])
        try daemon.answer("ready")
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "mute")
        try daemon.answer("ready")
        try await waitUntil { ui.muted }
    }

    @Test(arguments: ["blocked", "takeover", "mute", "pause"])
    func liveInterruptUsesTheIndependentStopChannel(_ reason: String) async throws {
        let engine = MuteEngine(), defaults = voiceDefaults("live")
        defaults.set("live-test", forKey: "driverProfile")
        let caps = RuntimeSession.Capabilities(decide: true, supervised: true, voiceLocal: false, voiceCloud: true)
        let (ui, daemon, helper) = try await reserve(defaults: defaults, settings: caps)
        ui.voiceEngine = engine
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["voice"] as? String == "live")
        try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }
        #expect(engine.started == [.live])
        switch reason {
        case "blocked":
            ui.updateIslandRects([[10,0,416,28]])
            try await waitUntil { daemon.server.hasPendingInput() }
            #expect(try daemon.request()["op"] as? String == "island_rects")
            engine.output?(.sendOnset(epoch: 0, utterance: 1))
        case "takeover": ui.handle(.takeover(.keyboard))
        case "mute": ui.toggleMute()
        default: ui.togglePause()
        }
        try await waitUntil { helper.server.hasPendingInput() }
        #expect(try helper.request()["method"] as? String == "driver/stop")
        try await waitUntil { !ui.isLive }
        #expect(!ui.voice.running)
    }

    /// Speech onset while paused is accepted by the host; it must not end the session.
    @Test func speechOnsetWhilePausedKeepsTheSession() async throws {
        let engine = MuteEngine()
        let (ui, daemon, _) = try await reserve(defaults: voiceDefaults("local"))
        ui.voiceEngine = engine
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request(); try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }
        ui.togglePause()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "pause")
        try daemon.answer("paused")
        try await waitUntil { ui.paused && !ui.busy }
        engine.output?(.sendOnset(epoch: 1, utterance: 1))
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "onset")
        try daemon.answer("paused")
        try await Task.sleep(for: .milliseconds(50))
        #expect(ui.isLive && ui.paused)
    }

    /// A held task can go on by itself once the Mac is quiet, but never under a correction being written.
    @Test func openingTheTextFieldOverAHeldTaskTellsTheHost() async throws {
        let (ui, daemon, _) = try await reserve(defaults: voiceDefaults("off"))
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request(); try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }
        ui.handle(.takeover(.keyboard))
        #expect(ui.model.phase == .held)
        ui.openText()
        #expect(ui.canBecomeKey)
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "typing")
        try daemon.answer("ready")
        try await Task.sleep(for: .milliseconds(50))
        #expect(ui.isLive && ui.canBecomeKey)
    }

    /// Review finding (Negron #3): a sentence finished while paused must not reach the host (which ends
    /// the session for a paused goal). It is dropped with a hint and the session stays live and paused.
    @Test func speechGoalWhilePausedKeepsTheSession() async throws {
        let engine = MuteEngine()
        let (ui, daemon, _) = try await reserve(defaults: voiceDefaults("local"))
        ui.voiceEngine = engine
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        _ = try daemon.request(); try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }
        ui.togglePause()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "pause")
        try daemon.answer("paused")
        try await waitUntil { ui.paused && !ui.busy }
        engine.output?(.sendGoal(text: "make it warmer", source: .speech, utterance: 1, epoch: 1))
        try await Task.sleep(for: .milliseconds(80))
        #expect(!daemon.server.hasPendingInput())
        #expect(ui.isLive && ui.paused)
        #expect(ui.shelf?.words.contains("Resume") == true)
    }

    /// Review finding (Negron #2): the consent words come from the host's switches read at reserve time,
    /// not from a menu that never opened. A failed read ends the attempt instead of guessing.
    @Test func consentWordsComeFromTheHostSwitchesAtReserve() async throws {
        let on = RuntimeSession.Capabilities(decide: true, supervised: true, voiceLocal: false, voiceCloud: false)
        let (ui, _, _) = try await reserve(defaults: voiceDefaults("local"), settings: on)
        let text = ui.consentText()
        #expect(text.contains("You press ⌘↵ before each action"))
        // Local voice chosen in the menu, but its switch is off: the sheet must say the mic stays off.
        #expect(text.contains("The microphone stays off."))
        ui.changeSetting(.disable)
        #expect(ui.capabilities.isEmpty)
        #expect(ui.consentText().contains("It cannot click or type"))
    }

    @Test func unreadableSettingsEndTheAttemptBeforeConsent() async throws {
        let daemon = try Pair(), helper = try Pair()
        let ui = IslandController(connections: .init(service: { daemon.client }, activate: {
            Issue.record("unexpected launch")
        }, helper: { helper.client }))
        ui.readSettings = { throw Failure.unavailable }
        ui.onNeedsConsent = { Issue.record("consent shown without the host's switches") }
        ui.reveal()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "reserve")
        try daemon.answer("reserved")
        try await waitUntil { ui.model.phase == .ended }
        #expect(try helper.request()["method"] as? String == "driver/stop")
    }

    /// The host refuses a voice route whose switch is off: the mic never starts.
    @Test func aRefusedVoiceRouteLeavesTheMicrophoneOff() async throws {
        let engine = MuteEngine()
        let (ui, daemon, _) = try await reserve(defaults: voiceDefaults("local"))
        ui.voiceEngine = engine
        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["voice"] as? String == "local")
        try daemon.answer("ready", extra: ["refused": "voice_unavailable"])
        try await waitUntil { ui.isLive && !ui.busy }
        #expect(engine.started.isEmpty)
    }
}

@MainActor
private final class MuteEngine: VoiceEngine {
    var started: [VoiceMode] = []
    var muted: [Bool] = []
    var output: (@MainActor (SteeringOutput) -> Void)?
    func start(_ mode: VoiceMode, output: @escaping @MainActor (SteeringOutput) -> Void) throws {
        started.append(mode); self.output = output
    }
    func stop() {}
    func setMuted(_ muted: Bool) { self.muted.append(muted) }
}
