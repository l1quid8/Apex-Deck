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

    static func verifyPeer(_ fd: Int32, identifier: String) throws {
        var token = audit_token_t()
        var size = socklen_t(MemoryLayout.size(ofValue: token))
        guard getsockopt(fd, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &size) == 0,
              size == MemoryLayout.size(ofValue: token), token.val.1 == geteuid()
        else { throw InstalledRuntime.Failure.untrusted }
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
    }

    static let connections = InstalledRuntime.Connections(
        service: {
            try RuntimeSocket.connect(serviceSocket()) { try verifyPeer($0, identifier: hostID) }
        },
        activate: {
            // The Full Dev watcher owns the Host process lifecycle. Never kickstart Stable.
            throw InstalledRuntime.Failure.unavailable
        },
        helper: {
            try RuntimeSocket.connect(helperSocket()) { try verifyPeer($0, identifier: helperID) }
        }
    )

    @MainActor static func controller() -> IslandController {
        let defaults = UserDefaults(suiteName: bundleID) ?? .standard
        return IslandController(connections: connections, defaults: defaults)
    }

    /// Performs authenticated Developer ID peer handshakes and validates
    /// protocol replies from both the Full Dev Host and Full Dev Helper
    /// before the launcher reports ready.
    static func verifyPeerHandshakes(timeout: Duration = .seconds(3)) throws {
        let host = try connections.service()
        defer { host.interrupt() }
        let hostRequest = try JSONSerialization.data(withJSONObject: ["version": 1, "op": "profiles"]) + [10]
        try host.sendLine(hostRequest)
        let hostData = try host.reply(timeout: timeout)
        guard let hostObj = (try? JSONSerialization.jsonObject(with: hostData)) as? [String: Any],
              hostObj["version"] as? Int == 1,
              hostObj["state"] as? String == "profiles",
              hostObj["profiles"] is [[String: Any]]
        else { throw InstalledRuntime.Failure.invalidReply }

        let helper = try connections.helper()
        defer { helper.interrupt() }
        let helperRequest = try JSONSerialization.data(withJSONObject: [
            "jsonrpc": "2.0",
            "id": 1,
            "method": "driver/ping",
            "params": ["version": 1],
        ] as [String: Any]) + [10]
        try helper.sendLine(helperRequest)
        let helperData = try helper.reply(timeout: timeout)
        guard let helperObj = (try? JSONSerialization.jsonObject(with: helperData)) as? [String: Any],
              helperObj["jsonrpc"] as? String == "2.0",
              helperObj["id"] as? Int == 1,
              let result = helperObj["result"] as? [String: Any],
              result["version"] as? Int == 1,
              result["pong"] as? Bool == true,
              result["role"] as? String == "helper"
        else { throw InstalledRuntime.Failure.invalidReply }
    }
}
#endif
