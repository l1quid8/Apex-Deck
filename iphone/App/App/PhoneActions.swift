import UIKit
import EventKit
import Capacitor
#if canImport(AlarmKit)
import AlarmKit
import SwiftUI
#endif

private enum PhoneAction: String {
    case calendar, reminder, alarm

    var label: String {
        switch self {
        case .calendar: return "Calendar event"
        case .reminder: return "Reminder"
        case .alarm: return "Alarm"
        }
    }
}

private struct PhonePlan {
    let kind: PhoneAction
    let title: String
    let date: Date
    let offset: Int

    init?(_ call: CAPPluginCall) {
        guard let kind = PhoneAction(rawValue: call.getString("kind") ?? ""),
              let title = call.getString("title"), !title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              title.utf16.count <= 120, title.rangeOfCharacter(from: .controlCharacters) == nil,
              let stamp = call.getDouble("timestamp"), stamp.isFinite, stamp > 0,
              stamp < 253402300800000, stamp.truncatingRemainder(dividingBy: 60000) == 0,
              let offset = call.getInt("utcOffsetMinutes"), (-840...840).contains(offset) else { return nil }
        self.kind = kind
        self.title = title
        self.date = Date(timeIntervalSince1970: stamp / 1000)
        self.offset = offset
    }

    var current: Bool {
        date > Date() && TimeZone.current.secondsFromGMT(for: date) == offset * 60
    }

    func review(destination: String) -> String {
        let formatter = DateFormatter()
        formatter.dateFormat = "EEE, MMM d yyyy · HH:mm zzz (ZZZZ)"
        let end = kind == .calendar ? "\nto \(formatter.string(from: date.addingTimeInterval(1800)))" : ""
        return "\(title)\n\n\(formatter.string(from: date))\(end)\n\n\(destination)"
    }
}

private enum ResultState: String {
    case waiting, busy, denied, unsupported, invalid, noDestination, cancelled, unknown, saved
}

