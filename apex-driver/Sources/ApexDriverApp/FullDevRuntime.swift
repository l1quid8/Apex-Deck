#if APEX_DRIVER_FULL_DEV
#if !DEBUG
#error("ApexDriver Full Dev is debug-only")
#endif
import AppKit
import Darwin
import Foundation
import Security

/// Debug-only isolated runtime for full-access ApexDriver Dev-HMR.
/// Connects strictly to `dev.apexdeck.driver.fulldev.host` and
/// `dev.apexdeck.unified-computer-use.fulldev` using Developer ID mutual peer auth
/// (team 75N5HW62JH, hardened runtime, ApexDriverFullDev=1).
/// Never touches installed Stable sockets, UserDefaults, or daemon launchd jobs.
enum FullDevRuntime {
    static let bundleID = "dev.apexdeck.driver.fulldev"
    static let hostID = "dev.apexdeck.driver.fulldev.host"
    static let helperID = "dev.apexdeck.unified-computer-use.fulldev"
    static let dataFolder = "dev.apexdeck.driver.fulldev"
    static let helperFolder = "Apex Driver Full Dev Helper"

    static var revision: String {
        let raw = Bundle.main.infoDictionary?["ApexDriverDevRevision"] as? String ?? "dev"
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? "dev" : String(trimmed.prefix(16))
    }

    static var menuTitle: String { "Dev · \(revision)" }
    static var toolTip: String { "ApexDriver Full Dev (\(revision))" }

    static func serviceSocket(home: URL = FileManager.default.homeDirectoryForCurrentUser) -> URL {
        home.appendingPathComponent("Library/Application Support/\(dataFolder)/driver.sock")
    }

    static func helperSocket(home: URL = FileManager.default.homeDirectoryForCurrentUser) -> URL {
        home.appendingPathComponent("Library/Application Support/\(helperFolder)/control.sock")
    }

    static func parseExactPID(_ raw: String?) -> pid_t? {
        guard let raw, !raw.isEmpty,
              !raw.hasPrefix("0"),
              raw.utf8.allSatisfy({ (48...57).contains($0) }),
              let value = Int32(raw), value > 0
        else { return nil }
        return pid_t(value)
    }

    static func expectedPID(envKey: String) -> pid_t? {
        parseExactPID(ProcessInfo.processInfo.environment[envKey])
    }

    static var expectedHostPID: pid_t? { expectedPID(envKey: "APEX_DRIVER_EXPECTED_HOST_PID") }
    static var expectedHelperPID: pid_t? { expectedPID(envKey: "APEX_DRIVER_EXPECTED_HELPER_PID") }

