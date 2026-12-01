import UIKit
import Capacitor
import ApexRemote

/// Registers the app's own native plugins, which the Capacitor CLI doesn't
/// discover because they aren't npm packages.
class AppBridgeViewController: MainViewController {
    var onFirstAppearance: (() -> Void)?

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        // Capacitor has just delivered cold-launch URLs to its plugins.
        onFirstAppearance?()
        onFirstAppearance = nil
    }

    override func capacitorDidLoad() {
        super.capacitorDidLoad()
        bridge?.registerPluginInstance(ApexRemotePlugin())
        bridge?.registerPluginInstance(ApexSshPlugin())
        bridge?.registerPluginInstance(ApexScannerPlugin())
        bridge?.registerPluginInstance(ApexAppearancePlugin())
        bridge?.registerPluginInstance(ApexAppInfoPlugin())
        bridge?.registerPluginInstance(AppLockPlugin())
        bridge?.registerPluginInstance(ApexGeneratedCardsPlugin())
        if let bridge { AlfredQuestionNotifications.shared.attach(to: bridge.notificationRouter) }
    }
}

/// Exposes the sealed iOS bundle identity (bundle ID, channel, URL scheme, push topic) to JS.
@objc(ApexAppInfoPlugin)
public class ApexAppInfoPlugin: CAPPlugin, CAPBridgedPlugin {
    public let identifier = "ApexAppInfoPlugin"
    public let jsName = "ApexAppInfo"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "getInfo", returnType: CAPPluginReturnPromise)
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
                                               name: Notification.Name("ApexGeneratedCardsUnlocked"), object: nil)
        AppLock.shared.started()

        if let response = connectionOptions.notificationResponse,
           response.notification.request.trigger is UNPushNotificationTrigger {
            AlfredQuestionNotifications.shared.didReceive(response: response)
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
        deliverWhenReady { SceneDelegateProxy.shared.scene(scene, openURLContexts: URLContexts) }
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
        NotificationCenter.default.removeObserver(self, name: Notification.Name("ApexGeneratedCardsUnlocked"), object: nil)
        if AppLock.shared.window === window { AppLock.shared.window = nil }
    }
}
