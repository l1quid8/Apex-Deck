import Capacitor
import Citadel
import Foundation
import LocalAuthentication
import NIOCore
import UIKit

/// Native-only. Never register a handle for this session in ApexSshPlugin.
/// Native account selection supplies the installation, trusted pins and a freshly unlocked credential.
@MainActor
final class AlfredHomeSignIn {
    private typealias Exchange = AlfredHomeExchange
    private typealias Failure = Exchange.Failure

    @MainActor
    final class Approval {
        private var intent: AlfredHomeExchange.Intent?
        private weak var owner: AlfredHomeSignIn?

        fileprivate init(_ intent: AlfredHomeExchange.Intent, owner: AlfredHomeSignIn) {
            self.intent = intent
            self.owner = owner
        }

        func consume() throws -> AlfredHomeExchange.Intent {
            guard let decision = intent, let owner else { throw Failure.invalid }
            intent = nil
            try owner.requireLive()
            try decision.requireFresh(now: AlfredHomeSignIn.now)
            return decision
        }
    }

    private enum Phase {
        case greeting, offer(Exchange), asking, receipt(Exchange, Exchange.Expected), accepted(Exchange.Receipt), closed
    }

    private let bridge: CAPBridgeProtocol
    private let unlocked: () -> Bool
    private let pins: Exchange.Pins
    private let saved: Exchange.Expected?
    private let client: SSHClient
    private let check: HostKeyCheck
    private let started = ContinuousClock.now
    private var phase = Phase.greeting
    private var alert: UIAlertController?
    private var visibleFrame: CGRect?
    private var auth: LAContext?
    private var timer: Task<Void, Never>?
    private var authorization: Task<Void, Never>?
    private static var now: UInt64 { UInt64(max(0, Date().timeIntervalSince1970 * 1000)) }

    private init(bridge: CAPBridgeProtocol, unlocked: @escaping () -> Bool,
                 pins: Exchange.Pins, saved: Exchange.Expected?, client: SSHClient, check: HostKeyCheck) {
        self.bridge = bridge
        self.unlocked = unlocked
        self.pins = pins
        self.saved = saved
        self.client = client
        self.check = check
    }

    static func verify(host: String, port: Int, authentication: SSHAuthenticationMethod,
                       pins: AlfredHomeExchange.Pins, installation: AlfredHomeExchange.Installation,
                       bridge: CAPBridgeProtocol,
                       appUnlocked: @escaping () -> Bool) async throws -> AlfredHomeExchange.Receipt {
        // Even a confirmed adoption needs fresh proof of the live pairing on a new login.
        let saved = try AlfredEnrollmentIdentity.savedHome(pins, bridge: bridge, appUnlocked: appUnlocked)?.expected
        let check = HostKeyCheck(known: pins.fingerprint)
        let client = try await SSHClient.connect(host: host, port: port, authenticationMethod: authentication,
                                                  hostKeyValidator: .custom(check), reconnect: .never,
                                                  connectTimeout: .seconds(20))
        let session = AlfredHomeSignIn(bridge: bridge, unlocked: appUnlocked, pins: pins,
                                       saved: saved, client: client, check: check)
        defer { session.close() }
        try session.requireLive()
        try await withTaskCancellationHandler(operation: { try await session.run(installation: installation) },
                                              onCancel: { Task { @MainActor in session.close() } })
        try Task.checkCancellation()
        guard case .accepted(let receipt) = session.phase else { throw Failure.disconnected }
        return receipt
    }

    private func requireLive() throws {
        if case .closed = phase { throw Failure.disconnected }
        try Task.checkCancellation()
        guard client.isConnected, !check.changed, check.seen == pins.fingerprint,
              started.duration(to: .now) < .seconds(600),
              UIApplication.shared.applicationState == .active,
              UIApplication.shared.isProtectedDataAvailable, unlocked()
        else { throw Failure.disconnected }
    }

    private func close() {
        if case .closed = phase { return }
        phase = .closed
        timer?.cancel()
        authorization?.cancel()
        alert?.dismiss(animated: false)
        alert = nil
        auth?.invalidate()
        auth = nil
        Task { [client] in try? await client.close() }
    }

