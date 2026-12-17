import Foundation

/// A local stand-in so the shell can be exercised before the real runtime is
/// wired in. It never touches a socket, microphone or app, and every reply is
/// marked as a preview in the shelf text.
final class PreviewRuntime: IslandRuntime, @unchecked Sendable {
    private let lock = NSLock()
    private var stopped = false
    private var muted = false
    private var paused = false

    func reserve() async throws {
        try await Task.sleep(for: .milliseconds(350))
        guard !isStopped else { throw InstalledRuntime.Failure.cancelled }
    }

    func consent() async throws { try await settle() }

    func pause() async throws {
        lock.withLock { paused = true }
        try await settle()
    }

    func resume() async throws {
        lock.withLock { paused = false }
        try await settle()
    }

    func setMuted(_ muted: Bool) async throws {
        lock.withLock { self.muted = muted }
        try await settle()
    }

    func send(text: String) async throws { try await settle() }

    func stop() async {
        lock.withLock { stopped = true }
    }

    private var isStopped: Bool { lock.withLock { stopped } }

    /// Short, fixed delays keep the UI honest about asynchronous work without
    /// pretending to be a real round trip.
    private func settle() async throws {
        try await Task.sleep(for: .milliseconds(120))
        guard !isStopped else { throw InstalledRuntime.Failure.cancelled }
    }
}
