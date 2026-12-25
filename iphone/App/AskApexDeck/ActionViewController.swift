import UIKit
import os

private let shareLog = Logger(subsystem: "dev.apexdeck.phone.share", category: "action")

/// Action Extension ("Ask Apex Deck"): saves shared text, links, images, and files into the
/// App Group inbox and hands off immediately to the main app so the user picks where it goes.
/// Never accesses pairing keys, Keychain, or network sockets.
final class ActionViewController: UIViewController {
    private let card = UIView()
    private let titleLabel = UILabel()
    private let bodyLabel = UILabel()
    private let spinner = UIActivityIndicatorView(style: .medium)
    private let doneButton = UIButton(type: .system)
    private var started = false

    private var appDisplayName: String {
        (Bundle.main.object(forInfoDictionaryKey: "APEXAppDisplayName") as? String)
            ?? "Apex Deck"
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        buildUI()
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard !started else { return }
        started = true
        Task { @MainActor [weak self] in
            await self?.processShare()
        }
    }

    private func buildUI() {
        view.backgroundColor = UIColor.black.withAlphaComponent(0.42)

        card.backgroundColor = UIColor(red: 0.055, green: 0.075, blue: 0.102, alpha: 1) // #0e131a
        card.layer.cornerRadius = 18
        card.layer.borderWidth = 1
        card.layer.borderColor = UIColor.white.withAlphaComponent(0.1).cgColor
        card.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(card)

        spinner.color = UIColor(red: 0.35, green: 0.85, blue: 0.69, alpha: 1)
        spinner.startAnimating()

        titleLabel.text = "Opening \(appDisplayName)…"
        titleLabel.textColor = .white
        titleLabel.font = .systemFont(ofSize: 17, weight: .semibold)
        titleLabel.textAlignment = .center
        titleLabel.numberOfLines = 0

        bodyLabel.text = ""
        bodyLabel.textColor = UIColor.white.withAlphaComponent(0.72)
        bodyLabel.font = .systemFont(ofSize: 15)
        bodyLabel.textAlignment = .center
        bodyLabel.numberOfLines = 0
        bodyLabel.isHidden = true

        var config = UIButton.Configuration.filled()
        config.title = "Done"
        config.baseBackgroundColor = UIColor(red: 0.35, green: 0.85, blue: 0.69, alpha: 1)
        config.baseForegroundColor = UIColor(red: 0.035, green: 0.051, blue: 0.071, alpha: 1)
        config.cornerStyle = .medium
        config.contentInsets = NSDirectionalEdgeInsets(top: 10, leading: 24, bottom: 10, trailing: 24)
        doneButton.configuration = config
        doneButton.addTarget(self, action: #selector(closeExtension), for: .touchUpInside)
        doneButton.isHidden = true

        let stack = UIStackView(arrangedSubviews: [spinner, titleLabel, bodyLabel, doneButton])
        stack.axis = .vertical
        stack.alignment = .center
        stack.spacing = 12
        stack.translatesAutoresizingMaskIntoConstraints = false
        card.addSubview(stack)

        NSLayoutConstraint.activate([
            card.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            card.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            card.leadingAnchor.constraint(greaterThanOrEqualTo: view.leadingAnchor, constant: 28),
            card.trailingAnchor.constraint(lessThanOrEqualTo: view.trailingAnchor, constant: -28),
            card.widthAnchor.constraint(lessThanOrEqualToConstant: 320),
            stack.topAnchor.constraint(equalTo: card.topAnchor, constant: 22),
            stack.bottomAnchor.constraint(equalTo: card.bottomAnchor, constant: -22),
            stack.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: 20),
            stack.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -20),
        ])
    }

    @MainActor
    private func processShare() async {
        let items = extensionContext?.inputItems ?? []
        let payload = await SharePayloadExtractor.extract(from: items)

        guard let group = ShareInboxStore.configuredGroupIdentifier() else {
            shareLog.error("Missing APEXAppGroup configuration.")
            showFallback(title: "Couldn’t save for \(appDisplayName)", body: "App Group configuration is missing.")
            return
        }

        do {
            let store = try ShareInboxStore(appGroupIdentifier: group)
            let manifest = try store.saveBatch(
                text: payload.text,
                files: payload.files,
                warnings: payload.warnings
            )
            openHostApp(batchId: manifest.id)
        } catch ShareInboxError.emptyPayload {
            let reason = payload.warnings.first ?? "Nothing shareable was found in this item."
            showFallback(title: "Couldn’t share this", body: reason)
        } catch {
            shareLog.error("Failed to save share batch: \(error.localizedDescription, privacy: .public)")
            showFallback(title: "Couldn’t save for \(appDisplayName)", body: error.localizedDescription)
        }
    }

    @MainActor
    private func openHostApp(batchId: String) {
        let scheme = (Bundle.main.object(forInfoDictionaryKey: "APEXAppURLScheme") as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        var components = URLComponents()
        components.scheme = scheme.isEmpty ? "apexdeck" : scheme
        components.host = "share"
        components.queryItems = [URLQueryItem(name: "batch", value: batchId)]

        guard let url = components.url else {
            showSavedFallback()
            return
        }

        var responder: UIResponder? = self
        var hostApplication: UIApplication?
        while let current = responder {
            if let app = current as? UIApplication {
                hostApplication = app
                break
            }
            responder = current.next
        }

        if let hostApplication {
            hostApplication.open(url, options: [:]) { [weak self] opened in
                DispatchQueue.main.async {
                    guard let self else { return }
                    if opened {
                        self.extensionContext?.completeRequest(returningItems: nil)
                    } else {
                        self.tryExtensionContextOpen(url)
                    }
                }
            }
        } else {
            tryExtensionContextOpen(url)
        }
    }

    @MainActor
    private func tryExtensionContextOpen(_ url: URL) {
        extensionContext?.open(url) { [weak self] opened in
            DispatchQueue.main.async {
                guard let self else { return }
                if opened {
                    self.extensionContext?.completeRequest(returningItems: nil)
                } else {
                    self.showSavedFallback()
                }
            }
        }
    }

    @MainActor
    private func showSavedFallback() {
        showFallback(
            title: "Saved for \(appDisplayName)",
            body: "Open \(appDisplayName) to choose where it goes."
        )
    }

    @MainActor
    private func showFallback(title: String, body: String) {
        spinner.stopAnimating()
        spinner.isHidden = true
        titleLabel.text = title
        bodyLabel.text = body
        bodyLabel.isHidden = body.isEmpty
        doneButton.isHidden = false
    }

    @objc private func closeExtension() {
        extensionContext?.completeRequest(returningItems: nil)
    }
}
