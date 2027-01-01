import UIKit
import WebKit
import Capacitor
import ApexRemote
import CryptoKit
import DeviceCheck
import Security

#if DEBUG
enum DevServerConfig {
    static let devBundleId = "dev.apexdeck.phone.vpstest"

    /// Validates an optional Tailscale/localhost live-reload URL baked into
    /// Info.plist (`APEXDevServerURL`) for the separate Dev build only.
    static func resolvedURL(
        bundleId: String? = Bundle.main.bundleIdentifier,
        rawValue: String? = Bundle.main.object(forInfoDictionaryKey: "APEXDevServerURL") as? String
    ) -> URL? {
        guard bundleId == devBundleId, let rawValue else { return nil }
        let trimmed = rawValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !trimmed.contains("$("),
              let components = URLComponents(string: trimmed),
              components.user == nil, components.password == nil, components.fragment == nil,
              let scheme = components.scheme?.lowercased(),
              let host = components.host?.lowercased(), !host.isEmpty else {
            return nil
        }
        let isLocal = host == "localhost" || host == "127.0.0.1"
        let isTailscale = host.hasSuffix(".ts.net") && host.count > ".ts.net".count
        guard (scheme == "https" && (isTailscale || isLocal)) || (scheme == "http" && isLocal) else {
            return nil
        }
        return components.url
    }
}

/// Allows standard OS TLS trust evaluation for the configured Dev HMR host.
/// Capacitor's default WebViewDelegationHandler responds `.rejectProtectionSpace`
/// to authentication challenges unless a plugin handles them.
@objc(ApexDevTrustPlugin)
final class ApexDevTrustPlugin: CAPPlugin, CAPBridgedPlugin {
    let identifier = "ApexDevTrustPlugin"
    let jsName = "ApexDevTrust"
    let pluginMethods: [CAPPluginMethod] = []
    private let allowedHost: String

    init(allowedHost: String) {
        self.allowedHost = allowedHost.lowercased()
        super.init()
    }

    override func handleWKWebViewURLAuthenticationChallenge(
        _ challenge: URLAuthenticationChallenge,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) -> Bool {
        let space = challenge.protectionSpace
        guard space.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              space.host.lowercased() == allowedHost else {
            return false
        }
        completionHandler(.performDefaultHandling, nil)
        return true
    }
}
#endif

/// Allows standard OS TLS trust evaluation for HTTPS media and allowlisted
/// embed frames, and blocks unsafe subframe navigations and subframe popups.
@objc(ApexMediaEmbedsPlugin)
final class ApexMediaEmbedsPlugin: CAPPlugin, CAPBridgedPlugin {
    let identifier = "ApexMediaEmbedsPlugin"
    let jsName = "ApexMediaEmbeds"
    let pluginMethods: [CAPPluginMethod] = []

    override func handleWKWebViewURLAuthenticationChallenge(
        _ challenge: URLAuthenticationChallenge,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) -> Bool {
        let space = challenge.protectionSpace
        guard space.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              space.protocol == NSURLProtectionSpaceHTTPS else {
            return false
        }
        completionHandler(.performDefaultHandling, nil)
        return true
    }

    override func shouldOverrideLoad(_ navigationAction: WKNavigationAction) -> NSNumber? {
        // Block popups opened from third-party iframes; external links open via Deck's Open action.
        if navigationAction.targetFrame == nil, !navigationAction.sourceFrame.isMainFrame {
            return NSNumber(value: true)
        }
        // Subframe navigations may load about: (artifacts), the app origin, or https only.
        if let target = navigationAction.targetFrame, !target.isMainFrame,
           let url = navigationAction.request.url {
            let scheme = url.scheme?.lowercased() ?? ""
            if scheme == "https" || scheme == "about" || scheme == "capacitor" {
                return nil
            }
            return NSNumber(value: true)
        }
        return nil
    }
}

/// Denies media/sensor permission requests and popups originating from child iframes
/// while forwarding all main-frame UI delegate callbacks to Capacitor's handler.
final class ApexFrameGuardUIDelegate: NSObject, WKUIDelegate {
    private weak var upstream: WKUIDelegate?

    init(upstream: WKUIDelegate?) {
        self.upstream = upstream
        super.init()
    }

    override func responds(to aSelector: Selector!) -> Bool {
        if super.responds(to: aSelector) { return true }
        return upstream?.responds(to: aSelector) ?? false
    }