@objc(PhoneActionsPlugin)
public class PhoneActionsPlugin: CAPPlugin, CAPBridgedPlugin {
    public let identifier = "PhoneActionsPlugin"
    public let jsName = "PhoneActions"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "review", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "capabilities", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "takeShortcut", returnType: CAPPluginReturnPromise)
    ]

    @MainActor private var pending = false

    override public func load() {
        for name in [AlfredLaunch.changed, UIApplication.didBecomeActiveNotification, AppLock.didUnlock] {
            NotificationCenter.default.addObserver(self, selector: #selector(shortcut), name: name, object: nil)
        }
    }

    deinit { NotificationCenter.default.removeObserver(self) }

    @objc private func shortcut() {
        notifyListeners("shortcut", data: [:])
    }

    @objc func takeShortcut(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            guard PhoneAvailability.active, let route = AlfredLaunch.consume() else { call.resolve(); return }
            call.resolve(["route": route])
        }
    }

    @objc func capabilities(_ call: CAPPluginCall) {
        var alarms = false
        #if canImport(AlarmKit)
        if #available(iOS 26.0, *) { alarms = true }
        #endif
        call.resolve(["alarm": alarms])
    }

    @objc func review(_ call: CAPPluginCall) {
        Task { @MainActor in
            guard !pending else { call.resolve(["state": ResultState.busy.rawValue]); return }
            guard let plan = PhonePlan(call) else { call.resolve(["state": ResultState.invalid.rawValue]); return }
            pending = true
            defer { pending = false }
            let result = await perform(plan)
            call.resolve(["state": result.rawValue])
        }
    }

    @MainActor private func confirm(_ plan: PhonePlan, destination: String) async -> ResultState? {
        guard PhoneAvailability.active, let owner = bridge?.viewController, owner.viewIfLoaded?.window != nil,
              owner.presentedViewController == nil else { return .waiting }
        guard plan.current else { return .invalid }
        return await withCheckedContinuation { continuation in
            let alert = UIAlertController(title: "Save \(plan.kind.label.lowercased())?",
                                          message: plan.review(destination: destination), preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: "Cancel", style: .cancel) { _ in
                continuation.resume(returning: .cancelled)
            })
            alert.addAction(UIAlertAction(title: "Save", style: .default) { _ in
                continuation.resume(returning: nil)
            })
            owner.present(alert, animated: true)
        }
    }

    @MainActor private func perform(_ plan: PhonePlan) async -> ResultState {
        guard PhoneAvailability.active else { return .waiting }
        guard plan.current else { return .invalid }
        if plan.kind == .alarm {
            #if canImport(AlarmKit)
            if #available(iOS 26.0, *) { return await alarm(plan) }
            #endif
            return .unsupported
        }

        let store = EKEventStore()
        let type: EKEntityType = plan.kind == .calendar ? .event : .reminder
        do {
            if EKEventStore.authorizationStatus(for: type) != .fullAccess {
                let granted = try await (type == .event ? store.requestFullAccessToEvents() : store.requestFullAccessToReminders())
                guard granted else { return .denied }
            }
        } catch {
            return .denied
        }
        guard PhoneAvailability.active else { return .waiting }
        guard EKEventStore.authorizationStatus(for: type) == .fullAccess else { return .denied }
        let destination = type == .event ? store.defaultCalendarForNewEvents : store.defaultCalendarForNewReminders()
        guard let calendar = destination, calendar.allowsContentModifications, let account = calendar.source else { return .noDestination }
        let id = calendar.calendarIdentifier
        let label = "\(account.title) · \(calendar.title)"
        if let failure = await confirm(plan, destination: label) { return failure }
        guard PhoneAvailability.active else { return .waiting }
        guard plan.current else { return .invalid }
        guard EKEventStore.authorizationStatus(for: type) == .fullAccess else { return .denied }
        guard let latest = store.calendar(withIdentifier: id), latest.allowsContentModifications,
              let source = latest.source, "\(source.title) · \(latest.title)" == label else { return .noDestination }
        do {
            if type == .event {
                let event = EKEvent(eventStore: store)
                event.title = plan.title
                event.startDate = plan.date
                event.endDate = plan.date.addingTimeInterval(1800)
                event.calendar = latest
                try store.save(event, span: .thisEvent, commit: true)
                let reader = EKEventStore()
                guard let itemID = event.eventIdentifier, let saved = reader.event(withIdentifier: itemID),
                      saved.calendar?.calendarIdentifier == id, saved.title == plan.title, saved.startDate == plan.date,
                      saved.endDate == plan.date.addingTimeInterval(1800) else { return .unknown }
            } else {
                let item = EKReminder(eventStore: store)
                item.title = plan.title
                item.calendar = latest
                var clock = Calendar(identifier: .gregorian)
                clock.timeZone = .current
                let parts = clock.dateComponents([.calendar, .timeZone, .year, .month, .day, .hour, .minute], from: plan.date)
                item.startDateComponents = parts
                item.dueDateComponents = parts
                item.addAlarm(EKAlarm(absoluteDate: plan.date))
                try store.save(item, commit: true)
                let reader = EKEventStore()
                guard let saved = reader.calendarItem(withIdentifier: item.calendarItemIdentifier) as? EKReminder,
                      saved.calendar?.calendarIdentifier == id, saved.title == plan.title,
                      let due = saved.dueDateComponents, clock.date(from: due) == plan.date,
                      saved.alarms?.contains(where: { $0.absoluteDate == plan.date }) == true else { return .unknown }
            }
            return .saved
        } catch {
            return .unknown
        }
    }

    #if canImport(AlarmKit)
    @available(iOS 26.0, *)
    private struct Metadata: AlarmMetadata {}

    @available(iOS 26.0, *)
    @MainActor private func alarm(_ plan: PhonePlan) async -> ResultState {
        let manager = AlarmManager.shared
        do {
            guard try await manager.requestAuthorization() == .authorized else { return .denied }
        } catch {
            return .denied
        }
        if let failure = await confirm(plan, destination: "One-time alarm on this iPhone") { return failure }
        guard PhoneAvailability.active else { return .waiting }
        guard plan.current else { return .invalid }
        guard manager.authorizationState == .authorized else { return .denied }
        let id = UUID()
        let title = LocalizedStringResource("\(plan.title)")
        let alert: AlarmPresentation.Alert
        if #available(iOS 26.1, *) {
            alert = AlarmPresentation.Alert(title: title)
        } else {
            let stop = AlarmButton(text: "Stop", textColor: .white, systemImageName: "stop.fill")
            alert = AlarmPresentation.Alert(title: title, stopButton: stop)
        }
        let attributes = AlarmAttributes<Metadata>(presentation: AlarmPresentation(alert: alert), tintColor: .mint)
        let schedule = Alarm.Schedule.fixed(plan.date)
        do {
            let saved = try await manager.schedule(id: id, configuration: .alarm(schedule: schedule, attributes: attributes))
            guard saved.id == id, try manager.alarms.contains(where: {
                $0.id == id && $0.schedule == schedule && $0.state == .scheduled
            }) else { return .unknown }
            return .saved
        } catch {
            return .unknown
        }
    }
    #endif
}
