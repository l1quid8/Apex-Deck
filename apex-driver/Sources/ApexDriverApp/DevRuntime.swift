#if APEX_DRIVER_DEV
#if !DEBUG || !APEXDRIVER_PREVIEW
#error("ApexDriver Dev is a debug build of the Preview. It must never be built for release.")
#endif
import Darwin
import Foundation
import Security

/// The other end of ApexDriver Dev: the backend `npm run desktop:dev` built in the same checkout,
/// its Dev-HMR data, and the dev computer-use helper. Nothing here names or reaches an installed
/// Apex Deck, and an installed ApexDriver holds none of it (see scripts/check-driver-release.sh).
extension InstalledRuntime {
    enum Peer: String, Sendable {
        case service = "apex-daemon-dev"
        case helper = "dev.apexdeck.unified-computer-use.dev"

        var executable: String {
            switch self {
            case .service: return InstalledRuntime.devDaemon(app: Bundle.main.bundleURL)
            case .helper:
                return FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(
                    "Library/Application Support/Apex Unified Computer Use Dev/Unified Computer Use Dev.app/Contents/MacOS/SpikeApp").path
            }
        }
    }

    /// `<checkout>/target/driver-dev/ApexDriver Dev.app` talks to `<checkout>/target/debug/apex-daemon-dev`.
    /// Anywhere else there is no backend to name, and the empty path matches nothing.
    static func devDaemon(app: URL) -> String {
        let app = app.resolvingSymlinksInPath().standardizedFileURL
        let folder = app.deletingLastPathComponent()
        let target = folder.deletingLastPathComponent()
        guard app.lastPathComponent == "ApexDriver Dev.app", folder.lastPathComponent == "driver-dev",
              target.lastPathComponent == "target" else { return "" }
        return target.appendingPathComponent("debug/apex-daemon-dev").path
    }

    static func serviceSocket(home: URL) throws -> URL {
        home.appendingPathComponent("Library/Application Support/Apex Deck Test Data/Dev-HMR/driver.sock")
    }

    static func helperSocket(home: URL) -> URL {
        home.appendingPathComponent("Library/Application Support/Apex Unified Computer Use Dev/control.sock")
    }

    /// Electron starts the dev backend. There is no service to wake.
    static func activate() throws { throw Failure.unavailable }

    /// Cargo's debug binary carries no Developer ID, so this one peer is known by the user running
    /// it and the exact file it runs, both from the kernel's token for this connection.
    static func verifyDevDaemon(_ fd: Int32, executable: String) throws {
        var token = audit_token_t()
        var size = socklen_t(MemoryLayout.size(ofValue: token))
        guard !executable.isEmpty,
              getsockopt(fd, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &size) == 0,
              size == MemoryLayout.size(ofValue: token), token.val.1 == geteuid()
        else { throw Failure.untrusted }
        let attributes = [kSecGuestAttributeAudit: withUnsafeBytes(of: token) { Data($0) }]
        var code: SecCode?
        var disk: SecStaticCode?
        var path: CFURL?
        guard SecCodeCopyGuestWithAttributes(nil, attributes as CFDictionary, [], &code) == errSecSuccess, let code,
              SecCodeCopyStaticCode(code, [], &disk) == errSecSuccess, let disk,
              SecCodeCopyPath(disk, [], &path) == errSecSuccess, let path,
              (path as URL).resolvingSymlinksInPath().path == executable
        else { throw Failure.untrusted }
    }
}
#endif
