import AVFoundation
import Capacitor
import Speech

/// The app's own view controller, so app-local plugins get registered.
class MainViewController: CAPBridgeViewController {
    override open func capacitorDidLoad() {
        bridge?.registerPluginInstance(SpeechRecognitionPlugin())
        bridge?.registerPluginInstance(CallScreenPlugin())
    }
}

/// Speech to text on the iPhone for the assistant's voice call. Same calls as
/// the community plugin the web code expects: available, requestPermissions,
/// start (with "partialResults" events) and stop. Audio never leaves the phone
/// unless iOS needs its own server for the language; only text goes to the assistant.
@objc(SpeechRecognitionPlugin)
public class SpeechRecognitionPlugin: CAPPlugin, CAPBridgedPlugin {
    public let identifier = "SpeechRecognitionPlugin"
    public let jsName = "SpeechRecognition"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "available", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "requestPermissions", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "start", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "stop", returnType: CAPPluginReturnPromise),
    ]

    private let engine = AVAudioEngine()
    private var sessionId: UInt64 = 0
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var task: SFSpeechRecognitionTask?
    private var pending: CAPPluginCall?
    private var latest = ""
    private var stopping = false
    private var stopTimer: DispatchWorkItem?

    private static func isIgnorableError(_ error: Error) -> Bool {
        let code = (error as NSError).code
        return code == 203 || code == 216 || code == 301 || code == 1110
    }

    @objc func available(_ call: CAPPluginCall) {
        call.resolve(["available": SFSpeechRecognizer()?.isAvailable ?? false])
    }

    @objc override public func requestPermissions(_ call: CAPPluginCall) {
        SFSpeechRecognizer.requestAuthorization { status in
            AVAudioSession.sharedInstance().requestRecordPermission { mic in
                let ok = status == .authorized && mic
                call.resolve(["speechRecognition": ok ? "granted" : "denied"])
            }
        }
    }

    @objc func start(_ call: CAPPluginCall) {
        DispatchQueue.main.async { self.begin(call) }
    }

    private func begin(_ call: CAPPluginCall) {
        settle(deactivateAudio: false)
        sessionId &+= 1
        let activeSession = sessionId
        let language = call.getString("language") ?? "en-US"
        guard let recognizer = SFSpeechRecognizer(locale: Locale(identifier: language)), recognizer.isAvailable else {
            teardown(deactivateAudio: true)
            call.reject("Speech recognition isn't available right now.")
            return
        }
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playAndRecord, mode: .measurement, options: [.duckOthers, .defaultToSpeaker])
            try session.setActive(true, options: .notifyOthersOnDeactivation)
            let input = engine.inputNode
            let format = input.outputFormat(forBus: 0)
            guard format.sampleRate > 0 && format.channelCount > 0 else {
                teardown(deactivateAudio: true)
                call.reject("Microphone audio isn't ready right now.")
                return
            }
            let request = SFSpeechAudioBufferRecognitionRequest()
            request.shouldReportPartialResults = true
            self.request = request
            latest = ""
            stopping = false
            input.removeTap(onBus: 0)
            input.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in
                request.append(buffer)
            }
            engine.prepare()
            try engine.start()
            pending = call
            task = recognizer.recognitionTask(with: request) { [weak self] result, error in
                DispatchQueue.main.async {
                    guard let self = self, self.sessionId == activeSession else { return }
                    if let result = result {
                        let text = result.bestTranscription.formattedString.trimmingCharacters(in: .whitespacesAndNewlines)
                        if !text.isEmpty {
                            self.latest = text
                            self.notifyListeners("partialResults", data: ["matches": [text]])
                        }
                        if result.isFinal {
                            self.settle(deactivateAudio: true)
                            return
                        }
                    }
                    if let error = error {
                        if self.stopping || !self.latest.isEmpty || Self.isIgnorableError(error) {
                            self.settle(deactivateAudio: true)
                        } else {
                            self.fail("Speech recognition stopped: \(error.localizedDescription)")
                        }
                    }
                }
            }
        } catch {
            teardown(deactivateAudio: true)
            call.reject("Couldn't start listening: \(error.localizedDescription)")
        }
    }

    @objc func stop(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            if self.pending == nil || self.stopping {
                self.settle(deactivateAudio: true)
                call.resolve()
                return
            }
            let activeSession = self.sessionId
            self.stopping = true
            if self.engine.isRunning { self.engine.stop() }
            self.engine.inputNode.removeTap(onBus: 0)
            self.request?.endAudio()
            call.resolve()
            self.stopTimer?.cancel()
            let timer = DispatchWorkItem { [weak self] in
                guard let self = self, self.sessionId == activeSession else { return }
                self.settle(deactivateAudio: true)
            }
            self.stopTimer = timer
            DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(350), execute: timer)
        }
    }

    /// Answer the open `start` call with what was heard, once.
    private func settle(deactivateAudio: Bool) {
        let text = latest
        let call = pending
        pending = nil
        latest = ""
        teardown(deactivateAudio: deactivateAudio)
        if let call = call {
            call.resolve(["matches": text.isEmpty ? [] : [text]])
        }
    }

    private func fail(_ message: String) {
        let call = pending
        pending = nil
        latest = ""
        teardown(deactivateAudio: true)
        call?.reject(message)
    }

    private func teardown(deactivateAudio: Bool) {
        sessionId &+= 1
        stopTimer?.cancel()
        stopTimer = nil
        stopping = false
        if engine.isRunning { engine.stop() }
        engine.inputNode.removeTap(onBus: 0)
        request?.endAudio()
        task?.cancel()
        task = nil
        request = nil
        if deactivateAudio {
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        }
    }
}
