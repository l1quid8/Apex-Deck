import Foundation
import Testing
@testable import ApexDriverApp

/// A runtime double that records every call the controller makes.
private final class RecordingRuntime: IslandRuntime, @unchecked Sendable {
    private let lock = NSLock()
    private var calls: [String] = []
    private let failing: Set<String>

    init(failing: Set<String> = []) { self.failing = failing }

    var recorded: [String] { lock.withLock { calls } }

    private func record(_ name: String) async throws {
        lock.withLock { calls.append(name) }
        if failing.contains(name) { throw InstalledRuntime.Failure.unavailable }
    }

    func reserve() async throws { try await record("reserve") }
    func consent() async throws { try await record("consent") }
    func pause() async throws { try await record("pause") }
    func resume() async throws { try await record("resume") }
    func setMuted(_ muted: Bool) async throws { try await record(muted ? "mute" : "unmute") }
    func send(text: String) async throws { try await record("text") }
    func stop() async { lock.withLock { calls.append("stop") } }
}

/// The controller moves the model across to the runtime and nothing else.
@MainActor
struct IslandControllerTests {
    @Test func revealReservesThenAsksForConsent() async throws {
        let controller = IslandController(makeRuntime: { PreviewRuntime() })
        var asked = 0
        controller.onNeedsConsent = { asked += 1 }
        controller.reveal()
        #expect(controller.model.phase == .reserving)
        #expect(controller.isActive)
        #expect(!controller.showsWings)
        try await Task.sleep(for: .milliseconds(500))
        #expect(controller.model.phase == .consent)
        #expect(asked == 1)
        // Revealing again while waiting never starts a second reservation.
        controller.reveal()
        #expect(controller.model.phase == .consent)
        try await Task.sleep(for: .milliseconds(200))
        #expect(asked == 1)
    }

    @Test func consentMakesTheWingsLiveAndPreviewSaysSo() async throws {
        let controller = IslandController(makeRuntime: { PreviewRuntime() })
        controller.reveal()
        try await Task.sleep(for: .milliseconds(500))
        controller.consentGiven()
        #expect(controller.model.phase == .ready)
        #expect(controller.showsWings)
        try await Task.sleep(for: .milliseconds(250))
        #expect(controller.shelf?.words == "Preview only · Listening")
    }

    @Test func declineStopsTheRuntime() async throws {
        let runtime = RecordingRuntime()
        let controller = IslandController(makeRuntime: { runtime })
        controller.reveal()
        try await Task.sleep(for: .milliseconds(30))
        controller.consentDeclined()
        #expect(controller.model.phase == .ended)
        #expect(!controller.isVisible)
        try await Task.sleep(for: .milliseconds(30))
        #expect(runtime.recorded == ["reserve", "stop"])
    }

    @Test func stopIsLocalAndRetracts() async throws {
        let runtime = RecordingRuntime()
        let controller = IslandController(makeRuntime: { runtime })
        controller.reveal()
        try await Task.sleep(for: .milliseconds(30))
        controller.consentGiven()
        try await Task.sleep(for: .milliseconds(30))
        #expect(controller.model.phase == .ready)
        controller.stop()
        #expect(controller.model.phase == .ended)
        #expect(!controller.isVisible)
        #expect(!controller.isActive)
        try await Task.sleep(for: .milliseconds(30))
        #expect(runtime.recorded.contains("stop"))
        // Stop is idempotent.
        controller.stop()
        #expect(controller.model.phase == .ended)
    }

    @Test func missingRuntimeFailsClosedWithRecoveryAndCanRetry() async throws {
        let controller = IslandController()
        controller.reveal()
        try await Task.sleep(for: .milliseconds(30))
        #expect(controller.model.phase == .ended)
        #expect(controller.shelf?.kind == .warn)
        #expect(controller.shelf?.words == UnavailableRuntime.recovery)
        #expect(controller.isVisible)
        #expect(!controller.isActive)
        // Stop dismisses the note and hides everything.
        controller.stop()
        #expect(!controller.isVisible)
        // The next reveal tries again instead of sticking on the old note.
        controller.reveal()
        #expect(controller.model.phase == .reserving)
        #expect(controller.isActive)
    }

    @Test func runtimeEventsReachTheModel() async throws {
        let controller = IslandController(makeRuntime: { RecordingRuntime() })
        controller.reveal()
        try await Task.sleep(for: .milliseconds(30))
        controller.receive(.reserved)
        #expect(controller.model.phase == .consent)
        controller.consentGiven()
        try await Task.sleep(for: .milliseconds(30))
        controller.receive(.target("Safari"))
        controller.receive(.audio(cloud: true))
        #expect(controller.target == "Safari")
        #expect(controller.audioLabel == IslandModel.audioCloud)
        let cue = ShelfMessage.confirm("Click Export CSV in Safari")
        controller.receive(.review(cue))
        #expect(controller.isReviewing)
        controller.receive(.status("Thinking"))
        #expect(controller.shelf == cue)
        controller.confirmApproved()
        #expect(controller.model.phase == .ready)
        #expect(controller.shelf?.words == "Approved once")
        controller.receive(.ended("The Mac runtime went away."))
        #expect(controller.model.phase == .ended)
        #expect(controller.shelf?.kind == .warn)
    }

    @Test func aFailedCommandEndsTheSessionWithRecovery() async throws {
        let runtime = RecordingRuntime(failing: ["consent"])
        let controller = IslandController(makeRuntime: { runtime })
        controller.reveal()
        try await Task.sleep(for: .milliseconds(30))
        controller.consentGiven()
        try await Task.sleep(for: .milliseconds(30))
        #expect(controller.model.phase == .ended)
        #expect(controller.shelf?.words == UnavailableRuntime.recovery)
        #expect(!controller.isActive)
    }
}
