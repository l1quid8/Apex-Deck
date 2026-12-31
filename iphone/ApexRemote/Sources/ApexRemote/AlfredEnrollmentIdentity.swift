import Capacitor
import CryptoKit
import Foundation
import Security
import UIKit
import WebKit

/// Native enrollment storage. The app supplies its live AppLock check.
/// No Capacitor method, transport key or general signer is exposed here.
@MainActor
enum AlfredEnrollmentIdentity {
    private enum Failure: Error { case unavailable, invalidIdentity }

    /// Only an explicit first enrollment may create an identity. A failed read
    /// must never fall back to this operation.
    static func create(for bridge: CAPBridgeProtocol, appUnlocked: () -> Bool) throws -> Data {
        let service = try requireAccess(bridge, appUnlocked)
        let location = try pinLocation()
        var directory = location.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        var resources = URLResourceValues()
        resources.isExcludedFromBackup = true
        try directory.setResourceValues(resources)

        let key = Curve25519.Signing.PrivateKey()
        let pin = key.publicKey.rawRepresentation
        // Reserve the installation before saving. A partial write fails closed
        // and requires recovery. Never reuse an earlier install's Keychain item.
        try pin.write(to: location, options: [.withoutOverwriting, .completeFileProtection])
        var seed = key.rawRepresentation
        defer { seed.resetBytes(in: 0..<seed.count) }
        var item = query(service, pin)
        item[kSecValueData as String] = seed
        let status = SecItemAdd(item as CFDictionary, nil)
        item[kSecValueData as String] = nil
        guard status == errSecSuccess else { throw Failure.unavailable }
        return try publicKey(for: bridge, appUnlocked: appUnlocked)
    }

    static func publicKey(for bridge: CAPBridgeProtocol, appUnlocked: () -> Bool) throws -> Data {
        try load(for: bridge, appUnlocked: appUnlocked).publicKey.rawRepresentation
    }

    private static func load(for bridge: CAPBridgeProtocol, appUnlocked: () -> Bool) throws -> Curve25519.Signing.PrivateKey {
        let service = try requireAccess(bridge, appUnlocked)
        let pin = try Data(contentsOf: pinLocation())
        guard pin.count == 32 else { throw Failure.invalidIdentity }
        var item = query(service, pin)
        item[kSecReturnData as String] = true
        item[kSecMatchLimit as String] = kSecMatchLimitOne
        var value: CFTypeRef?
        guard SecItemCopyMatching(item as CFDictionary, &value) == errSecSuccess,
              var seed = value as? Data else { throw Failure.unavailable }
        value = nil
        defer { seed.resetBytes(in: 0..<seed.count) }
        guard seed.count == 32 else { throw Failure.invalidIdentity }
        let key = try Curve25519.Signing.PrivateKey(rawRepresentation: seed)
        guard key.publicKey.rawRepresentation == pin else { throw Failure.invalidIdentity }
        _ = try requireAccess(bridge, appUnlocked)
        return key
    }

