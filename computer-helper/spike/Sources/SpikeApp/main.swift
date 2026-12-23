import AppKit
import ApplicationServices
import SpikeCore

#if APEX_DRIVER_PRACTICE
PracticeHelper.run()
#else
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
final class Delegate: NSObject, NSApplicationDelegate {
  var item: NSStatusItem!
  let server = Server(traceSink: ActionTraceFile.sinkIfEnabled())
  var setupPanel: SetupPanel?
  var cursorOverlayItem: NSMenuItem!
  var awayItem: NSMenuItem!
  var signalSources: [DispatchSourceSignal] = []
  private var terminationPending = false
  func applicationDidFinishLaunching(_ notification: Notification) {
    // Handle shutdown signals (including SIGHUP when Terminal closes in Full Dev)
    // so shutdown releases any in-flight click/drag/key before exit.
    #if APEX_DRIVER_FULL_DEV
    let shutdownSignals = [SIGTERM, SIGINT, SIGHUP]
    #else
    let shutdownSignals = [SIGTERM, SIGINT]
    #endif
    for sig in shutdownSignals {
      signal(sig, SIG_IGN)
      let source = DispatchSource.makeSignalSource(signal: sig, queue: .main)
      source.setEventHandler { [weak self] in
        self?.requestTermination()
      }
      source.resume()
      signalSources.append(source)
    }
    item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    if let button = item.button { StatusBarIcon.apply(StatusBarIcon.load(), to: button) }
    let menu = NSMenu()
    cursorOverlayItem = NSMenuItem(title: overlayTitle(), action: #selector(toggleOverlay), keyEquivalent: "")
    cursorOverlayItem.target = self
    menu.addItem(cursorOverlayItem)
    awayItem = NSMenuItem(title: "Keep Working While I'm Away", action: #selector(toggleAway), keyEquivalent: "")
    awayItem.target = self
    awayItem.state = AwayMode.shared.enabled ? .on : .off
    awayItem.toolTip = "While a Full-access agent works with app prompts skipped, this Mac won't idle-lock. When you're away, a shield covers the screens, and any keyboard or mouse input locks the Mac."
    menu.addItem(awayItem)
    menu.addItem(.separator())
    menu.addItem(withTitle: "Set Up Permissions…", action: #selector(setup), keyEquivalent: "").target = self
    menu.addItem(withTitle: "Quit Unified Computer Use", action: #selector(quit), keyEquivalent: "").target = self
    item.menu = menu
    server.showSetup = { [weak self] in self?.setup() }
    server.promptsDisplay.onChange = { [weak self] _ in
      DispatchQueue.main.async {
        guard let self, let button = self.item.button else { return }
        let skipped = self.server.promptsDisplay.promptsSkipped
        StatusBarIcon.apply(StatusBarIcon.load(promptsSkipped: skipped), to: button, promptsSkipped: skipped)
      }
    }
    AwayMode.shared.onTakeover = { [weak self] in self?.server.stopIsolatedRun(takeover: true) }
    AwayMode.shared.onTakeoverSettled = { [weak self] in self?.server.turns.takeoverSettled() }
    DistributedNotificationCenter.default().addObserver(self, selector: #selector(sessionEnded(_:)),
      name: Notification.Name("com.apple.screenIsLocked"), object: nil)
    for event in [NSWorkspace.sessionDidResignActiveNotification, NSWorkspace.willSleepNotification] {
      NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(sessionEnded(_:)), name: event, object: nil)
    }
    server.start()
    AwayMode.shared.promptFreeActive = { [weak self] in self?.server.turns.hasActivePromptFree() ?? false }
    AwayMode.shared.start()
    if CommandLine.arguments.contains("--setup") { setup() }
  }
  private func overlayTitle() -> String {
    CursorOverlaySettings.isEnabled ? "Disable Cursor Overlay" : "Enable Cursor Overlay"
  }
  @objc func toggleOverlay() {
    let newValue = !CursorOverlaySettings.isEnabled
    CursorOverlay.shared.setEnabled(newValue)
    cursorOverlayItem.title = overlayTitle()
  }
  @objc func toggleAway() {
    if !AwayMode.shared.enabled {
      let alert = NSAlert()
      alert.messageText = "Keep working while you're away?"
      alert.informativeText = "While a Full-access agent is working with app prompts skipped, this Mac won't lock when idle. After 5 minutes without input, a shield covers every display, and touching the keyboard or mouse locks the Mac. Anyone who reaches the Mac before that sees your unlocked desktop. If you lock the Mac yourself, bots stop."
      alert.addButton(withTitle: "Turn On")
      alert.addButton(withTitle: "Cancel")
      NSApp.activate(ignoringOtherApps: true)
      guard alert.runModal() == .alertFirstButtonReturn else { return }
    }
    #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
    if !AwayMode.shared.enabled { server.driver.setAway(true) }
    #endif
    AwayMode.shared.enabled.toggle()
    #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
    if !AwayMode.shared.enabled { server.driver.setAway(false) }
    #endif
    awayItem.state = AwayMode.shared.enabled ? .on : .off
  }
  func application(_ sender: NSApplication, openFiles filenames: [String]) {}
  @objc func sessionEnded(_ notification: Notification) {
    server.stopIsolatedRun(screenLocked: notification.name == Notification.Name("com.apple.screenIsLocked"))
  }
  @objc func setup() {
    if setupPanel == nil { setupPanel = SetupPanel(refreshTap: { [weak self] in
      guard let self = self else { return }
      if self.server.activity.tap == nil { self.server.activity.start() }
    }) }
    setupPanel?.show()
  }
  private func requestTermination() {
    server.stopIsolatedRun()
    if !InputPressTracker.shared.isHeld {
      app.terminate(nil)
      return
    }
    guard !terminationPending else { return }
    terminationPending = true
    DispatchQueue.global(qos: .userInitiated).async {
      while InputPressTracker.shared.isHeld {
        InputPressTracker.shared.drainAndRelease(timeout: 0.2)
      }
      DispatchQueue.main.async {
        self.terminationPending = false
        app.terminate(nil)
      }
    }
  }
  func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
    server.stopIsolatedRun()
    guard InputPressTracker.shared.isHeld else { return .terminateNow }
    if !terminationPending {
      terminationPending = true
      DispatchQueue.global(qos: .userInitiated).async {
        while InputPressTracker.shared.isHeld {
          InputPressTracker.shared.drainAndRelease(timeout: 0.2)
        }
        DispatchQueue.main.async {
          self.terminationPending = false
          sender.reply(toApplicationShouldTerminate: true)
        }
      }
    }
    return .terminateLater
  }
  func applicationWillTerminate(_ notification: Notification) { server.stopIsolatedRun() }
  @objc func quit() { requestTermination() }
}
let delegate = Delegate(); app.delegate = delegate; app.run()
#endif
