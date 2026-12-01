import Capacitor
import UIKit
import UserNotifications

/// Keep the normal Capacitor response (including its action ID) until the same
/// foreground, unlocked app that owns the paired connection can verify the question.
final class AlfredQuestionNotifications: NSObject, NotificationHandlerProtocol {
    static let shared = AlfredQuestionNotifications()

    private weak var downstream: NotificationHandlerProtocol?
    private var waiting: [UNNotificationResponse] = []
    private var seen: [String] = []

    override private init() {
        super.init()
        NotificationCenter.default.addObserver(self, selector: #selector(deliverWhenUnlocked),
                                               name: AppLock.didUnlock, object: nil)
    }

    static func registerCategories() {
        let options: UNNotificationActionOptions = [.foreground, .authenticationRequired]
        let open = UNNotificationAction(identifier: "apex.question.open", title: "Reply in chat", options: options)
        func category(_ id: String, choices: [String]) -> UNNotificationCategory {
            let actions = choices.enumerated().map { index, title in
                UNNotificationAction(identifier: "apex.question.choice.\(index)", title: title, options: options)
            }
            return UNNotificationCategory(identifier: id, actions: actions + [open], intentIdentifiers: [], options: [])
        }
        var categories = [category("apex.question.open", choices: []),
                          category("apex.question.restart", choices: ["Restart now", "Tonight at 11 PM"])]
        for count in 1...3 {
            categories.append(category("apex.question.choices.\(count)", choices: (1...count).map { "Choose \($0)" }))
        }
        let saved = Set(categories)
        let center = UNUserNotificationCenter.current()
        center.getNotificationCategories { existing in
            let other = existing.filter { !$0.identifier.hasPrefix("apex.question.") }
            center.setNotificationCategories(saved.union(other))
        }
    }

    func attach(to router: NotificationRouter) {
        guard let handler = router.pushNotificationHandler, handler !== self else { return }
        downstream = handler
        router.pushNotificationHandler = self
        deliverWhenUnlocked()
    }

    func willPresent(notification: UNNotification) -> UNNotificationPresentationOptions {
        downstream?.willPresent(notification: notification) ?? []
    }

    func didReceive(response: UNNotificationResponse) {
        // iOS may deliver the same tap via both its new scene and the notification delegate.
        DispatchQueue.main.async {
            let key = response.notification.request.identifier + ":" + response.actionIdentifier
            guard !self.seen.contains(key) else { return }
            self.seen.append(key)
            if self.seen.count > 128 { self.seen.removeFirst() }
            self.waiting.append(response)
            self.deliverWhenUnlocked()
        }
    }

    @objc func deliverWhenUnlocked() {
        guard let downstream, !AppLock.shared.locked,
              AppLock.shared.window?.windowScene?.activationState == .foregroundActive else { return }
        let responses = waiting
        waiting.removeAll()
        for response in responses {
            downstream.didReceive(response: response)
        }
    }
}