    override func forwardingTarget(for aSelector: Selector!) -> Any? {
        return upstream
    }

    func webView(
        _ webView: WKWebView,
        createWebViewWith configuration: WKWebViewConfiguration,
        for navigationAction: WKNavigationAction,
        windowFeatures: WKWindowFeatures
    ) -> WKWebView? {
        guard navigationAction.sourceFrame.isMainFrame else { return nil }
        return upstream?.webView?(webView, createWebViewWith: configuration, for: navigationAction, windowFeatures: windowFeatures)
    }

    @available(iOS 15.0, *)
    func webView(
        _ webView: WKWebView,
        requestMediaCapturePermissionFor origin: WKSecurityOrigin,
        initiatedByFrame frame: WKFrameInfo,
        type: WKMediaCaptureType,
        decisionHandler: @escaping (WKPermissionDecision) -> Void
    ) {
        guard frame.isMainFrame, PhoneAvailability.active else {
            decisionHandler(.deny)
            return
        }
        if let upstream, upstream.responds(to: #selector(WKUIDelegate.webView(_:requestMediaCapturePermissionFor:initiatedByFrame:type:decisionHandler:))) {
            upstream.webView?(webView, requestMediaCapturePermissionFor: origin, initiatedByFrame: frame, type: type, decisionHandler: decisionHandler)
        } else {
            decisionHandler(.prompt)
        }
    }

    @available(iOS 15.0, *)
    func webView(
        _ webView: WKWebView,
        requestDeviceOrientationAndMotionPermissionFor origin: WKSecurityOrigin,
        initiatedByFrame frame: WKFrameInfo,
        decisionHandler: @escaping (WKPermissionDecision) -> Void
    ) {
        guard frame.isMainFrame else {
            decisionHandler(.deny)
            return
        }
        if let upstream, upstream.responds(to: #selector(WKUIDelegate.webView(_:requestDeviceOrientationAndMotionPermissionFor:initiatedByFrame:decisionHandler:))) {
            upstream.webView?(webView, requestDeviceOrientationAndMotionPermissionFor: origin, initiatedByFrame: frame, decisionHandler: decisionHandler)
        } else {
            decisionHandler(.deny)
        }
    }
}

/// Registers the app's own native plugins, which the Capacitor CLI doesn't
/// discover because they aren't npm packages.
class AppBridgeViewController: MainViewController {
    var onFirstAppearance: (() -> Void)?
    private var frameGuardUIDelegate: ApexFrameGuardUIDelegate?

    #if DEBUG
    override func instanceDescriptor() -> InstanceDescriptor {
        let descriptor = super.instanceDescriptor()
        if let devURL = DevServerConfig.resolvedURL() {
            descriptor.serverURL = devURL.absoluteString
            descriptor.errorPath = "index.html"
        }
        return descriptor
    }
    #endif

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        // Capacitor has just delivered cold-launch URLs to its plugins.
        onFirstAppearance?()
        onFirstAppearance = nil
    }

    override func capacitorDidLoad() {
        super.capacitorDidLoad()
        #if DEBUG
        if let devHost = DevServerConfig.resolvedURL()?.host {
            bridge?.registerPluginInstance(ApexDevTrustPlugin(allowedHost: devHost))
        }
        #endif
        bridge?.registerPluginInstance(ApexMediaEmbedsPlugin())
        bridge?.registerPluginInstance(ApexRemotePlugin())
        bridge?.registerPluginInstance(ApexSshPlugin())
        bridge?.registerPluginInstance(ApexScannerPlugin())
        bridge?.registerPluginInstance(ApexAppearancePlugin())
        bridge?.registerPluginInstance(ApexAppInfoPlugin())
        bridge?.registerPluginInstance(ApexPushGatewayPlugin())
        bridge?.registerPluginInstance(AppLockPlugin())
        bridge?.registerPluginInstance(PhoneActionsPlugin())
        bridge?.registerPluginInstance(ApexShareInboxPlugin())
        bridge?.registerPluginInstance(ApexGeneratedCardsPlugin())
        bridge?.registerPluginInstance(ApexBankSignInPlugin())
        if let webView {
            let guardDelegate = ApexFrameGuardUIDelegate(upstream: webView.uiDelegate)
            frameGuardUIDelegate = guardDelegate
            webView.uiDelegate = guardDelegate
        }
        if let bridge { AlfredQuestionNotifications.shared.attach(to: bridge.notificationRouter) }
    }
}

