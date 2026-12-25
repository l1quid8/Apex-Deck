#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import Security

/// A single HTTPS handoff to a named browser, or (with no URL) bringing one installed app forward.
/// Never use the default handler or interpret a path supplied by the host.
struct BrowserNavigation {
  let bundle: String
  let team: String?
  /// nil: open the app itself (`init(launch:)`).
  let url: URL?
  /// Both set only by `init(launch:window:pid:)`: one window of one running process.
  let window: UInt32?
  let pid: Int32?

  /// Bring an installed app forward. The bundle came from `AppDirectory.resolve`; it is checked
  /// again here against the same target policy (never any build of ApexDriver or the UCU helper, never a
  /// security surface).
  init?(launch bundle: String) {
    guard bundle.utf8.count <= 255, LiveTargetChoice.allowed(bundle) else { return nil }
    self.bundle = bundle; self.team = nil; self.url = nil; self.window = nil; self.pid = nil
  }

  /// Bring one window of an already running app forward. Never launches, and never settles for
  /// another window or process than the one named.
  init?(launch bundle: String, window: UInt32, pid: Int32) {
    guard bundle.utf8.count <= 255, LiveTargetChoice.allowed(bundle), window > 0, pid > 0 else { return nil }
    self.bundle = bundle; self.team = nil; self.url = nil; self.window = window; self.pid = pid
  }

  private static let browsers: [String:(bundle:String,team:String?)] = [
    "Brave": ("com.brave.Browser", "KL8N8XSYF4"),
    "Safari": ("com.apple.Safari", nil),
    "Chrome": ("com.google.Chrome", "EQHXZ8M8AV"),
    "Firefox": ("org.mozilla.firefox", "43AQ936H96"),
    "Edge": ("com.microsoft.edgemac", "UBF8T346G9"),
  ]

  init?(browser: String, address: String) {
    guard let identity = Self.browsers[browser] else { return nil }
    (bundle,team) = identity
    window = nil; pid = nil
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
    if url == nil {
      // Launch only: no URL is handed over, so any validly signed copy of that bundle will do.
      return Self.signedCopy(app, bundle: bundle) ? app : nil
    }
    return Self.verifiedApplication(app,bundle:bundle,team:team)
  }

  private static func signedCopy(_ app: URL, bundle: String) -> Bool {
    var code: SecStaticCode?
    return SecStaticCodeCreateWithPath(app as CFURL, [], &code) == errSecSuccess && code.map {
      SecStaticCodeCheckValidity($0, [], nil) == errSecSuccess
    } == true && Bundle(url: app)?.bundleIdentifier?.lowercased() == bundle.lowercased()
  }

  /// A native tab belongs to this running signed browser. No app launch,
  /// address handoff or default handler is involved in a tab activation.
  static func verifiedBrowser(_ app: NSRunningApplication) -> String? {
    guard !app.isTerminated, let bundle = app.bundleIdentifier, let url = app.bundleURL,
      let entry = browsers.first(where:{ $0.value.bundle == bundle }),
      NSRunningApplication.runningApplications(withBundleIdentifier:bundle).map(\.processIdentifier) == [app.processIdentifier],
      verifiedApplication(url,bundle:bundle,team:entry.value.team) != nil else { return nil }
    return entry.key
  }

