#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import Security

/// A single HTTPS handoff. Never use the default handler or interpret a path supplied by the host.
struct BrowserNavigation {
  let bundle: String
  let team: String?
  let url: URL

  init?(browser: String, address: String) {
    switch browser {
    case "Brave": (bundle, team) = ("com.brave.Browser", "KL8N8XSYF4")
    case "Safari": (bundle, team) = ("com.apple.Safari", nil)
    case "Chrome": (bundle, team) = ("com.google.Chrome", "EQHXZ8M8AV")
    case "Firefox": (bundle, team) = ("org.mozilla.firefox", "43AQ936H96")
    case "Edge": (bundle, team) = ("com.microsoft.edgemac", "UBF8T346G9")
    default: return nil
    }
    guard address.utf8.count <= 4096, address.utf8.allSatisfy({ (33...126).contains($0) }),
      !address.contains("\\"), let url = URL(string: address), url.scheme == "https",
      url.user == nil, url.password == nil, url.port == nil, let host = url.host,
      address.hasPrefix("https://\(host)/"), host.contains("."), host.count <= 253,
      host.last?.isLetter == true,
      host.split(separator: ".", omittingEmptySubsequences: false).allSatisfy({ label in
        (1...63).contains(label.count) && label.first != "-" && label.last != "-" &&
          label.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-") }
      })
    else { return nil }
    self.url = url
  }

  /// Check the publisher as well as the bundle identifier. LaunchServices can resolve aliases
  /// or another installation. A matching name alone must never receive the user's URL.
  func application() -> URL? {
    guard let app = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle) else { return nil }
    let signer = team.map { "anchor apple generic and certificate leaf[subject.OU] = \"\($0)\" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists" } ?? "anchor apple"
    let rule = "identifier \"\(bundle)\" and \(signer)"
    var requirement: SecRequirement?
    var code: SecStaticCode?
    guard SecRequirementCreateWithString(rule as CFString, [], &requirement) == errSecSuccess, let requirement,
      SecStaticCodeCreateWithPath(app as CFURL, [], &code) == errSecSuccess, let code,
      SecStaticCodeCheckValidity(code, [], requirement) == errSecSuccess else { return nil }
    for running in NSRunningApplication.runningApplications(withBundleIdentifier: bundle) {
      var guest: SecCode?
      let attrs = [kSecGuestAttributePid: NSNumber(value: running.processIdentifier)] as CFDictionary
      guard SecCodeCopyGuestWithAttributes(nil, attrs, [], &guest) == errSecSuccess, let guest,
        SecCodeCheckValidity(guest, [], requirement) == errSecSuccess else { return nil }
    }
    return app
  }

  /// Called on the action queue, never on the main thread. Success means macOS accepted the
  /// URL for this app. It says nothing about the network response or the loaded page.
  func open(guardOpen: () -> Bool) -> Bool? {
    #if APEX_DRIVER_PRACTICE
    return false
    #else
    guard let app = application() else { return false }
    let done = DispatchSemaphore(value: 0)
    final class Result: @unchecked Sendable { var accepted = false }
    let result = Result()
    let config = NSWorkspace.OpenConfiguration()
    config.activates = true
    config.promptsUserIfNeeded = false
    guard guardOpen() else { return false }
    NSWorkspace.shared.open([url], withApplicationAt: app, configuration: config) { running, error in
      result.accepted = error == nil && running?.bundleIdentifier == bundle
      done.signal()
    }
    guard done.wait(timeout: .now() + 12) == .success else { return nil }
    return result.accepted
    #endif
  }
}
#endif
