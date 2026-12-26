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
    "one password": "1password", "brave": "brave browser", "text edit": "textedit", "quicktime": "quicktime player", "activity": "activity monitor",
  ]

  static func normalize(_ s: String) -> String {
    s.lowercased().split(whereSeparator: { $0 == " " || $0 == "-" }).joined(separator: " ")
  }

  /// "Things3" is said "things" or "things 3".
  static func spaced(_ key: String) -> String {
    var out = ""
    for c in key {
      if c.isNumber, out.last?.isLetter == true { out.append(" ") }
      out.append(c)
    }
    return out
  }

  /// Without the version a name ends in ("adobe photoshop 2026", "blender 4.2").
  static func unversioned(_ key: String) -> String {
    var words = key.split(separator: " ")
    while words.count > 1, let last = words.last, last.first?.isNumber == true, last.allSatisfy({ $0.isNumber || $0 == "." }) { words.removeLast() }
    return words.joined(separator: " ")
  }

  /// Exact name (after alias), then the name plus " browser", then the same name written with other spaces, then a
  /// single app whose name has the spoken words as a whole-word prefix or suffix, with or without its version. Two different apps behind the chosen name are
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
    let closed = { (s: String) in s.filter { $0 != " " } }
    let alike = byName.filter { key, _ in closed(key) == closed(said) }.values.flatMap { $0 }
    if !alike.isEmpty { return one(alike) }
    // A version alone ("2026") names no app.
    guard said.contains(where: \.isLetter) else { return .failure(Refusal("app_not_found")) }
    return one(byName.filter { key, _ in
      let key = spaced(key), said = spaced(said), bare = unversioned(key)
      return key.hasPrefix(said + " ") || key.hasSuffix(" " + said) || bare.hasSuffix(" " + said)
    }.values.flatMap { $0 })
  }

  static func choose(_ spoken: String, apps: [App]) -> App? { try? pick(spoken, apps: apps).get() }

  static let folders: [URL] = {
    let fm = FileManager.default
    var dirs = ["/Applications", "/Applications/Utilities", "/System/Applications", "/System/Applications/Utilities"]
      .map { URL(fileURLWithPath: $0, isDirectory: true) }
    dirs.append(fm.homeDirectoryForCurrentUser.appendingPathComponent("Applications", isDirectory: true))
    return dirs
  }()

  /// The .app items of a folder, and of the folders right inside it, where some makers keep theirs ("Adobe Photoshop
  /// 2026"). An uninstaller kept beside its app is left out there: it carries the app's name.
  static func apps(in dir: URL) -> [URL] {
    let fm = FileManager.default
    let list = { (at: URL) in
      (try? fm.contentsOfDirectory(at: at, includingPropertiesForKeys: [.isDirectoryKey, .isSymbolicLinkKey, .isPackageKey], options: [.skipsHiddenFiles])) ?? []
    }
    let items = list(dir)
    let folders = items.filter { url in
      guard url.pathExtension != "app", let v = try? url.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey, .isPackageKey]) else { return false }
      return v.isDirectory == true && v.isSymbolicLink != true && v.isPackage != true
    }
    return items.filter { $0.pathExtension == "app" }
      + folders.prefix(100).flatMap(list).filter { $0.pathExtension == "app" && !$0.lastPathComponent.lowercased().contains("uninstall") }
  }

  /// Running regular apps plus every .app in the usual folders and one folder down.
  static func installed() -> [App] {
    var out = NSWorkspace.shared.runningApplications.compactMap { app -> App? in
      guard app.activationPolicy == .regular, let b = app.bundleIdentifier, let n = app.localizedName else { return nil }
      return App(name: n, bundle: b)
    }
    for dir in folders {
      for url in apps(in: dir) {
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
