#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import ApplicationServices
import SpikeCore

/// The windows of one display, for the planner to choose from (`driver/desktop`). Read-only: it never touches the
/// binding or the fence. An app the driver would refuse to work in is never listed, so it can never be chosen.
/// `build` is pure so filtering and order are testable; `list` only gathers what it needs.
enum LiveDesktop {
  struct Window: Equatable {
    let id, app, bundle: String
    let pid: Int32
    let window: UInt32
    let title: String
    let minimized, bound: Bool
    let frame: CGRect
  }

  struct App: Equatable {
    let pid: Int32
    let name, bundle: String?
    let regular: Bool
  }

  /// A window as accessibility reports it: the only source of titles and of minimized windows.
  struct Detail: Equatable {
    let window: UInt32
    let title: String
    let minimized: Bool
    let frame: CGRect?
  }

  struct Display: Equatable {
    let id: CGDirectDisplayID
    let bounds: CGRect
  }

  typealias Desktop = (windows: [Window], apps: [String], display: CGDirectDisplayID?)

  static let maxWindows = 40
  static let maxApps = 40
  /// Shared by every app's accessibility read, so hung apps cost this much in all.
  static let budget = 0.6
  /// One app's share of it, so the first hung app does not take the whole.
  static let appBudget = 0.2

  static func listable(_ app: App, ownPID: Int32) -> Bool {
    !LiveTargetChoice.isOwnSurface(app.bundle, pid: app.pid, ownPID: ownPID) && LiveTargetChoice.allowed(app.bundle)
  }

  /// The display showing most of `frame`; nil when it is on none.
  static func display(of frame: CGRect, in displays: [Display]) -> CGDirectDisplayID? {
    var best: (id: CGDirectDisplayID, area: CGFloat)?
    for d in displays {
      let overlap = d.bounds.intersection(frame)
      let area = overlap.isNull ? 0 : overlap.width * overlap.height
      if area > (best?.area ?? 0) { best = (d.id, area) }
    }
    return best?.id
  }

  /// `rows` are on-screen windows, front to back. Order: those, then minimized ones, `maxWindows` in all; the bound
  /// window is never the one cut off.
  static func build(rows: [LiveTargetChoice.Row], apps: [App], details: [Int32: [Detail]], displays: [Display],
    main: CGDirectDisplayID?, ownPID: Int32, boundPID: Int32?, boundWindow: UInt32?) -> Desktop {
    let allowed = Dictionary(apps.filter { listable($0, ownPID: ownPID) }.map { ($0.pid, $0) }, uniquingKeysWith: { a, _ in a })
    func isBound(_ pid: Int32, _ window: UInt32) -> Bool { pid == boundPID && window == boundWindow }
    let boundFrame = boundPID.flatMap { pid -> CGRect? in
      rows.first { isBound($0.pid, $0.windowID) }?.frame ?? details[pid]?.first { isBound(pid, $0.window) }?.frame
    }
    let chosen = boundFrame.flatMap { display(of: $0, in: displays) } ?? main
    /// A window on no known display (parked off screen while minimized) is kept rather than lost.
    func here(_ frame: CGRect) -> Bool {
      guard let chosen, let on = display(of: frame, in: displays) else { return true }
      return on == chosen
    }
    func entry(_ app: App, _ window: UInt32, _ title: String, _ minimized: Bool, _ frame: CGRect) -> Window {
      Window(id: "", app: name(app), bundle: app.bundle ?? "", pid: app.pid, window: window, title: LiveText.clean(title),
        minimized: minimized, bound: isBound(app.pid, window), frame: frame)
    }
    var seen = Set<UInt32>(), found: [Window] = []
    for row in rows where LiveTargetChoice.visible(row) && LiveTargetChoice.roomy(row) && here(row.frame) {
      guard let app = allowed[row.pid], seen.insert(row.windowID).inserted else { continue }
      let title = details[row.pid]?.first { $0.window == row.windowID }?.title ?? ""
      found.append(entry(app, row.windowID, title, false, row.frame))
    }
    // A window that is merely on another Space is neither on screen nor minimized, so it stays out.
    for app in apps where allowed[app.pid] != nil {
      for d in details[app.pid] ?? [] where d.minimized {
        if let frame = d.frame {
          let size = LiveTargetChoice.minWorkSize
          guard frame.width >= size.width, frame.height >= size.height, here(frame) else { continue }
        }
        guard seen.insert(d.window).inserted else { continue }
        found.append(entry(app, d.window, d.title, true, d.frame ?? .zero))
      }
    }
    var kept = Array(found.prefix(maxWindows))
    if let bound = found.dropFirst(maxWindows).first(where: { $0.bound }) { kept[maxWindows - 1] = bound }
    let windows = kept.enumerated().map { i, w in
      Window(id: "w\(i + 1)", app: w.app, bundle: w.bundle, pid: w.pid, window: w.window, title: w.title,
        minimized: w.minimized, bound: w.bound, frame: w.frame)
    }
    var names: [String] = []
    for app in apps where app.regular && allowed[app.pid] != nil {
      let n = name(app)
      if !n.isEmpty && !names.contains(n) { names.append(n) }
    }
    return (windows, Array(names.prefix(maxApps)), chosen)
  }

