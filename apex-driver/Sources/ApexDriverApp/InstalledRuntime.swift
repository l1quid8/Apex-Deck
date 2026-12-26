import Darwin
import Foundation
import Security

/// Only the installed stable channel participates in the preview. No command-line,
/// renderer, environment or launch URL can supply a binary, socket or service name.
/// `APEX_DRIVER_DEV` compiles in the other end instead (DevRuntime.swift): a build has one or
/// the other, never both, and only a debug build can have the dev one.
enum InstalledRuntime {
    enum Failure: Error { case unavailable, untrusted, disconnected, invalidInput, invalidReply, busy, cancelled, disabled, saveFailed }

    #if !APEX_DRIVER_DEV
    enum Peer: String, Sendable {
        case service = "apex-daemon"
        case helper = "dev.apexdeck.unified-computer-use"

        var executable: String {
            let resources = "/Library/Application Support/Apex Deck Provenance/TrustedUI/Apex Deck.app/Contents/Resources/"
            switch self {
            case .service: return resources + "bin/apex-daemon"
            case .helper: return resources + "Unified Computer Use.app/Contents/MacOS/SpikeApp"
            }
        }
    }

    static func helperSocket(home: URL) -> URL {
        home.appendingPathComponent("Library/Application Support/Apex Unified Computer Use/control.sock")
    }

    static func serviceSocket(home: URL) throws -> URL {
        // Mirror shared_store::select. Never create or repair the store marker.
        let desktop = home.appendingPathComponent("Library/Application Support/dev.apexdeck.app")
        let marker = desktop.appendingPathComponent("shared-store-v1.json")
        var st = stat()
        let fd = open(marker.path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK)
        guard fd >= 0 else {
            guard errno == ENOENT else { throw Failure.unavailable }
            return desktop.appendingPathComponent("driver.sock")
        }
        defer { close(fd) }
        guard fstat(fd, &st) == 0, st.st_mode & S_IFMT == S_IFREG, st.st_size <= 4096, st.st_uid == geteuid()
        else { throw Failure.unavailable }
        struct Selection: Decodable { let version: Int; let store: String }
        var bytes = [UInt8](repeating: 0, count: 4097)
        let count = read(fd, &bytes, 4097)
        guard count > 0, count == st.st_size else { throw Failure.unavailable }
        let selection = try JSONDecoder().decode(Selection.self, from: Data(bytes.prefix(count)))
        guard selection.version == 1 else { throw Failure.unavailable }
        switch selection.store {
        case "desktop": return desktop.appendingPathComponent("driver.sock")
        case "legacy-cli":
            let legacy = home.appendingPathComponent(".apex")
            guard lstat(legacy.path, &st) == 0, st.st_mode & S_IFMT == S_IFDIR, st.st_uid == geteuid()
            else { throw Failure.unavailable }
            return legacy.appendingPathComponent("driver.sock")
        default: throw Failure.unavailable
        }
    }

    /// Ask launchd to start the existing per-user job. No install, reload, -k,
    /// daemon executable fallback, or Electron launch.
    static func activate() throws {
        try checkLocation(Peer.service.executable, activating: true)
        let job = Process()
        job.executableURL = URL(fileURLWithPath: "/bin/launchctl")
        job.arguments = ["kickstart", "gui/\(geteuid())/dev.apexdeck.daemon"]
        job.standardOutput = FileHandle.nullDevice
        job.standardError = FileHandle.nullDevice
        try runActivation(job)
    }
    #endif

    static func runActivation(_ job: Process) throws {
        let finished = DispatchSemaphore(value: 0)
        job.terminationHandler = { _ in finished.signal() }
        do { try job.run() }
        catch { throw Failure.unavailable }
        guard finished.wait(timeout: .now() + 2) == .success else {
            // Bound the launchctl client only. Never kill or reload the daemon.
            if job.isRunning { job.terminate() }
            throw Failure.unavailable
        }
        guard job.terminationReason == .exit, job.terminationStatus == 0 else { throw Failure.unavailable }
    }

    static func checkLocation(_ executable: String, activating: Bool = false) throws {
        var path = executable
        while !path.isEmpty {
            var st = stat()
            guard lstat(path, &st) == 0 else {
                if activating && (errno == ENOENT || errno == ENOTDIR) { throw Failure.unavailable }
                throw Failure.untrusted
            }
            guard st.st_uid == 0, st.st_mode & 0o022 == 0,
                  st.st_mode & S_IFMT == (path == executable ? S_IFREG : S_IFDIR)
            else { throw Failure.untrusted }
            if path == "/" { break }
            path = (path as NSString).deletingLastPathComponent
        }
    }

    static func verify(_ fd: Int32, as peer: Peer) throws {
        #if APEX_DRIVER_DEV
        if peer == .service { return try verifyDevDaemon(fd, executable: peer.executable) }
        #else
        try checkLocation(peer.executable)
        #endif
        var token = audit_token_t()
        var size = socklen_t(MemoryLayout.size(ofValue: token))
        guard getsockopt(fd, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &size) == 0,
              size == MemoryLayout.size(ofValue: token), token.val.1 == geteuid()
        else { throw Failure.untrusted }
        let attributes = [kSecGuestAttributeAudit: withUnsafeBytes(of: token) { Data($0) }]
        let rule = """
        anchor apple generic and identifier "\(peer.rawValue)" and certificate leaf[subject.OU] = "75N5HW62JH" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists
        """
        var code: SecCode?
        var disk: SecStaticCode?
        var requirement: SecRequirement?
        var raw: CFDictionary?
        guard SecRequirementCreateWithString(rule as CFString, [], &requirement) == errSecSuccess,
              let requirement,
              SecCodeCopyGuestWithAttributes(nil, attributes as CFDictionary, [], &code) == errSecSuccess,
              let code, SecCodeCheckValidity(code, [], requirement) == errSecSuccess,
              SecCodeCopyStaticCode(code, [], &disk) == errSecSuccess, let disk,
              SecStaticCodeCheckValidity(disk, SecCSFlags(rawValue: kSecCSStrictValidate | kSecCSCheckAllArchitectures), requirement) == errSecSuccess,
              SecCodeCopySigningInformation(disk, SecCSFlags(rawValue: kSecCSSigningInformation), &raw) == errSecSuccess,
              let info = raw as? [String: Any],
              let flags = info[kSecCodeInfoFlags as String] as? UInt32, flags & 0x10004 == 0x10000,
              let url = info[kSecCodeInfoMainExecutable as String] as? URL,
              url.path == peer.executable
        else { throw Failure.untrusted }
        let rights = info[kSecCodeInfoEntitlementsDict as String] as? [String: Any] ?? [:]
        for key in ["get-task-allow", "cs.disable-library-validation", "cs.allow-dyld-environment-variables",
                    "cs.allow-unsigned-executable-memory"] where rights["com.apple.security." + key] as? Bool == true {
            throw Failure.untrusted
        }
    }
}