    @discardableResult
    static func verifyPeer(_ fd: Int32, identifier: String, expectedPID: pid_t) throws -> pid_t {
        guard expectedPID > 0 else { throw InstalledRuntime.Failure.untrusted }
        var token = audit_token_t()
        var size = socklen_t(MemoryLayout.size(ofValue: token))
        guard getsockopt(fd, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &size) == 0,
              size == MemoryLayout.size(ofValue: token), token.val.1 == geteuid()
        else { throw InstalledRuntime.Failure.untrusted }
        let peerPID = pid_t(bitPattern: token.val.5)
        guard peerPID > 0, peerPID == expectedPID else {
            throw InstalledRuntime.Failure.untrusted
        }
        let attributes = [kSecGuestAttributeAudit: withUnsafeBytes(of: token) { Data($0) }]
        let rule = """
        anchor apple generic and identifier "\(identifier)" and certificate leaf[subject.OU] = "75N5HW62JH" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and info[ApexDriverFullDev] = "1"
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
              let flags = info[kSecCodeInfoFlags as String] as? UInt32, flags & 0x10004 == 0x10000
        else { throw InstalledRuntime.Failure.untrusted }
        let rights = info[kSecCodeInfoEntitlementsDict as String] as? [String: Any] ?? [:]
        for key in ["get-task-allow", "cs.disable-library-validation", "cs.allow-dyld-environment-variables",
                    "cs.allow-unsigned-executable-memory"] where rights["com.apple.security." + key] as? Bool == true {
            throw InstalledRuntime.Failure.untrusted
        }
        return peerPID
    }

    static let connections = InstalledRuntime.Connections(
        service: {
            guard let expected = expectedHostPID else { throw InstalledRuntime.Failure.untrusted }
            return try RuntimeSocket.connect(serviceSocket()) {
                _ = try verifyPeer($0, identifier: hostID, expectedPID: expected)
            }
        },
        activate: {
            // The Full Dev watcher owns the Host process lifecycle. Never kickstart Stable.
            throw InstalledRuntime.Failure.unavailable
        },
        helper: {
            guard let expected = expectedHelperPID else { throw InstalledRuntime.Failure.untrusted }
            return try RuntimeSocket.connect(helperSocket()) {
                _ = try verifyPeer($0, identifier: helperID, expectedPID: expected)
            }
        }
    )

    @MainActor static func controller() -> IslandController {
        let defaults = UserDefaults(suiteName: bundleID) ?? .standard
        return IslandController(connections: connections, defaults: defaults)
    }

    struct HelperPermissions: Equatable, Sendable {
        let screenCaptureAccess: Bool
        let accessibilityTrusted: Bool
    }

    static let screenRecordingSettingsURL = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")!

    /// User-initiated navigation to System Settings → Privacy & Security → Screen & System Audio Recording.
    /// Never changes permissions or initiates capture.
    @discardableResult
    static func openScreenRecordingSettings() -> Bool {
        NSWorkspace.shared.open(screenRecordingSettingsURL)
    }

    /// Queries the exact authenticated Full Dev helper for non-prompting permission state.
    /// Never changes permissions or initiates capture.
    static func readHelperPermissions(timeout: Duration = .seconds(3)) throws -> HelperPermissions {
        guard let wantHelper = expectedHelperPID else {
            throw InstalledRuntime.Failure.untrusted
        }
        let helper = try RuntimeSocket.connect(helperSocket()) {
            _ = try verifyPeer($0, identifier: helperID, expectedPID: wantHelper)
        }
        defer { helper.interrupt() }
        let helperRequest = try JSONSerialization.data(withJSONObject: [
            "jsonrpc": "2.0",
            "id": 1,
            "method": "driver/ping",
            "params": ["version": 1],
        ] as [String: Any]) + [10]
        try helper.sendLine(helperRequest)
        let helperData = try helper.nextLine(timeout: timeout)
        guard let helperObj = (try? JSONSerialization.jsonObject(with: helperData)) as? [String: Any],
              helperObj["jsonrpc"] as? String == "2.0",
              helperObj["id"] as? Int == 1,
              let result = helperObj["result"] as? [String: Any],
              result["version"] as? Int == 1,
              result["pong"] as? Bool == true,
              result["role"] as? String == "helper",
              let screenCaptureAccess = result["screenCaptureAccess"] as? Bool
        else { throw InstalledRuntime.Failure.invalidReply }
        let accessibilityTrusted = result["accessibilityTrusted"] as? Bool ?? false
        return HelperPermissions(screenCaptureAccess: screenCaptureAccess, accessibilityTrusted: accessibilityTrusted)
    }

    /// Performs authenticated Developer ID peer handshakes, requires the kernel
    /// peer PIDs to exactly match the launcher-supervised Host and Helper,
    /// and validates protocol replies (using `nextLine()` so profile payloads
    /// larger than 4 KB succeed) before the launcher reports ready.
    static func verifyPeerHandshakes(timeout: Duration = .seconds(3)) throws -> (hostPID: pid_t, helperPID: pid_t) {
        guard let wantHost = expectedHostPID, let wantHelper = expectedHelperPID else {
            throw InstalledRuntime.Failure.untrusted
        }
        var hostPID: pid_t = 0
        let host = try RuntimeSocket.connect(serviceSocket()) {
            hostPID = try verifyPeer($0, identifier: hostID, expectedPID: wantHost)
        }
        defer { host.interrupt() }
        let hostRequest = try JSONSerialization.data(withJSONObject: ["version": 1, "op": "profiles"]) + [10]
        try host.sendLine(hostRequest)
        let hostData = try host.nextLine(timeout: timeout)
        guard let hostObj = (try? JSONSerialization.jsonObject(with: hostData)) as? [String: Any],
              hostObj["version"] as? Int == 1,
              hostObj["state"] as? String == "profiles",
              hostObj["profiles"] is [[String: Any]]
        else { throw InstalledRuntime.Failure.invalidReply }

        var helperPID: pid_t = 0
        let helper = try RuntimeSocket.connect(helperSocket()) {
            helperPID = try verifyPeer($0, identifier: helperID, expectedPID: wantHelper)
        }
        defer { helper.interrupt() }
        let helperRequest = try JSONSerialization.data(withJSONObject: [
            "jsonrpc": "2.0",
            "id": 1,
            "method": "driver/ping",
            "params": ["version": 1],
        ] as [String: Any]) + [10]
        try helper.sendLine(helperRequest)
        let helperData = try helper.nextLine(timeout: timeout)
        guard let helperObj = (try? JSONSerialization.jsonObject(with: helperData)) as? [String: Any],
              helperObj["jsonrpc"] as? String == "2.0",
              helperObj["id"] as? Int == 1,
              let result = helperObj["result"] as? [String: Any],
              result["version"] as? Int == 1,
              result["pong"] as? Bool == true,
              result["role"] as? String == "helper"
        else { throw InstalledRuntime.Failure.invalidReply }
        return (hostPID: hostPID, helperPID: helperPID)
    }
}
#endif
