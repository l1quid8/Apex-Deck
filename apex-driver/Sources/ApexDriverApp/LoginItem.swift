import AppKit
import Carbon.HIToolbox
import ServiceManagement

enum LoginItemStatus: Equatable, Sendable {
    case enabled
    case disabled
    case requiresApproval
    case unavailable
}

protocol LoginItemService {
    var status: LoginItemStatus { get }
    func register() throws
    func unregister() throws
    func openSettings()
}

struct MainAppLoginItem: LoginItemService {
    private var isBundledApp: Bool {
        // A dev build is replaced on every save and needs its dev backend; never register it.
        !DriverBuild.dev && Bundle.main.bundleURL.pathExtension == "app" && Bundle.main.bundleIdentifier != nil
    }

    var status: LoginItemStatus {
        guard isBundledApp else { return .unavailable }
        switch SMAppService.mainApp.status {
        case .enabled: return .enabled
        case .notRegistered: return .disabled
        case .requiresApproval: return .requiresApproval
        case .notFound: return .unavailable
        @unknown default: return .unavailable
        }
    }

    func register() throws {
        guard isBundledApp else { throw CocoaError(.fileNoSuchFile) }
        try SMAppService.mainApp.register()
    }

    func unregister() throws {
        guard isBundledApp else { throw CocoaError(.fileNoSuchFile) }
        try SMAppService.mainApp.unregister()
    }

    func openSettings() {
        SMAppService.openSystemSettingsLoginItems()
    }
}

enum LoginItemToggleResult: Equatable, Sendable {
    case enabled
    case disabled
    case requiresApproval
    case failedToEnable
    case failedToDisable
    case unavailable
}

struct LoginItemManager {
    private let service: any LoginItemService

    init(service: any LoginItemService = MainAppLoginItem()) {
        self.service = service
    }

    var status: LoginItemStatus { service.status }

    func toggle() -> LoginItemToggleResult {
        switch service.status {
        case .disabled:
            return enable()
        case .enabled, .requiresApproval:
            return disable()
        case .unavailable:
            return .unavailable
        }
    }

    func enable() -> LoginItemToggleResult {
        guard service.status != .unavailable else { return .unavailable }
        do {
            try service.register()
        } catch {
            // Check live status below: already-registered or approval-required
            // errors leave a meaningful state we should honor.
        }
        switch service.status {
        case .enabled:
            return .enabled
        case .requiresApproval:
            service.openSettings()
            return .requiresApproval
        case .disabled, .unavailable:
            return .failedToEnable
        }
    }

    func disable() -> LoginItemToggleResult {
        guard service.status != .unavailable else { return .unavailable }
        do {
            try service.unregister()
        } catch {
            // Check live status below: job-not-found leaves .disabled.
        }
        return service.status == .disabled ? .disabled : .failedToDisable
    }

    func openSettings() {
        service.openSettings()
    }

    /// Detect when macOS launched ApexDriver automatically as a Login Item
    /// (or via an explicit `--background` flag) so it stays idle in the menu bar
    /// instead of opening the consent sheet on login.
    static func isBackgroundLaunch(appleEvent: NSAppleEventDescriptor?, arguments: [String]) -> Bool {
        if arguments.contains("--background") { return true }
        guard let event = appleEvent, event.eventID == AEEventID(kAEOpenApplication) else {
            return false
        }
        guard let prop = event.paramDescriptor(forKeyword: AEKeyword(keyAEPropData))?.enumCodeValue else {
            return false
        }
        return prop == DescType(keyAELaunchedAsLogInItem) || prop == DescType(keyAELaunchedAsServiceItem)
    }
}
