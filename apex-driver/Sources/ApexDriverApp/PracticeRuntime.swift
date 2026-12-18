#if APEX_DRIVER_PRACTICE
#if !DEBUG
#error("ApexDriver practice is debug-only")
#endif
import AppKit
import Darwin

/// One fresh pair of children per reveal. No listener or environment-supplied
/// endpoint. Closing the Island closes both the command and direct Stop paths.
final class PracticeRuntime: @unchecked Sendable {
    private let lock = NSLock()
    private var stop: RuntimeSocket?

    @MainActor static func controller() -> IslandController {
        let runtime = PracticeRuntime()
        let controller = IslandController(connections: .init(
            service: { try runtime.start() },
            activate: { throw InstalledRuntime.Failure.unavailable },
            helper: { try runtime.takeStop() }
        ))
        // The helper still checks the child PID, executable, window and focus
        // before dispatch. Avoid offering an approval it cannot deliver.
        let fixture = Bundle.main.bundleURL.deletingLastPathComponent().appendingPathComponent("Practice.app")
        controller.practiceIsFront = {
            guard let app = NSWorkspace.shared.frontmostApplication else { return false }
            return app.bundleIdentifier == "test.apexdriver.practice" && app.bundleURL?.path == fixture.path
        }
        controller.practiceReturnDown = {
            CGEventSource.keyState(.combinedSessionState, key: 36) ||
                CGEventSource.keyState(.combinedSessionState, key: 76)
        }
        controller.chooseVoice(.off)
        controller.chooseProfile("practice")
        controller.readSettings = {
            ([.init(id: "practice", name: "Offline practice", level: "supervised")],
             .init(decide: true, supervised: true))
        }
        return controller
    }

    private func takeStop() throws -> RuntimeSocket {
        try lock.withLock {
            guard let channel = stop else { throw InstalledRuntime.Failure.disconnected }
            stop = nil
            return channel
        }
    }

    private func pair() throws -> (FileHandle, FileHandle) {
        var fds = [Int32](repeating: -1, count: 2)
        guard socketpair(AF_UNIX, SOCK_STREAM, 0, &fds) == 0 else { throw InstalledRuntime.Failure.unavailable }
        let handles = fds.map { FileHandle(fileDescriptor: $0, closeOnDealloc: true) }
        guard fds.allSatisfy({ fcntl($0, F_SETFD, FD_CLOEXEC) == 0 }) else { throw InstalledRuntime.Failure.unavailable }
        return (handles[0], handles[1])
    }

    private func start() throws -> RuntimeSocket {
        try lock.withLock {
            stop = nil
            let root = Bundle.main.bundleURL.deletingLastPathComponent()
            let (client, server) = try pair()
            let (host, helper) = try pair()
            let (direct, fence) = try pair()
            func launch(_ executable: String, _ input: FileHandle, _ output: FileHandle) throws {
                let child = Process()
                child.executableURL = root.appendingPathComponent(executable)
                child.standardInput = input
                child.standardOutput = output
                child.terminationHandler = { process in
                    NSLog("[Driver Dev] %@ exited %d", executable, process.terminationStatus)
                }
                try child.run()
                try input.close()
                try output.close()
            }
            let socket = try RuntimeSocket(taking: dup(client.fileDescriptor))
            let cancel = try RuntimeSocket(taking: dup(direct.fileDescriptor))
            try launch("apexdriver-practice", server, host)
            try launch("SpikeApp", helper, fence)
            stop = cancel
            return socket
        }
    }
}
#endif