  private static func verifiedApplication(_ app: URL, bundle: String, team: String?) -> URL? {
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

  enum Outcome: Equatable {
    case refused, uncertain
    case accepted(frontmost: Bool)
  }

  /// Called on the action queue, never on the main thread. Acceptance does not verify page load.
  func open(guardOpen: () -> Bool) -> Outcome {
    #if APEX_DRIVER_PRACTICE
    return .refused
    #else
    if let window, let pid { return openWindow(window, pid: pid, guardOpen: guardOpen) }
    guard let app = application() else { return .refused }
    let done = DispatchSemaphore(value: 0)
    final class Result: @unchecked Sendable { var browser: NSRunningApplication? }
    let result = Result()
    let config = NSWorkspace.OpenConfiguration()
    config.activates = true
    config.promptsUserIfNeeded = false
    guard guardOpen() else { return .refused }
    let handler: (NSRunningApplication?, Error?) -> Void = { running, error in
      if error == nil, running?.bundleIdentifier?.lowercased() == bundle.lowercased() { result.browser = running }
      done.signal()
    }
    if let url {
      NSWorkspace.shared.open([url], withApplicationAt: app, configuration: config, completionHandler: handler)
    } else {
      NSWorkspace.shared.openApplication(at: app, configuration: config, completionHandler: handler)
    }
    guard done.wait(timeout: .now() + 12) == .success else { return .uncertain }
    guard let browser = result.browser else { return .refused }
    let pid = browser.processIdentifier
    guard pid > 0, !browser.isTerminated else { return .uncertain }
    // A cold launch has no window yet; the next step binds the front window, so wait for one.
    if url == nil {
      let until = ProcessInfo.processInfo.systemUptime + 10
      while !Self.hasWindow(pid), ProcessInfo.processInfo.systemUptime < until {
        guard guardOpen(), !browser.isTerminated else { return .uncertain }
        Thread.sleep(forTimeInterval: 0.1)
      }
    }
    let root = AXUIElementCreateApplication(pid)
    AXUIElementSetMessagingTimeout(root, 0.5)
    return Self.focus(guardOpen: { !browser.isTerminated && guardOpen() }, isFront: {
      NSWorkspace.shared.frontmostApplication == browser
    }, requestFocus: {
      AXUIElementSetAttributeValue(root, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
    })
    #endif
  }

  private func openWindow(_ number: UInt32, pid: pid_t, guardOpen: () -> Bool) -> Outcome {
    guard guardOpen(), let app = NSRunningApplication(processIdentifier: pid), !app.isTerminated,
      app.bundleIdentifier?.lowercased() == bundle.lowercased(), let path = app.bundleURL,
      Self.signedCopy(path, bundle: bundle) else { return .refused }
    let root = AXUIElementCreateApplication(pid)
    AXUIElementSetMessagingTimeout(root, 0.5)
    guard let element = BackgroundSupport.allWindows(root: root).first(where: { windowNumber($0) == number })
    else { return .refused }
    AXUIElementSetMessagingTimeout(element, 0.5)
    return Self.raise(guardOpen: { !app.isTerminated && guardOpen() },
      isMinimized: { BackgroundSupport.isMinimized(element) },
      restore: { AXUIElementSetAttributeValue(element, kAXMinimizedAttribute as CFString, kCFBooleanFalse) },
      raise: { AXUIElementPerformAction(element, kAXRaiseAction as CFString) },
      setMain: { AXUIElementSetAttributeValue(element, kAXMainAttribute as CFString, kCFBooleanTrue) },
      setFocused: { AXUIElementSetAttributeValue(root, kAXFocusedWindowAttribute as CFString, element) },
      isFront: {
        guard NSWorkspace.shared.frontmostApplication == app,
          let raw = attr(root, kAXFocusedWindowAttribute), CFGetTypeID(raw) == AXUIElementGetTypeID()
        else { return false }
        return windowNumber(raw as! AXUIElement) == number
      },
      requestFocus: { AXUIElementSetAttributeValue(root, kAXFrontmostAttribute as CFString, kCFBooleanTrue) })
  }

  /// The order of writes for one window, the approval re-checked before each. `.refused` means
  /// nothing was sent; once something was, a closed guard is `.uncertain`.
  static func raise(guardOpen: () -> Bool, isMinimized: () -> Bool, restore: () -> Void,
    raise: () -> Void, setMain: () -> Void, setFocused: () -> Void,
    isFront: () -> Bool, requestFocus: () -> Void) -> Outcome {
    guard guardOpen() else { return .refused }
    var sent = false
    func send(_ write: () -> Void) -> Bool {
      guard guardOpen() else { return false }
      write(); sent = true
      return true
    }
    if isMinimized(), !send(restore) { return sent ? .uncertain : .refused }
    guard send(raise), send(setMain), send(setFocused) else { return sent ? .uncertain : .refused }
    return focus(guardOpen: guardOpen, isFront: isFront, requestFocus: requestFocus)
  }

  static func hasWindow(_ pid: pid_t) -> Bool {
    let rows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    return rows.contains { ($0[kCGWindowOwnerPID as String] as? pid_t) == pid && ($0[kCGWindowLayer as String] as? Int ?? 0) == 0 }
  }

  /// macOS can ignore a background helper's activation request. Ask once, then only observe.
  static func focus(guardOpen: () -> Bool, isFront: () -> Bool, requestFocus: () -> Void) -> Outcome {
    guard guardOpen() else { return .uncertain }
    if isFront() { return .accepted(frontmost: true) }
    guard guardOpen() else { return .uncertain }
    requestFocus()
    let deadline = ProcessInfo.processInfo.systemUptime + 1.5
    while guardOpen() {
      if isFront() { return .accepted(frontmost: true) }
      if ProcessInfo.processInfo.systemUptime >= deadline { return .accepted(frontmost: false) }
      Thread.sleep(forTimeInterval: 0.03)
    }
    return .uncertain
  }
}
#endif
