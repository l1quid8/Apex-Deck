#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import Security

/// A single, already running system editor. A menu caption or the
/// user's mutable default association is not an application identity.
struct LiveItemEditor: Equatable {
  let application: NSRunningApplication
  let bundle: String
  let installed: URL
  let pid: pid_t
  let launch: Date
  let file: LiveItemFile

  static func handles(_ types: [[String:Any]]?) -> Bool {
    guard let types else { return false }
    return types.filter { entry in
      guard let flag = entry["LSIsAppleDefaultForType"], CFGetTypeID(flag as CFTypeRef) == CFBooleanGetTypeID(),
        flag as? Bool == true, entry["CFBundleTypeRole"] as? String == "Editor",
        let name = entry["NSDocumentClass"] as? String, !name.isEmpty,
        let ids = entry["LSItemContentTypes"] as? [String] else { return false }
      return ids == ["public.plain-text"]
    }.count == 1
  }

  static func resolve(_ request: LiveItemRequest, selection: LiveItemLocation) -> Self? {
    #if APEX_DRIVER_PRACTICE
    return nil
    #else
    guard request.action == .openDocument, let name = request.application,
      let file = LiveItemFile(selection), selection.parts.last == request.name,
      let exact = try? AppDirectory.resolve(name).get(),
      exact.name.caseInsensitiveCompare(name) == .orderedSame,
      exact.bundle.hasPrefix("com.apple."), exact.bundle.utf8.count <= 128,
      exact.bundle.utf8.allSatisfy({ (65...90).contains($0) || (97...122).contains($0)
        || (48...57).contains($0) || $0 == 46 || $0 == 45 }),
      LiveTargetChoice.allowed(exact.bundle) else { return nil }
    let apps = NSRunningApplication.runningApplications(withBundleIdentifier:exact.bundle)
    guard apps.count == 1, let app = apps.first, !app.isActive, !app.isHidden,
      app.activationPolicy == .regular, app.isFinishedLaunching, !app.isTerminated,
      let title = app.localizedName, title.caseInsensitiveCompare(name) == .orderedSame,
      let url = app.bundleURL, url.isFileURL, url.pathExtension == "app",
      url.deletingLastPathComponent().path == "/System/Applications",
      url.deletingPathExtension().lastPathComponent.caseInsensitiveCompare(name) == .orderedSame,
      url.path.utf8.elementsEqual(url.resolvingSymlinksInPath().path.utf8),
      let meta = Bundle(url:url), meta.bundleIdentifier == exact.bundle,
      handles(meta.object(forInfoDictionaryKey:"CFBundleDocumentTypes") as? [[String:Any]]),
      app.executableURL?.path == meta.executableURL?.path, let launch = app.launchDate
    else { return nil }
    let editor = Self(application:app,bundle:exact.bundle,installed:url,pid:app.processIdentifier,
      launch:launch,file:file)
    return editor.valid && editor.empty ? editor : nil
    #endif
  }

  var live: Bool {
    !application.isTerminated && !application.isHidden && application.processIdentifier == pid
      && application.launchDate == launch && application.bundleIdentifier == bundle
      && application.bundleURL == installed
      && NSRunningApplication.runningApplications(withBundleIdentifier:bundle).map(\.processIdentifier) == [pid]
  }

  var valid: Bool {
    guard live, NSWorkspace.shared.urlsForApplications(withBundleIdentifier:bundle).map(\.path) == [installed.path]
    else { return false }
    var dynamic: SecCode?, disk: SecStaticCode?, requirement: SecRequirement?
    let rule = "anchor apple and identifier \"\(bundle)\""
    guard SecRequirementCreateWithString(rule as CFString,[],&requirement) == errSecSuccess, let requirement,
      SecStaticCodeCreateWithPath(installed as CFURL,[],&disk) == errSecSuccess, let disk,
      SecStaticCodeCheckValidity(disk,[],requirement) == errSecSuccess,
      SecCodeCopyGuestWithAttributes(nil,[kSecGuestAttributePid:NSNumber(value:pid)] as CFDictionary,
        [],&dynamic) == errSecSuccess, let dynamic,
      SecCodeCheckValidity(dynamic,[],requirement) == errSecSuccess else { return false }
    return true
  }

  var empty: Bool {
    let root = AXUIElementCreateApplication(pid)
    var count = -1
    return !application.isActive && (attr(root,kAXWindowsAttribute) as? [AXUIElement])?.isEmpty == true
      && AXUIElementGetAttributeValueCount(root,kAXWindowsAttribute as CFString,&count) == .success && count == 0
  }

  struct Destination: Equatable {
    let window: AXUIElement
    let number: CGWindowID
    let frame: CGRect
    let focus: AXUIElement
    let file: LiveItemFile
  }

  /// During the handoff the only eligible new window is the explicitly
  /// requested local document. Never project or read the text itself.
  func destination() -> LiveItemTransfer<Destination>.Reading {
    guard live, LiveItemFile(file.location) == file else { return .conflict }
    let root = AXUIElementCreateApplication(pid)
    guard let windows = attr(root,kAXWindowsAttribute) as? [AXUIElement] else { return .pending }
    if windows.isEmpty { return .pending }
    guard windows.count == 1, let window = windows.first, SpikeApp.pid(window) == pid,
      string(window,kAXRoleAttribute) == kAXWindowRole, string(window,kAXSubroleAttribute) == "AXStandardWindow",
      attr(window,kAXModalAttribute) as? Bool == false, attr(window,kAXMinimizedAttribute) as? Bool == false
    else { return .conflict }
    func document(_ value: Any) -> URL? {
      (value as? URL) ?? (value as? String).flatMap(URL.init(string:))
    }
    guard let value = attr(window,kAXDocumentAttribute) else { return .pending }
    guard let url = document(value), file.matches(url) else { return .conflict }
    guard application.isActive, NSWorkspace.shared.frontmostApplication?.processIdentifier == pid,
      let number = windowNumber(window), let frame = rect(window), !frame.isEmpty, !frame.isInfinite,
      same(element(root,kAXFocusedWindowAttribute),window),
      let focus = element(root,kAXFocusedUIElementAttribute) else { return .pending }
    guard SpikeApp.pid(focus) == pid, string(focus,kAXRoleAttribute) == kAXTextAreaRole,
      same(element(focus,kAXWindowAttribute),window), safe(focus,root:pid),
      attr(window,kAXMainAttribute) as? Bool == true, attr(focus,kAXFocusedAttribute) as? Bool == true,
      (attr(root,kAXWindowsAttribute) as? [AXUIElement]) == windows,
      live, file.stillOpen(url,read:{
        attr(window,kAXDocumentAttribute).flatMap(document)
      },focused:{
        same(element(root,kAXFocusedWindowAttribute),window)
          && same(element(root,kAXFocusedUIElementAttribute),focus)
          && application.isActive && NSWorkspace.shared.frontmostApplication?.processIdentifier == pid
      }) else { return .conflict }
    return .verified(Destination(window:window,number:number,frame:frame,focus:focus,file:file))
  }
}
#endif