/// Exposes the sealed iOS bundle identity (bundle ID, channel, URL scheme, push topic) to JS.
@objc(ApexAppInfoPlugin)
public class ApexAppInfoPlugin: CAPPlugin, CAPBridgedPlugin {
    public let identifier = "ApexAppInfoPlugin"
    public let jsName = "ApexAppInfo"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "getInfo", returnType: CAPPluginReturnPromise),
    ]

    @objc func getInfo(_ call: CAPPluginCall) {
        let bundle = Bundle.main
        let bundleId = bundle.bundleIdentifier ?? "dev.apexdeck.phone"
        let nightly = bundleId == "dev.apexdeck.phone.nightly"
        let channel = (bundle.object(forInfoDictionaryKey: "APEXChannel") as? String)
            ?? (nightly ? "nightly" : "stable")
        let displayName = (bundle.object(forInfoDictionaryKey: "CFBundleDisplayName") as? String)
            ?? (nightly ? "Deck Nightly" : "Apex Deck")
        let urlTypes = bundle.object(forInfoDictionaryKey: "CFBundleURLTypes") as? [[String: Any]]
        let urlScheme = (urlTypes?.first?["CFBundleURLSchemes"] as? [String])?.first ?? ""
        call.resolve([
            "bundleId": bundleId,
            "channel": channel,
            "displayName": displayName,
            "urlScheme": urlScheme,
            "pushTopic": bundleId,
        ])
    }
}

/// Persists the hardware-backed App Attest key ID and gateway-signed key certificate
/// in the device-only Keychain (never synced via iCloud, since Secure Enclave keys are
/// non-exportable and bound to this physical iPhone).
private struct ApexAppAttestCredential: Codable {
    let keyId: String
    let attestCert: String
}

private enum ApexAppAttestKeychain {
    private static let service = "ai.apexdeck.push.appattest.v1"

    private static func baseQuery(account: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
    }

    static func load(account: String) -> ApexAppAttestCredential? {
        var query = baseQuery(account: account)
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        guard status == errSecSuccess, let data = item as? Data else {
            return nil
        }
        return try? JSONDecoder().decode(ApexAppAttestCredential.self, from: data)
    }