    /// One device-only record per phone identity. Recheck the installation
    /// and any stored server signature every time this record is opened.
    static func savedHome(_ pins: AlfredHomeExchange.Pins, bridge: CAPBridgeProtocol,
                          appUnlocked: () -> Bool) throws -> AlfredHomeExchange.Saved? {
        let service = try requireAccess(bridge, appUnlocked)
        let domain = service.hasPrefix("dev.apexdeck.phone.nightly.") ?
            "apex-provenance-nightly-v1" : "apex-provenance-v1"
        let key = try publicKey(for: bridge, appUnlocked: appUnlocked)
        guard pins.domain == domain, key == Data(pins.roots.phone) else { throw Failure.invalidIdentity }
        var item = query(service + ".home", key)
        item[kSecReturnData as String] = true
        item[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(item as CFDictionary, &result)
        _ = try requireAccess(bridge, appUnlocked)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let bytes = result as? Data else { throw Failure.unavailable }
        return try AlfredHomeExchange.Saved(reading: bytes, pins: pins)
    }

    /// This synchronous MainActor operation is the only writer after approval.
    /// Upgrade in place so an interrupted save can recover the same decision.
    static func confirmHome(_ result: AlfredHomeExchange.Accepted, pins: AlfredHomeExchange.Pins,
                            bridge: CAPBridgeProtocol, appUnlocked: () -> Bool) throws -> AlfredHomeExchange.Receipt {
        guard let saved = try savedHome(pins, bridge: bridge, appUnlocked: appUnlocked)
        else { throw Failure.invalidIdentity }
        guard let bytes = try saved.confirming(result) else { return result.receipt }
        let service = try requireAccess(bridge, appUnlocked)
        let item = query(service + ".home", Data(pins.roots.phone))
        let changes = [kSecValueData as String: bytes]
        guard SecItemUpdate(item as CFDictionary, changes as CFDictionary) == errSecSuccess,
              case .confirmed(let stored)? = try savedHome(pins, bridge: bridge, appUnlocked: appUnlocked),
              stored == result.receipt else { throw Failure.unavailable }
        return stored
    }

    static func approveHome(_ approval: AlfredHomeSignIn.Approval, bridge: CAPBridgeProtocol,
                            appUnlocked: () -> Bool) throws -> (AlfredHomeExchange.Signed, AlfredHomeExchange.Expected) {
        let key = try load(for: bridge, appUnlocked: appUnlocked)
        let intent = try approval.consume()
        guard key.publicKey.rawRepresentation == Data(intent.roots.phone) else { throw Failure.invalidIdentity }
        let (bytes, expected) = try intent.decision()
        let proof = try key.signature(for: bytes)
        let service = try requireAccess(bridge, appUnlocked)
        var item = query(service + ".home", key.publicKey.rawRepresentation)
        item[kSecValueData as String] = try JSONEncoder().encode(expected)
        guard SecItemAdd(item as CFDictionary, nil) == errSecSuccess else { throw Failure.unavailable }
        _ = try requireAccess(bridge, appUnlocked)
        return (.init(payload: String(decoding: bytes, as: UTF8.self),
                      signature: proof.base64EncodedString()), expected)
    }

    private static func query(_ service: String, _ pin: Data) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: service,
         kSecAttrAccount as String: pin.base64EncodedString(),
         kSecAttrSynchronizable as String: false,
         kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
         kSecUseDataProtectionKeychain as String: true]
    }

    private static func pinLocation() throws -> URL {
        try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask,
                                    appropriateFor: nil, create: false)
            .appendingPathComponent("OneAlfred", isDirectory: true)
            .appendingPathComponent("enrollment-v1.pin")
    }

    private static func requireAccess(_ bridge: CAPBridgeProtocol, _ appUnlocked: () -> Bool) throws -> String {
        guard let id = Bundle.main.bundleIdentifier,
              id == "dev.apexdeck.phone" || id == "dev.apexdeck.phone.nightly",
              !bridge.isDevEnvironment, !bridge.isSimEnvironment,
              bridge.config.localURL.absoluteString == "capacitor://localhost",
              bridge.config.serverURL == bridge.config.localURL,
              let bundled = Bundle.main.url(forResource: "public", withExtension: nil),
              bridge.config.appLocation.standardizedFileURL == bundled.standardizedFileURL,
              let view = bridge.webView, !view.isLoading,
              let url = view.url?.absoluteString,
              url == "capacitor://localhost" || url == "capacitor://localhost/" || url == "capacitor://localhost/index.html",
              view.window?.isKeyWindow == true,
              view.window?.windowScene?.activationState == .foregroundActive,
              UIApplication.shared.applicationState == .active,
              UIApplication.shared.isProtectedDataAvailable, appUnlocked()
        else { throw Failure.unavailable }
        return id + ".one-alfred.enrollment.v1"
    }
}
