#if APEX_DRIVER_PRACTICE || APEX_DRIVER_DEV_LIVE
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
    private var helperProcess: Process?

    #if APEX_DRIVER_DEV_LIVE
    /// The shipped Island, with this checkout's own Host and Helper as its children.
    @MainActor static func live() -> IslandController {
        let runtime = PracticeRuntime()
        let controller = IslandController(connections: .init(
            service: { try runtime.start() },
            activate: { throw InstalledRuntime.Failure.unavailable },
            helper: { try runtime.takeStop() }
        ))
        controller.chooseVoice(.off)
        controller.chooseProfile("live")
        controller.readSettings = {
            ([.init(id: "live", name: ProcessInfo.processInfo.environment["APEX_DRIVER_DEV_MODEL"] ?? "Model", level: "supervised", vision: true)],
             .init(decide: true, supervised: true, autopilot: true))
        }
        return controller
    }
    #endif

    // A prior run or another checkout can have the same bundle identifier.
    // Only the live helper's own child is eligible for activation.
    @MainActor private func isFixture(_ app: NSRunningApplication) -> Bool {
        guard app.bundleIdentifier == "test.apexdriver.practice", !app.isTerminated,
              let helper = lock.withLock({ helperProcess }), helper.isRunning else { return false }
        let executable = Bundle.main.bundleURL.deletingLastPathComponent()
            .appendingPathComponent("Practice.app/Contents/MacOS/LiveFixture")
        guard app.executableURL?.resolvingSymlinksInPath().path == executable.resolvingSymlinksInPath().path else {
            return false
        }
        var info = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.size)
        return proc_pidinfo(app.processIdentifier, PROC_PIDTBSDINFO, 0, &info, size) == size &&
            info.pbi_ppid == helper.processIdentifier
    }

    @MainActor static func controller() -> IslandController {
        let runtime = PracticeRuntime()
        let controller = IslandController(connections: .init(
            service: { try runtime.start() },
            activate: { throw InstalledRuntime.Failure.unavailable },
            helper: { try runtime.takeStop() }
        ))
        // The helper still checks the child PID, executable, window and focus
        // before dispatch. Avoid offering an approval it cannot deliver.
        controller.practiceIsFront = {
            guard let app = NSWorkspace.shared.frontmostApplication else { return false }
            return runtime.isFixture(app)
        }
        controller.focusPractice = {
            let matches = NSRunningApplication.runningApplications(withBundleIdentifier: "test.apexdriver.practice")
                .filter { runtime.isFixture($0) }
            guard matches.count == 1, let app = matches.first else { return }
            if NSApp.isActive { NSApp.yieldActivation(to: app) }
            app.activate()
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
            func launch(_ executable: String, _ input: FileHandle, _ output: FileHandle) throws -> Process {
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
                return child
            }
            let socket = try RuntimeSocket(taking: dup(client.fileDescriptor))
            let cancel = try RuntimeSocket(taking: dup(direct.fileDescriptor))
            _ = try launch("apexdriver-practice", server, host)
            helperProcess = try launch("SpikeApp", helper, fence)
            stop = cancel
            return socket
        }
    }
}
#endif
