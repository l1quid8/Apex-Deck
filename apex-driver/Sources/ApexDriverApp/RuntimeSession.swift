import Foundation

extension InstalledRuntime {
    struct Connections: Sendable {
        let service: @Sendable () throws -> RuntimeSocket
        let activate: @Sendable () throws -> Void
        let helper: @Sendable () throws -> RuntimeSocket

        static let installed = Connections(
            service: {
                let home = FileManager.default.homeDirectoryForCurrentUser
                return try RuntimeSocket.connect(serviceSocket(home: home), to: .service)
            },
            activate: InstalledRuntime.activate,
            helper: {
                let home = FileManager.default.homeDirectoryForCurrentUser
                let path = home.appendingPathComponent("Library/Application Support/Apex Unified Computer Use/control.sock")
                return try RuntimeSocket.connect(path, to: .helper)
            }
        )
    }
}

/// One instance per explicit attempt. Never reconnect a reserved session.
/// The serial queue owns the protocol state. Only the stop gate crosses queues.
final class RuntimeSession: @unchecked Sendable {
    typealias Failure = InstalledRuntime.Failure
    enum Command: Sendable {
        case reserve, consent, pause, resume, mute, unmute, text(String)
    }
    enum Setting: String, Sendable, CaseIterable {
        case enable, disable, emergency
    }

    private enum State: String, Decodable {
        case enabled, disabled, saveFailed = "save_failed"
        case reserved, ready, paused, busy, unavailable, ended
    }
    private struct Reply: Decodable {
        let version: Int
        let state: State
        let session: String?
    }
    private struct Request: Encodable {
        let version = 1
        let op: String
        let session: String?
        let seq: UInt64?
        let text: String?
    }

    private let queue = DispatchQueue(label: "dev.apexdeck.driver.preview", qos: .userInitiated)
    private let connections: InstalledRuntime.Connections
    private let onLoss: @Sendable () -> Void
    private var seq: UInt64 = 0
    private var session: String?
    private var state: State?

    private let gate = NSLock()
    private var monitors: [DispatchSourceRead] = []
    private var stopped = false
    private var service: RuntimeSocket?
    private var fence: (socket: RuntimeSocket, frame: Data)?

    init(connections: InstalledRuntime.Connections = .installed, onLoss: @escaping @Sendable () -> Void) {
        self.connections = connections
        self.onLoss = onLoss
    }

    deinit { stop() }

    func stop() { finish(lost: false) }

    private func finish(lost: Bool) {
        let first = gate.withLock {
            guard !stopped else { return false }
            stopped = true
            // Do not enqueue cancellation behind a blocked daemon reply. A
            // level-triggered helper EOF would otherwise keep firing.
            for monitor in monitors { monitor.cancel() }
            monitors.removeAll()
            // Pre-encoded and nonblocking. Closing the service channel also
            // revokes ownership, even if this best-effort write fails.
            if let fence { try? fence.socket.sendLine(fence.frame) }
            service?.interrupt()
            fence = nil
            service = nil
            return true
        }
        if first && lost { onLoss() }
    }

    // Called under gate so Stop cannot miss a newly installed source.
    private func watch(_ channel: RuntimeSocket, on monitorQueue: DispatchQueue) {
        let monitor = DispatchSource.makeReadSource(fileDescriptor: channel.fd, queue: monitorQueue)
        monitor.setEventHandler { [weak self, channel] in
            // Idle input can only mean revocation, EOF, or a protocol error.
            if channel.hasPendingInput() { self?.finish(lost: true) }
        }
        monitor.setCancelHandler { [channel] in withExtendedLifetime(channel) {} }
        monitors.append(monitor)
        monitor.resume()
    }