    static func save(_ credential: ApexAppAttestCredential, account: String) {
        guard let data = try? JSONEncoder().encode(credential) else { return }
        let query = baseQuery(account: account)
        let updateAttrs: [String: Any] = [
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        let status = SecItemUpdate(query as CFDictionary, updateAttrs as CFDictionary)
        if status == errSecItemNotFound {
            var addQuery = query
            addQuery[kSecValueData as String] = data
            addQuery[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            _ = SecItemAdd(addQuery as CFDictionary, nil)
        }
    }

    static func clear(account: String) {
        _ = SecItemDelete(baseQuery(account: account) as CFDictionary)
    }
}

private struct ApexAppAttestChallenge {
    let challenge: String
    let challengeToken: String
}

private struct ApexPushGatewayResponse {
    let statusCode: Int
    let receipt: String?
    let expiresAt: Int64?
    let topic: String?
    let attestCert: String?
    let appAttestVerified: Bool?
    let errorCode: String?
}

private struct ApexPushGatewayGrant: Sendable {
    let receipt: String
    let expiresAt: Int64
    let topic: String
    let appAttestVerified: Bool?

    func toPluginResult() -> [String: Any] {
        var out: [String: Any] = [
            "receipt": receipt,
            "expiresAt": expiresAt,
            "topic": topic,
        ]
        if let appAttestVerified {
            out["appAttestVerified"] = appAttestVerified
        }
        return out
    }
}

private enum ApexPushGatewayError: LocalizedError {
    case message(String)
    case challengeUnavailable

    var errorDescription: String? {
        switch self {
        case .message(let text): return text
        case .challengeUnavailable: return "Push gateway challenge endpoint is unavailable."
        }
    }
}

/// Serializes App Attest key generation, initial attestation, Keychain updates, and
/// follow-up assertions so concurrent host registrations share one attested device key.
private actor ApexAppAttestCoordinator {
    static let shared = ApexAppAttestCoordinator()

    private static let challengeURL = URL(string: "https://push.apexdeck.ai/v1/attest/challenge")!
    private static let registerURL = URL(string: "https://push.apexdeck.ai/v1/register")!
    private static let supportedPushTopics: Set<String> = [
        "dev.apexdeck.phone",
        "dev.apexdeck.phone.nightly",
    ]
    private static let session: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 15
        config.timeoutIntervalForResource = 25
        config.httpCookieAcceptPolicy = .never
        config.httpShouldSetCookies = false
        config.urlCache = nil
        return URLSession(configuration: config)
    }()

    func register(
        hostKey: String,
        deviceToken: String,
        bundleId: String,
        gatewayBase: String
    ) async throws -> ApexPushGatewayGrant {
        let attestService = DCAppAttestService.shared
        guard attestService.isSupported else {
            return try await sendUnattestedRegister(
                hostKey: hostKey,
                deviceToken: deviceToken,
                bundleId: bundleId
            )
        }

        let challenge: ApexAppAttestChallenge
        do {
            challenge = try await fetchChallenge()
        } catch ApexPushGatewayError.challengeUnavailable {
            // Rollout compatibility: if the gateway has not deployed /v1/attest/challenge yet,
            // fall back cleanly to unattested registration.
            return try await sendUnattestedRegister(
                hostKey: hostKey,
                deviceToken: deviceToken,
                bundleId: bundleId
            )
        }

        let keychainAccount = "\(bundleId)|\(gatewayBase)"
        var activeChallenge = challenge

        if let existing = ApexAppAttestKeychain.load(account: keychainAccount) {
            let clientDataHash = Self.registerClientDataHash(
                challenge: activeChallenge.challenge,
                hostKey: hostKey,
                deviceToken: deviceToken,
                topic: bundleId
            )
            do {
                let assertion = try await attestService.generateAssertion(
                    existing.keyId,
                    clientDataHash: clientDataHash
                )
                let response = try await sendRegister(
                    hostKey: hostKey,
                    deviceToken: deviceToken,
                    bundleId: bundleId,
                    appAttest: [
                        "mode": "assertion",
                        "keyId": existing.keyId,
                        "attestCert": existing.attestCert,
                        "challengeToken": activeChallenge.challengeToken,
                        "assertion": assertion.base64EncodedString(),
                    ]
                )
                if let resolved = Self.resolveSuccess(response, fallbackTopic: bundleId) {
                    return resolved
                }
                if response.statusCode == 403 && response.errorCode == "APP_ATTEST_REATTEST_REQUIRED" {
                    ApexAppAttestKeychain.clear(account: keychainAccount)
                    activeChallenge = try await fetchChallenge()
                } else {
                    throw ApexPushGatewayError.message("Push gateway answered \(response.statusCode).")
                }
            } catch let dcError as DCError where dcError.code == .invalidKey || dcError.code == .invalidInput {
                // Reinstall or development -> TestFlight environment change invalidated the cached key.
                ApexAppAttestKeychain.clear(account: keychainAccount)
            } catch let dcError as DCError where dcError.code == .featureUnsupported {
                return try await sendUnattestedRegister(
                    hostKey: hostKey,
                    deviceToken: deviceToken,
                    bundleId: bundleId
                )
            }
        }

        // Initial attestation (or single self-healing retry after clearing stale key/cert).
        let keyId: String
        let attestationObject: Data
        do {
            keyId = try await attestService.generateKey()
            let clientDataHash = Self.registerClientDataHash(
                challenge: activeChallenge.challenge,
                hostKey: hostKey,
                deviceToken: deviceToken,
                topic: bundleId
            )
            attestationObject = try await attestService.attestKey(keyId, clientDataHash: clientDataHash)
        } catch let dcError as DCError where dcError.code == .featureUnsupported {
            return try await sendUnattestedRegister(
                hostKey: hostKey,
                deviceToken: deviceToken,
                bundleId: bundleId
            )
        } catch {
            throw ApexPushGatewayError.message("App Attest failed.")
        }

        let response = try await sendRegister(
            hostKey: hostKey,
            deviceToken: deviceToken,
            bundleId: bundleId,
            appAttest: [
                "mode": "attest",
                "keyId": keyId,
                "challengeToken": activeChallenge.challengeToken,
                "attestationObject": attestationObject.base64EncodedString(),
            ]
        )
        guard let resolved = Self.resolveSuccess(response, fallbackTopic: bundleId) else {
            throw ApexPushGatewayError.message("Push gateway answered \(response.statusCode).")
        }
        if let attestCert = response.attestCert, !attestCert.isEmpty {
            ApexAppAttestKeychain.save(
                ApexAppAttestCredential(keyId: keyId, attestCert: attestCert),
                account: keychainAccount
            )
        }
        return resolved
    }

    private static func registerClientDataHash(
        challenge: String,
        hostKey: String,
        deviceToken: String,
        topic: String
    ) -> Data {
        let canonical = "apex-push-register-v1\n\(challenge)\n\(hostKey)\n\(deviceToken)\n\(topic)\n0"
        return Data(SHA256.hash(data: Data(canonical.utf8)))
    }

    private func fetchChallenge() async throws -> ApexAppAttestChallenge {
        var request = URLRequest(url: Self.challengeURL)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = Data("{}".utf8)

        let (data, response): (Data, URLResponse)
        do {
            (data, response) = try await Self.session.data(for: request)
        } catch {
            throw ApexPushGatewayError.message("Could not reach push gateway.")
        }
        guard let http = response as? HTTPURLResponse else {
            throw ApexPushGatewayError.message("Invalid push gateway response.")
        }
        if http.statusCode == 404 {
            throw ApexPushGatewayError.challengeUnavailable
        }
        guard http.statusCode == 200,
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              (json["ok"] as? Bool) == true,
              let challenge = json["challenge"] as? String, !challenge.isEmpty,
              let challengeToken = json["challengeToken"] as? String, !challengeToken.isEmpty else {
            throw ApexPushGatewayError.message("Push gateway challenge answered \(http.statusCode).")
        }
        return ApexAppAttestChallenge(challenge: challenge, challengeToken: challengeToken)
    }

    private func sendUnattestedRegister(
        hostKey: String,
        deviceToken: String,
        bundleId: String
    ) async throws -> ApexPushGatewayGrant {
        let response = try await sendRegister(
            hostKey: hostKey,
            deviceToken: deviceToken,
            bundleId: bundleId,
            appAttest: nil
        )
        guard let resolved = Self.resolveSuccess(response, fallbackTopic: bundleId) else {
            throw ApexPushGatewayError.message("Push gateway answered \(response.statusCode).")
        }
        return resolved
    }

    private func sendRegister(
        hostKey: String,
        deviceToken: String,
        bundleId: String,
        appAttest: [String: Any]?
    ) async throws -> ApexPushGatewayResponse {
        var payload: [String: Any] = [
            "hostKey": hostKey,
            "deviceToken": deviceToken,
            "topic": bundleId,
            "sandbox": false,
        ]
        if let appAttest {
            payload["appAttest"] = appAttest
        }
        guard let body = try? JSONSerialization.data(withJSONObject: payload) else {
            throw ApexPushGatewayError.message("Could not encode push gateway request.")
        }

        var request = URLRequest(url: Self.registerURL)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = body

        let (data, response): (Data, URLResponse)
        do {
            (data, response) = try await Self.session.data(for: request)
        } catch {
            throw ApexPushGatewayError.message("Could not reach push gateway.")
        }
        guard let http = response as? HTTPURLResponse else {
            throw ApexPushGatewayError.message("Invalid push gateway response.")
        }

        let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        let ok = (json?["ok"] as? Bool) == true
        let receipt = ok ? (json?["receipt"] as? String) : nil
        let rawExpiresAt = ok ? (json?["expiresAt"] as? NSNumber) : nil
        let expiresAt: Int64? = {
            guard let rawExpiresAt, CFGetTypeID(rawExpiresAt) != CFBooleanGetTypeID(),
                  let value = Int64(exactly: rawExpiresAt), value > 0 else {
                return nil
            }
            return value
        }()
        let topic = (json?["topic"] as? String).flatMap { Self.supportedPushTopics.contains($0) ? $0 : nil }
        let attestCert = ok ? (json?["attestCert"] as? String) : nil
        let appAttestVerified: Bool? = {
            guard ok,
                  let raw = json?["appAttestVerified"] as? NSNumber,
                  CFGetTypeID(raw) == CFBooleanGetTypeID() else {
                return nil
            }
            return raw.boolValue
        }()
        let errorCode = json?["code"] as? String

        return ApexPushGatewayResponse(
            statusCode: http.statusCode,
            receipt: receipt,
            expiresAt: expiresAt,
            topic: topic,
            attestCert: attestCert,
            appAttestVerified: appAttestVerified,
            errorCode: errorCode
        )
    }

    private static func resolveSuccess(
        _ response: ApexPushGatewayResponse,
        fallbackTopic: String
    ) -> ApexPushGatewayGrant? {
        guard response.statusCode == 200,
              let receipt = response.receipt, !receipt.isEmpty,
              let expiresAt = response.expiresAt else {
            return nil
        }
        return ApexPushGatewayGrant(
            receipt: receipt,
            expiresAt: expiresAt,
            topic: response.topic ?? fallbackTopic,
            appAttestVerified: response.appAttestVerified
        )
    }
}

/// Handles direct native HTTPS registration with the stateless APNs push gateway,
/// pinning the sealed iOS bundle topic, attaching Apple App Attest proofs on physical
/// devices, and bypassing WKWebView CORS.
@objc(ApexPushGatewayPlugin)
public class ApexPushGatewayPlugin: CAPPlugin, CAPBridgedPlugin {
    public let identifier = "ApexPushGatewayPlugin"
    public let jsName = "ApexPushGateway"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "registerPushGateway", returnType: CAPPluginReturnPromise),
    ]

    private static let pushGatewayBase = "https://push.apexdeck.ai"
    private static let supportedPushTopics: Set<String> = [
        "dev.apexdeck.phone",
        "dev.apexdeck.phone.nightly",
    ]

    private static func isLowerHex(_ value: String) -> Bool {
        !value.isEmpty && value.unicodeScalars.allSatisfy { scalar in
            (scalar.value >= 48 && scalar.value <= 57) || (scalar.value >= 97 && scalar.value <= 102)
        }
    }

    @objc func registerPushGateway(_ call: CAPPluginCall) {
        let bundleId = Bundle.main.bundleIdentifier ?? ""
        guard Self.supportedPushTopics.contains(bundleId) else {
            call.reject("This app bundle is not eligible for push gateway registration.")
            return
        }
        let hostKey = (call.getString("hostKey") ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard hostKey.count == 64, Self.isLowerHex(hostKey) else {
            call.reject("Invalid host push key.")
            return
        }
        let deviceToken = (call.getString("deviceToken") ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard (32...200).contains(deviceToken.count), Self.isLowerHex(deviceToken) else {
            call.reject("Invalid APNs device token.")
            return
        }
        if let rawGateway = call.getString("gatewayUrl") {
            let trimmed = rawGateway.trimmingCharacters(in: .whitespacesAndNewlines)
                .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
            guard trimmed == Self.pushGatewayBase else {
                call.reject("Unsupported push gateway URL.")
                return
            }
        }

        Task {
            do {
                let grant = try await ApexAppAttestCoordinator.shared.register(
                    hostKey: hostKey,
                    deviceToken: deviceToken,
                    bundleId: bundleId,
                    gatewayBase: Self.pushGatewayBase
                )
                call.resolve(grant.toPluginResult())
            } catch {
                call.reject(error.localizedDescription)
            }
        }
    }
}

/// Forward the system preference into our web-rendered glass surfaces.
@objc(ApexAppearancePlugin)
public class ApexAppearancePlugin: CAPPlugin, CAPBridgedPlugin {
    public let identifier = "ApexAppearancePlugin"
    public let jsName = "ApexAppearance"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "getTransparency", returnType: CAPPluginReturnPromise)
    ]

    override public func load() {
        NotificationCenter.default.addObserver(self, selector: #selector(transparencyChanged),
            name: UIAccessibility.reduceTransparencyStatusDidChangeNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(transparencyChanged),
            name: UIApplication.didBecomeActiveNotification, object: nil)
    }

    deinit { NotificationCenter.default.removeObserver(self) }

    @objc func getTransparency(_ call: CAPPluginCall) {
        DispatchQueue.main.async { call.resolve(["reduced": UIAccessibility.isReduceTransparencyEnabled]) }
    }

    @objc private func transparencyChanged() {
        DispatchQueue.main.async { [weak self] in
            self?.notifyListeners("transparencyChanged", data: ["reduced": UIAccessibility.isReduceTransparencyEnabled])
        }
    }
}

