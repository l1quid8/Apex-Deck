#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// Which installed app a spoken name means ("brave" → Brave Browser, "settings" → System Settings).
/// Read-only: it lists apps, never opens one. `choose` is pure so it is testable.
enum AppDirectory {
  struct App: Equatable {
    let name: String
    let bundle: String
  }

  /// Common spoken names whose app name differs.
  static let aliases: [String: String] = [
    "settings": "system settings", "system preferences": "system settings", "preferences": "system settings",
    "chrome": "google chrome", "edge": "microsoft edge", "vs code": "visual studio code", "vscode": "visual studio code",
    "code": "visual studio code", "word": "microsoft word", "excel": "microsoft excel", "powerpoint": "microsoft powerpoint",
    "outlook": "microsoft outlook", "teams": "microsoft teams", "app store": "app store", "itunes": "music",
    "brave": "brave browser", "text edit": "textedit", "quicktime": "quicktime player", "activity": "activity monitor",
  ]

  static func normalize(_ s: String) -> String {
    s.lowercased().split(whereSeparator: { $0 == " " || $0 == "-" }).joined(separator: " ")
  }

  /// Exact name (after alias), then the name plus " browser", then a single app whose name has the
  /// spoken words as a whole-word prefix or suffix. Two different apps behind the chosen name are
  /// `app_ambiguous`, so a second copy or a look-alike never wins by list order and the request stops.
  static func pick(_ spoken: String, apps: [App]) -> Result<App, Refusal> {
    let said = normalize(spoken)
    guard !said.isEmpty else { return .failure(Refusal("app_not_found")) }
    let wanted = aliases[said] ?? said
    var byName = [String: [App]]()
    for app in apps { byName[normalize(app.name), default: []].append(app) }
    func one(_ list: [App]) -> Result<App, Refusal> {
      guard let first = list.first else { return .failure(Refusal("app_not_found")) }
      return Set(list.map { $0.bundle.lowercased() }).count == 1 ? .success(first) : .failure(Refusal("app_ambiguous"))
    }
    for key in [wanted, said, said + " browser"] {
      if let list = byName[key] { return one(list) }
    }
    return one(byName.filter { key, _ in key.hasPrefix(said + " ") || key.hasSuffix(" " + said) }.values.flatMap { $0 })
  }

  static func choose(_ spoken: String, apps: [App]) -> App? { try? pick(spoken, apps: apps).get() }

  static let folders: [URL] = {
    let fm = FileManager.default
    var dirs = ["/Applications", "/Applications/Utilities", "/System/Applications", "/System/Applications/Utilities"]
      .map { URL(fileURLWithPath: $0, isDirectory: true) }
    dirs.append(fm.homeDirectoryForCurrentUser.appendingPathComponent("Applications", isDirectory: true))
    return dirs
  }()

  /// Running regular apps plus every .app one level inside the usual folders.
  static func installed() -> [App] {
    var out = NSWorkspace.shared.runningApplications.compactMap { app -> App? in
      guard app.activationPolicy == .regular, let b = app.bundleIdentifier, let n = app.localizedName else { return nil }
      return App(name: n, bundle: b)
    }
    let fm = FileManager.default
    for dir in folders {
      guard let items = try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil, options: [.skipsHiddenFiles]) else { continue }
      for url in items where url.pathExtension == "app" {
        guard let bundle = Bundle(url: url)?.bundleIdentifier else { continue }
        out.append(App(name: url.deletingPathExtension().lastPathComponent, bundle: bundle))
      }
    }
    return out
  }

  /// `app_not_found` when nothing matches; `app_ambiguous` for two different apps; `target_refused`
  /// for any build of ApexDriver or the UCU helper, or a security surface.
  static func resolve(_ spoken: String) -> Result<App, Refusal> {
    #if APEX_DRIVER_PRACTICE
    return .failure(Refusal("app_not_found"))
    #else
    guard spoken.utf8.count <= 64 else { return .failure(Refusal("app_not_found")) }
    let app: App
    switch pick(spoken, apps: installed()) {
    case .success(let found): app = found
    case .failure(let refusal): return .failure(refusal)
    }
    guard LiveTargetChoice.allowed(app.bundle),
      !LiveTargetChoice.isOwnSurface(app.bundle, pid: -1, ownPID: ProcessInfo.processInfo.processIdentifier)
    else { return .failure(Refusal("target_refused")) }
    return .success(app)
    #endif
  }
}
#endif
