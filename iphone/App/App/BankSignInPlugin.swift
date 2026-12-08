import AuthenticationServices
import Capacitor
import UIKit

/// Finance → Link a bank: Plaid's Hosted Link page in Apple's sign-in sheet,
/// inside Apex instead of a jump to Safari. The sheet keeps no cookies
/// (ephemeral) and closes itself when Plaid sends it to Deck's fixed
/// completion address, `apexdeck-bank://link-complete` (set by the Mac's
/// daemon, never by this app). Nothing from that address is passed to the
/// web code: the daemon checks the sign-in result itself.
@objc(ApexBankSignInPlugin)
final class ApexBankSignInPlugin: CAPPlugin, CAPBridgedPlugin, ASWebAuthenticationPresentationContextProviding {
    let identifier = "ApexBankSignInPlugin"
    let jsName = "ApexBankSignIn"
    let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "open", returnType: CAPPluginReturnPromise),
    ]

    static let callbackScheme = "apexdeck-bank"
    static let callbackHost = "link-complete"

    /// Held until the sheet reports back; ASWebAuthenticationSession is
    /// dropped (and the sheet torn down) if nothing retains it.
    private var active: ASWebAuthenticationSession?

    /// Only Plaid over https, with no user name or password in the address.
    static func plaidURL(_ raw: String) -> URL? {
        guard let parts = URLComponents(string: raw),
              parts.scheme?.lowercased() == "https",
              parts.user == nil, parts.password == nil,
              let host = parts.host?.lowercased(),
              host == "plaid.com" || host.hasSuffix(".plaid.com"),
              let url = parts.url
        else { return nil }
        return url
    }

    @objc func open(_ call: CAPPluginCall) {
        guard let url = Self.plaidURL(call.getString("url") ?? "") else {
            call.reject("That is not a Plaid sign-in page.")
            return
        }
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            if self.active != nil {
                call.resolve(["outcome": "busy"])
                return
            }
            let session = ASWebAuthenticationSession(url: url, callbackURLScheme: Self.callbackScheme) { [weak self] callback, _ in
                DispatchQueue.main.async {
                    self?.active = nil
                    // Plaid comes back here both when sign-in finishes and when the person exits;
                    // the web code asks the daemon which. A dismissed sheet is a cancel.
                    let path = callback?.path ?? ""
                    let done = callback?.host?.lowercased() == Self.callbackHost && (path.isEmpty || path == "/")
                    call.resolve(["outcome": done ? "completed" : "cancelled"])
                }
            }
            session.presentationContextProvider = self
            session.prefersEphemeralWebBrowserSession = true
            self.active = session
            if !session.start() {
                self.active = nil
                call.reject("Couldn't open bank sign-in.")
            }
        }
    }

    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        if let window = bridge?.viewController?.view.window { return window }
        let windows = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .flatMap { $0.windows }
        return windows.first(where: { $0.isKeyWindow }) ?? windows.first ?? ASPresentationAnchor()
    }
}