    func perform(_ command: Command) async throws {
        if case .text(let value) = command {
            guard value.utf8.count <= 1024, !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else { throw Failure.invalidInput }
        }
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
                queue.async {
                    do {
                        try self.process(command)
                        continuation.resume()
                    } catch {
                        // The caller owns command errors. A generic loss callback
                        // racing that error would hide the specific recovery cue.
                        self.finish(lost: self.state != nil && error as? Failure == .disconnected)
                        continuation.resume(throwing: error)
                    }
                }
            }
        } onCancel: {
            self.stop()
        }
    }

    private func connectService() throws -> RuntimeSocket {
        do { return try connections.service() }
        catch Failure.unavailable {
            guard !gate.withLock({ stopped }) else { throw Failure.cancelled }
            try connections.activate()
            let deadline = ContinuousClock.now + .seconds(4)
            while ContinuousClock.now < deadline {
                guard !gate.withLock({ stopped }) else { throw Failure.cancelled }
                Thread.sleep(forTimeInterval: 0.05)
                do { return try connections.service() }
                catch Failure.unavailable { continue }
            }
            throw Failure.unavailable
        }
    }

    // Settings use a separate authenticated connection, even when a command
    // is awaiting a reply. Never send a session, text or caller-supplied path.
    static func change(_ setting: Setting, connections: InstalledRuntime.Connections) async throws {
        try await Task.detached(priority: .userInitiated) {
            let client = RuntimeSession(connections: connections, onLoss: {})
            let socket = try client.connectService()
            let request = Request(op: setting.rawValue, session: nil, seq: nil, text: nil)
            try socket.sendLine(JSONEncoder().encode(request) + [10])
            let data = try socket.reply(timeout: .seconds(5))
            guard let reply = try? JSONDecoder().decode(Reply.self, from: data),
                  reply.version == 1, reply.session == nil else { throw Failure.invalidReply }
            if reply.state == .saveFailed { throw Failure.saveFailed }
            guard reply.state == (setting == .enable ? .enabled : .disabled) else { throw Failure.invalidReply }
        }.value
    }

    private func process(_ command: Command) throws {
        guard !gate.withLock({ stopped }) else { throw Failure.cancelled }
        let op: String
        let expected: State
        var text: String?
        switch (state, command) {
        case (nil, .reserve):
            op = "reserve"
            expected = .reserved
            let socket = try connectService()
            try gate.withLock {
                guard !stopped else { throw Failure.cancelled }
                service = socket
            }
        case (.reserved, .consent): op = "consent"; expected = .ready
        case (.ready, .pause): op = "pause"; expected = .paused
        case (.paused, .resume): op = "resume"; expected = .ready
        case (.ready, .mute), (.paused, .mute): op = "mute"; expected = state ?? .ended
        case (.ready, .unmute), (.paused, .unmute): op = "unmute"; expected = state ?? .ended
        case (.ready, .text(let value)):
            op = "text"
            expected = .ready
            text = value
        default: throw Failure.cancelled
        }
        if session != nil { seq += 1 }
        let frame = try JSONEncoder().encode(Request(op: op, session: session, seq: session == nil ? nil : seq, text: text)) + [10]
        let socket = try gate.withLock {
            guard !stopped, let service else { throw Failure.cancelled }
            guard !service.hasPendingInput(), fence?.socket.hasPendingInput() != true else { throw Failure.disconnected }
            try service.sendLine(frame)
            return service
        }
        let data = try socket.reply(timeout: session == nil ? .seconds(10) : .seconds(2))
        guard let reply = try? JSONDecoder().decode(Reply.self, from: data),
              reply.version == 1 else { throw Failure.invalidReply }
        if reply.state == .ended { throw Failure.disconnected }
        if reply.state == .disabled && expected == .reserved { throw Failure.disabled }
        if reply.state == .busy { throw Failure.busy }
        if reply.state == .unavailable { throw Failure.unavailable }
        guard reply.state == expected else { throw Failure.invalidReply }
        if expected == .reserved {
            guard let id = reply.session, id.utf8.count == 64,
                  id.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) })
            else { throw Failure.invalidReply }
            let helper = try connections.helper()
            let stopFrame = try JSONSerialization.data(withJSONObject: [
                "jsonrpc": "2.0", "id": 1, "method": "driver/stop",
                "params": ["session": id, "version": 1] as [String: Any]
            ] as [String: Any]) + [10]
            try gate.withLock {
                guard !stopped else { throw Failure.cancelled }
                fence = (helper, stopFrame)
            }
            session = id
        } else if let id = reply.session, id != session {
            throw Failure.invalidReply
        }
        try gate.withLock {
            guard !stopped, let fence, !socket.hasPendingInput(), !fence.socket.hasPendingInput()
            else { throw Failure.disconnected }
            if expected == .reserved {
                // Only the daemon sends replies. Serialize its monitor with reply reads.
                // The Stop channel must revoke even when a daemon read is stalled.
                watch(socket, on: queue)
                watch(fence.socket, on: .global(qos: .userInitiated))
            }
            state = expected
        }
    }
}
