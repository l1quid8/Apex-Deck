import AppIntents
import Foundation

enum AlfredLaunch {
    static let changed = Notification.Name("AlfredLaunch")
    @MainActor private static var pending: String?

    @MainActor static func request(_ route: String) {
        pending = route
        NotificationCenter.default.post(name: changed, object: nil)
    }

    @MainActor static func consume() -> String? {
        defer { pending = nil }
        return pending
    }
}

struct OpenAlfred: AppIntent {
    static var title: LocalizedStringResource = "Open Alfred"
    static var openAppWhenRun: Bool { true }
    @available(iOS 26.0, *)
    static var supportedModes: IntentModes { .foreground }
    @MainActor func perform() async throws -> some IntentResult {
        AlfredLaunch.request("alfred")
        return .result()
    }
}

struct ReviewPhoneAction: AppIntent {
    static var title: LocalizedStringResource = "Review an iPhone action"
    static var openAppWhenRun: Bool { true }
    @available(iOS 26.0, *)
    static var supportedModes: IntentModes { .foreground }
    @MainActor func perform() async throws -> some IntentResult {
        AlfredLaunch.request("actions")
        return .result()
    }
}

struct AlfredShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(intent: OpenAlfred(), phrases: ["Open Alfred in \(.applicationName)"],
                    shortTitle: "Open Alfred", systemImageName: "bubble.left")
        AppShortcut(intent: ReviewPhoneAction(), phrases: ["Plan my day with \(.applicationName)"],
                    shortTitle: "iPhone actions", systemImageName: "calendar.badge.plus")
    }
}
