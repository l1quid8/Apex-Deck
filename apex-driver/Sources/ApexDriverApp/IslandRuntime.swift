import Foundation

/// What the app layer can tell the UI. Narrow on purpose: Asstra's runtime
/// client sits behind this, and PR 1 ships a fail-closed stand-in.
enum IslandRuntimeEvent: Equatable, Sendable {
    case reserved
    case target(String?)
    case audio(cloud: Bool)
    case status(String)
    case steer(String)
    case warning(String)
    case review(ShelfMessage)
    case ended(String)
}

/// One live attempt. Callers hold it for the length of the session.
protocol IslandRuntime: Sendable {
    /// Called before consent so the desktop can be reserved.
    func reserve() async throws
    func consent() async throws
    func pause() async throws
    func resume() async throws
    func setMuted(_ muted: Bool) async throws
    func send(text: String) async throws
    /// Local and synchronous: Stop must land even if a call is stuck.
    func stop() async
}

/// Sink for runtime events, set once when the session starts.
protocol IslandRuntimeDelegate: AnyObject, Sendable {
    func runtime(_ event: IslandRuntimeEvent)
}

/// What the preview ships with. Nothing is installed, nothing is faked: every
/// call fails closed until a real runtime is wired in behind it.
struct UnavailableRuntime: IslandRuntime {
    static let recovery = "ApexDriver preview needs the installed Mac runtime"

    func reserve() async throws { throw InstalledRuntime.Failure.unavailable }
    func consent() async throws { throw InstalledRuntime.Failure.unavailable }
    func pause() async throws { throw InstalledRuntime.Failure.unavailable }
    func resume() async throws { throw InstalledRuntime.Failure.unavailable }
    func setMuted(_ muted: Bool) async throws { throw InstalledRuntime.Failure.unavailable }
    func send(text: String) async throws { throw InstalledRuntime.Failure.unavailable }
    func stop() async {}
}