class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    private var bridgeAppeared = false
    private var pendingLinks: [() -> Void] = []

    func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options connectionOptions: UIScene.ConnectionOptions) {
        guard let windowScene = scene as? UIWindowScene else { return }

        window = UIWindow(windowScene: windowScene)
        let launchScreen = UIViewController()
        launchScreen.view.backgroundColor = UIColor(red: 0.035, green: 0.051, blue: 0.071, alpha: 1)
        window?.rootViewController = launchScreen
        window?.makeKeyAndVisible()

        // The lock draws its cover in this window, so it needs the window before the first frame.
        AppLock.shared.window = window
        NotificationCenter.default.addObserver(self, selector: #selector(appUnlocked),
                                               name: AppLock.didUnlock, object: nil)
        AppLock.shared.started()

        if let response = connectionOptions.notificationResponse,
           response.notification.request.trigger is UNPushNotificationTrigger {
            AlfredQuestionNotifications.shared.didReceive(response: response)
        }
        if containsShareURL(connectionOptions.urlContexts) {
            deliverWhenReady {
                NotificationCenter.default.post(name: ApexShareInboxPlugin.urlReceivedNotification, object: nil)
            }
        }
        SceneDelegateProxy.shared.scene(scene, willConnectTo: session, options: connectionOptions)
    }

    // Capacitor's first navigation performs synchronous WebKit bridge setup.
    // Start it in the active scene after the native unlock sheet has finished.
    @objc private func appUnlocked() {
        DispatchQueue.main.async { [weak self] in self?.startBridgeIfReady() }
    }

    private func startBridgeIfReady() {
        guard let window, AppLock.shared.window === window, !AppLock.shared.locked,
              window.windowScene?.activationState == .foregroundActive,
              !(window.rootViewController is AppBridgeViewController) else { return }
        let bridge = AppBridgeViewController()
        bridge.onFirstAppearance = { [weak self] in
            guard let self else { return }
            self.bridgeAppeared = true
            let links = self.pendingLinks
            self.pendingLinks.removeAll()
            links.forEach { $0() }
        }
        window.rootViewController = bridge
    }

    func scene(_ scene: UIScene, openURLContexts URLContexts: Set<UIOpenURLContext>) {
        let hasShare = containsShareURL(URLContexts)
        deliverWhenReady {
            SceneDelegateProxy.shared.scene(scene, openURLContexts: URLContexts)
            if hasShare {
                NotificationCenter.default.post(name: ApexShareInboxPlugin.urlReceivedNotification, object: nil)
            }
        }
    }

    private func containsShareURL(_ contexts: Set<UIOpenURLContext>) -> Bool {
        let urlTypes = Bundle.main.object(forInfoDictionaryKey: "CFBundleURLTypes") as? [[String: Any]]
        let configuredSchemes = Set((urlTypes ?? [])
            .flatMap { ($0["CFBundleURLSchemes"] as? [String]) ?? [] }
            .map { $0.lowercased() })
        return contexts.contains { context in
            let url = context.url
            guard let scheme = url.scheme?.lowercased(), configuredSchemes.contains(scheme) else { return false }
            return url.host?.lowercased() == "share"
        }
    }

    func scene(_ scene: UIScene, continue userActivity: NSUserActivity) {
        deliverWhenReady { SceneDelegateProxy.shared.scene(scene, continue: userActivity) }
    }

    private func deliverWhenReady(_ deliver: @escaping () -> Void) {
        if bridgeAppeared { deliver() } else { pendingLinks.append(deliver) }
    }

    // MARK: - The app lock. These fire before the app-switcher snapshot and before any prompt could
    // be shown outside the foreground, so the cover is up in time and the asking is left until the
    // app is active again.
    func sceneWillResignActive(_ scene: UIScene) {
        AppLock.shared.willResignActive()
    }

    func sceneDidEnterBackground(_ scene: UIScene) {
        AppLock.shared.didEnterBackground()
    }

    func sceneWillEnterForeground(_ scene: UIScene) {
        AppLock.shared.willEnterForeground()
    }

    func sceneDidBecomeActive(_ scene: UIScene) {
        AppLock.shared.didBecomeActive()
        startBridgeIfReady()
        AlfredQuestionNotifications.shared.deliverWhenUnlocked()
    }

    func sceneDidDisconnect(_ scene: UIScene) {
        bridgeAppeared = false
        pendingLinks.removeAll()
        NotificationCenter.default.removeObserver(self, name: AppLock.didUnlock, object: nil)
        if AppLock.shared.window === window { AppLock.shared.window = nil }
    }
}