    private func deadline(_ seconds: Int) {
        timer?.cancel()
        timer = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(seconds)) } catch { return }
            self?.close()
        }
    }

    private func run(installation: Exchange.Installation) async throws {
        let center = NotificationCenter.default
        let observers = [UIApplication.willResignActiveNotification,
                         UIApplication.didEnterBackgroundNotification,
                         UIApplication.protectedDataWillBecomeUnavailableNotification].map { name in
            center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated {
                    // The OS biometric sheet can temporarily take focus.
                    if name == UIApplication.willResignActiveNotification, self?.auth != nil { return }
                    self?.close()
                }
            }
        }
        defer { observers.forEach { center.removeObserver($0) } }
        client.onDisconnect { [weak self] in Task { @MainActor in self?.close() } }
        deadline(10)
        do {
            try await client.withExec(pins.command(for: installation)) { inbound, outbound in
                // Citadel awaits channel close before propagating errors.
                // Revoke the button and biometric callback first, even if
                // the underlying SSH connection remains open.
                var completed = false
                defer { if !completed { self.close() } }
                var line = Data()
                for try await piece in inbound {
                    guard case .stdout(let bytes) = piece else { throw Failure.invalid }
                    for byte in bytes.readableBytesView {
                        guard line.count < Exchange.limit else { throw Failure.invalid }
                        if byte == 10 {
                            try await self.receive(line, output: outbound)
                            line.removeAll(keepingCapacity: true)
                            if case .accepted = self.phase {
                                completed = true
                                return
                            }
                        } else { line.append(byte) }
                    }
                }
                throw Failure.disconnected
            }
        } catch {
            // Citadel can throw closing a completed exec. Only a verified
            // session-bound receipt may count as success.
            guard case .accepted = phase else { throw error }
        }
        guard case .accepted = phase else { throw Failure.disconnected }
    }

    private func receive(_ line: Data, output: TTYStdinWriter) async throws {
        try requireLive()
        switch phase {
        case .greeting:
            let exchange = try Exchange(pins: pins, greeting: line, recovering: saved != nil)
            if let saved { phase = .receipt(exchange, saved) } else { phase = .offer(exchange) }
            try await output.write(ByteBuffer(bytes: exchange.request + [10]))
            deadline(10)
        case .offer(let exchange):
            let intent = try exchange.intent(line, now: Self.now)
            phase = .asking
            deadline(600)
            try present(intent, exchange: exchange, output: output)
            // Keep reading during the prompt so EOF or an unexpected frame
            // also invalidates a biometric check already in progress.
        case .receipt(let exchange, let expected):
            let result = try exchange.accept(line, expected: expected)
            let receipt = try AlfredEnrollmentIdentity.confirmHome(result, pins: pins, bridge: bridge, appUnlocked: unlocked)
            try requireLive()
            phase = .accepted(receipt)
        default:
            throw Failure.invalid
        }
    }

    private func present(_ intent: Exchange.Intent, exchange: Exchange, output: TTYStdinWriter) throws {
        guard try AlfredEnrollmentIdentity.savedHome(pins, bridge: bridge, appUnlocked: unlocked) == nil,
              let presenter = bridge.viewController, presenter.presentedViewController == nil,
              presenter.viewIfLoaded?.window?.isKeyWindow == true else { throw Failure.invalid }
        let sheet = UIAlertController(title: intent.title, message: intent.summary, preferredStyle: .alert)
        let trust = UIAlertAction(title: intent.button, style: .default) { [weak self, weak sheet] button in
            guard let self, let sheet, self.alert === sheet, button.isEnabled,
                  sheet.view.frame == self.visibleFrame,
                  sheet.title == intent.title, sheet.message == intent.summary, button.title == intent.button
            else { self?.close(); return }
            self.alert = nil
            self.authenticate(intent, exchange: exchange, output: output)
        }
        trust.isEnabled = false
        sheet.addAction(UIAlertAction(title: "Cancel", style: .cancel) { [weak self] _ in self?.close() })
        sheet.addAction(trust)
        alert = sheet
        presenter.present(sheet, animated: true) { [weak self, weak sheet] in
            // Start timing only once presentation has finished.
            Task { @MainActor in
                guard let self, let sheet else { return }
                let bounds = sheet.view.frame
                let ready = ContinuousClock.now.advanced(by: .milliseconds(500))
                while self.alert === sheet {
                    guard sheet.presentingViewController === presenter,
                          sheet.view.window?.isKeyWindow == true, sheet.view.frame == bounds,
                          sheet.title == intent.title, sheet.message == intent.summary,
                          trust.title == intent.button, (try? self.requireLive()) != nil
                    else { self.close(); return }
                    if !trust.isEnabled, ContinuousClock.now >= ready {
                        self.visibleFrame = bounds
                        trust.isEnabled = true
                    }
                    do { try await Task.sleep(for: .milliseconds(100)) } catch { self.close(); return }
                }
            }
        }
    }

    private func authenticate(_ intent: Exchange.Intent, exchange: Exchange, output: TTYStdinWriter) {
        authorization = Task {
            do {
                try requireLive()
                let context = LAContext()
                auth = context
                context.touchIDAuthenticationAllowableReuseDuration = 0
                guard try await context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics,
                                                       localizedReason: intent.summary) else { throw Failure.invalid }
                guard case .asking = phase, auth === context else { throw Failure.disconnected }
                auth = nil
                let (proof, expected) = try AlfredEnrollmentIdentity.approveHome(
                    Approval(intent, owner: self), bridge: bridge, appUnlocked: unlocked)
                try requireLive()
                try intent.requireFresh(now: Self.now)
                phase = .receipt(exchange, expected)
                deadline(10)
                try await output.write(ByteBuffer(bytes: try JSONEncoder().encode(proof) + [10]))
            } catch { close() }
        }
    }
}