  private static func name(_ app: App) -> String { LiveText.clean(app.name ?? app.bundle ?? "") }

  static func json(_ desktop: Desktop) -> [String: Any] {
    ["windows": desktop.windows.map { w -> [String: Any] in
      ["id": w.id, "app": w.app, "bundle_id": w.bundle, "pid": Int(w.pid), "window": Int(w.window), "title": w.title,
        "minimized": w.minimized, "bound": w.bound]
    }, "apps": desktop.apps]
  }

  // MARK: system

  static func list(boundPID: Int32?, boundWindow: UInt32?) -> Desktop {
    let ownPID = ProcessInfo.processInfo.processIdentifier
    let rows = LiveHelperBackend.windowRows()
    var apps = NSWorkspace.shared.runningApplications.filter { !$0.isTerminated }.map {
      App(pid: $0.processIdentifier, name: $0.localizedName, bundle: $0.bundleIdentifier, regular: $0.activationPolicy == .regular)
    }
    // The bound app first, then front to back: if the budget runs out, the windows that matter have their titles.
    var rank: [Int32: Int] = [:]
    for (i, row) in rows.enumerated() where rank[row.pid] == nil { rank[row.pid] = i }
    if let boundPID { rank[boundPID] = -1 }
    apps.sort { (rank[$0.pid] ?? Int.max, $0.pid) < (rank[$1.pid] ?? Int.max, $1.pid) }
    // Refused apps are never even asked for their windows.
    let asked = apps.filter { listable($0, ownPID: ownPID) && ($0.regular || rank[$0.pid] != nil) }
    return build(rows: rows, apps: apps, details: details(asked.map(\.pid)), displays: displays(), main: CGMainDisplayID(),
      ownPID: ownPID, boundPID: boundPID, boundWindow: boundWindow)
  }

  private static func details(_ pids: [Int32]) -> [Int32: [Detail]] {
    let ax = Accessibility()
    guard ax.trusted() else { return [:] }
    var found: [Int32: [Detail]] = [:]
    ax.withDeadline(budget) {
      for pid in pids {
        found[pid] = ax.withDeadline(appBudget) {
          BackgroundSupport.allWindows(root: AXUIElementCreateApplication(pid)).compactMap { window in
            guard let number = windowNumber(window) else { return nil }
            let minimized = BackgroundSupport.isMinimized(window)
            return Detail(window: number, title: string(window, kAXTitleAttribute) ?? "", minimized: minimized,
              // Only a minimized window needs its frame here: the others have the window server's.
              frame: minimized ? rect(window) : nil)
          }
        }
      }
    }
    return found
  }

  private static func displays() -> [Display] {
    var ids = [CGDirectDisplayID](repeating: 0, count: 16)
    var count: UInt32 = 0
    guard CGGetActiveDisplayList(16, &ids, &count) == .success else { return [] }
    return ids.prefix(Int(count)).map { Display(id: $0, bounds: CGDisplayBounds($0)) }
  }
}
#endif
