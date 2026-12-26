import AVFoundation
import UIKit
import WebKit
import Capacitor

@MainActor
enum PhoneAvailability {
    static var unlocked: Bool {
        UIApplication.shared.isProtectedDataAvailable && !AppLock.shared.locked
    }

    static var active: Bool {
        unlocked && UIApplication.shared.applicationState == .active
    }
}

@objc(CallScreenPlugin)
public class CallScreenPlugin: CAPPlugin, CAPBridgedPlugin {
    public let identifier = "CallScreenPlugin"
    public let jsName = "CallScreen"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "keepAwake", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "available", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "restoreCapture", returnType: CAPPluginReturnPromise)
    ]
    private var interrupted = false
    private var generation = 0
    private var calling = false

    override public func load() {
        let center = NotificationCenter.default
        for event in [UIApplication.didEnterBackgroundNotification, UIApplication.didBecomeActiveNotification,
                      UIApplication.protectedDataWillBecomeUnavailableNotification, UIApplication.protectedDataDidBecomeAvailableNotification,
                      AppLock.didUnlock, Notification.Name("ApexGeneratedCardsLocked"),
                      AVAudioSession.interruptionNotification, AVAudioSession.routeChangeNotification,
                      AVAudioSession.mediaServicesWereResetNotification] {
            center.addObserver(self, selector: #selector(received(_:)), name: event, object: nil)
        }
    }

    deinit { NotificationCenter.default.removeObserver(self) }

    @objc private func received(_ event: Notification) {
        DispatchQueue.main.async { [weak self] in self?.apply(event) }
    }

    @MainActor private func apply(_ event: Notification) {
        let signal: String
        switch event.name {
        case UIApplication.didEnterBackgroundNotification:
            signal = "background"
        case UIApplication.protectedDataWillBecomeUnavailableNotification, Notification.Name("ApexGeneratedCardsLocked"):
            signal = "locked"
        case AVAudioSession.interruptionNotification:
            guard let raw = event.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
                  let type = AVAudioSession.InterruptionType(rawValue: raw) else { return }
            interrupted = type == .began
            signal = interrupted ? "interrupt" : "interruptionEnded"
        case AVAudioSession.routeChangeNotification:
            guard calling, let raw = event.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt,
                  let reason = AVAudioSession.RouteChangeReason(rawValue: raw),
                  reason == .oldDeviceUnavailable || reason == .newDeviceAvailable else { return }
            signal = "deviceChanged"
        case AVAudioSession.mediaServicesWereResetNotification:
            interrupted = false
            signal = "deviceChanged"
        default:
            guard PhoneAvailability.active else { return }
            signal = "foreground"
        }
        if signal != "foreground" && signal != "interruptionEnded" {
            generation += 1
            UIApplication.shared.isIdleTimerDisabled = false
            if calling, let webView = bridge?.webView, webView.microphoneCaptureState != .none {
                webView.setMicrophoneCaptureState(signal == "background" ? .muted : .none, completionHandler: nil)
            }
        }
        notifyListeners("callEvent", data: ["event": signal])
    }

    @objc func available(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            call.resolve(["available": PhoneAvailability.active && !self.interrupted])
        }
    }

    @objc func restoreCapture(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            guard PhoneAvailability.active, self.calling, !self.interrupted, let view = self.bridge?.webView,
                  view.microphoneCaptureState != .none else { call.resolve(["restored": false]); return }
            let current = self.generation
            view.setMicrophoneCaptureState(.active) {
                guard PhoneAvailability.active, self.calling, !self.interrupted, current == self.generation else {
                    view.setMicrophoneCaptureState(.none, completionHandler: nil)
                    call.resolve(["restored": false])
                    return
                }
                call.resolve(["restored": view.microphoneCaptureState == .active])
            }
        }
    }

    @objc func keepAwake(_ call: CAPPluginCall) {
        let on = call.getBool("on") ?? false
        let calling = call.getBool("calling") ?? on
        DispatchQueue.main.async {
            if self.calling && !calling { self.generation += 1 }
            self.calling = calling
            UIApplication.shared.isIdleTimerDisabled = on && PhoneAvailability.active
            call.resolve()
        }
    }
}
