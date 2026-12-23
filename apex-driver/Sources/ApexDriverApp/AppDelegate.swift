import AppKit
import Carbon.HIToolbox
import SwiftUI

/// Tracks which external app had focus before ApexDriver presented a window so
/// dismissal hands focus back without overwriting it on repeat invocations.
struct FocusMemory<App: Equatable> {
    private(set) var previous: App?

    mutating func remember(frontmost: App?, current: App, preservingExisting: Bool) {
        if let frontmost, frontmost != current {
            previous = frontmost
        } else if !preservingExisting {
            previous = nil
        }
    }

    mutating func clear() {
        previous = nil
    }

    mutating func takeForRestore(isActive: Bool, isTerminated: (App) -> Bool) -> App? {
        defer { previous = nil }
        guard isActive, let previous, !isTerminated(previous) else { return nil }
        return previous
    }
}

/// Builds the Driver row and its agent submenu so saved agents do not crowd the
/// top-level status menu.
@MainActor
enum DriverAgentMenu {
    static func title(activeName: String?, isLive: Bool, paused: Bool) -> String {
        var title = "Driver"
        if let activeName, !activeName.isEmpty { title += ": \(activeName)" }
        if isLive && !paused { title += " (Pause to switch)" }
        return title
    }

    static func makeSubmenu(
        agents: [DriverAgent],
        activeID: String?,
        busyTesting: Bool,
        target: AnyObject,
        chooseAction: Selector,
        testAction: Selector
    ) -> NSMenu? {
        guard !agents.isEmpty else { return nil }
        let submenu = NSMenu(title: "Driver")
        for agent in agents {
            let item: NSMenuItem
            switch AgentSelectionPolicy.menuState(for: agent) {
            case .missingKey:
                item = NSMenuItem(
                    title: "\(agent.name) — \(agent.model) · Add API key in Deck",
                    action: nil,
                    keyEquivalent: ""
                )
                item.isEnabled = false
            case .needsModel:
                item = NSMenuItem(
                    title: "\(agent.name) — \(agent.model) · Pin a concrete model in Deck",
                    action: nil,
                    keyEquivalent: ""
                )
                item.isEnabled = false
            case .needsTest:
                item = NSMenuItem(
                    title: "\(agent.name) — \(agent.model) · Test to drive…",
                    action: busyTesting ? nil : testAction,
                    keyEquivalent: ""
                )
                item.target = busyTesting ? nil : target
                item.isEnabled = !busyTesting
                item.representedObject = agent.id
            case .drivable:
                item = NSMenuItem(
                    title: "\(agent.name) — \(agent.model) · \(agent.badgeText)",
                    action: chooseAction,
                    keyEquivalent: ""
                )
                item.target = target
                item.state = (activeID == agent.id) ? .on : .off
                item.representedObject = agent.id
            }
            item.image = AgentAvatarRenderer.menuItemImage(seed: agent.seed, color: agent.color)
            submenu.addItem(item)
        }
        return submenu
    }
}

@MainActor
public final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuDelegate {
    #if APEX_DRIVER_PRACTICE
    private let controller = PracticeRuntime.controller()
    private var practiceDisplays: [PracticeDisplay] = []

    private func displays() -> [PracticeDisplay] {
        NSScreen.screens.map { screen in
            let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber
            return PracticeDisplay(id: number?.uint32Value ?? 0, frame: screen.frame,
                                   visible: screen.visibleFrame, scale: screen.backingScaleFactor)
        }
    }
    #elseif APEX_DRIVER_FULL_DEV
    private let controller = FullDevRuntime.controller()
    private var termSource: DispatchSourceSignal?
    private var helperScreenCaptureAccess: Bool?
    #else
    private let controller = IslandController()
    #endif
    private let loginItem = LoginItemManager()
    private lazy var registrar = ShortcutRegistrar { [weak self] in self?.shortcutPressed() }
    private var panel: IslandPanel?
    private var hosting: IslandHostingView?
    private var item: NSStatusItem?
    private var consent: NSWindow?
    private var recorder: NSWindow?
    private var localKeys: Any?
    private var globalKeys: Any?
    private var shortcut = IslandShortcut.standard
    private var lastShortcut: ContinuousClock.Instant?
    private var selectedScreen: NSScreen?
    private var textRequested = false
    private var focus = FocusMemory<NSRunningApplication>()

    public func applicationDidFinishLaunching(_ notification: Notification) {
        #if APEX_DRIVER_PRACTICE
        guard NSRunningApplication.runningApplications(withBundleIdentifier: "dev.apexdeck.driver.practice")
            .allSatisfy({ $0.processIdentifier == getpid() || $0.isTerminated }) else {
            NSLog("[Driver Dev] Another practice Island is open. Quit it before starting a new one.")
            exit(1)
        }
        // An abruptly killed watcher cannot leave an input session running.
        let parent = getppid()
        guard parent > 1 else { exit(1) }
        _ = Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { _ in
            if getppid() != parent { exit(0) }
        }
        #else
        #if APEX_DRIVER_FULL_DEV
        guard NSRunningApplication.runningApplications(withBundleIdentifier: FullDevRuntime.bundleID)
            .allSatisfy({ $0.processIdentifier == getpid() || $0.isTerminated }) else {
            NSLog("[Full Dev] Another Full Dev Island is open. Quit it before starting a new one.")
            exit(1)
        }
        let parent = getppid()
        guard parent > 1 else { exit(1) }
        _ = Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { _ in
            if getppid() != parent { exit(0) }
        }
        signal(SIGTERM, SIG_IGN)
        let source = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
        source.setEventHandler { [weak self] in
            MainActor.assumeIsolated {
                self?.stop()
                self?.registrar.unregister()
                exit(0)
            }
        }
        source.resume()
        termSource = source
        #endif
        var voiceParts = VoiceEngineParts()
        voiceParts.makeCloudRoute = { [weak controller] in
            guard let controller else { throw VoiceEngineError.cloudUnavailable }
            return try await controller.makeCloudRoute()
        }
        controller.voiceEngine = LiveVoiceEngine(parts: voiceParts)
        #endif
        controller.observe { [weak self] in self?.refresh() }
        controller.onNeedsConsent = { [weak self] in self?.askConsent() }
        restoreShortcut()
        addStatusItem()
        controller.loadProfiles()
        #if APEX_DRIVER_FULL_DEV
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                let peers = try FullDevRuntime.verifyPeerHandshakes()
                print("[Full Dev Island] ready auth=host,helper host_pid=\(peers.hostPID) helper_pid=\(peers.helperPID) rev=\(FullDevRuntime.revision)")
                fflush(stdout)
                if let perms = try? FullDevRuntime.readHelperPermissions() {
                    DispatchQueue.main.async { [weak self] in
                        self?.helperScreenCaptureAccess = perms.screenCaptureAccess
                        self?.refresh()
                    }
                }
            } catch {
                fputs("[Full Dev Island] auth-failed: \(error)\n", stderr)
                fflush(stderr)
                exit(2)
            }
        }
        #endif
        let workspace = NSWorkspace.shared.notificationCenter
        for name in [NSWorkspace.willSleepNotification, NSWorkspace.screensDidSleepNotification,
                     NSWorkspace.sessionDidResignActiveNotification] {
            workspace.addObserver(self, selector: #selector(sessionUnavailable(_:)), name: name, object: nil)
        }
        DistributedNotificationCenter.default().addObserver(
            self, selector: #selector(sessionUnavailable(_:)), name: Notification.Name("com.apple.screenIsLocked"),
            object: nil, suspensionBehavior: .deliverImmediately)
        let backgroundLaunch = LoginItemManager.isBackgroundLaunch(
            appleEvent: NSAppleEventManager.shared().currentAppleEvent,
            arguments: ProcessInfo.processInfo.arguments
        )
        #if !APEX_DRIVER_PRACTICE
        if UserDefaults.standard.bool(forKey: "shortcutEnabled") {
            enableShortcut()
            if registrar.current == nil { return }
        }
        #endif
        if !backgroundLaunch {
            invoke()
        }
    }

    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        #if APEX_DRIVER_PRACTICE
        // Inspecting an app through Accessibility can also send reopen. After
        // Stop, only the explicit Driver Dev menu command may start a new run.
        guard controller.model.phase != .idle && controller.model.phase != .ended else { return false }
        #endif
        invoke()
        return false
    }

    public func applicationDidChangeScreenParameters(_ notification: Notification) {
        #if APEX_DRIVER_PRACTICE
        let current = displays()
        if PracticeDisplay.onlyDockInsetChanged(from: practiceDisplays, to: current) {
            practiceDisplays = current
            return
        }
        if controller.model.isVisible { NSLog("[Driver Dev] Stopping because the display layout changed") }
        #endif
        if controller.model.isVisible { stop() }
    }

    public func applicationWillTerminate(_ notification: Notification) {
        sessionUnavailable(notification)
        registrar.unregister()
        NSWorkspace.shared.notificationCenter.removeObserver(self)
        DistributedNotificationCenter.default().removeObserver(self)
    }

    @objc private func sessionUnavailable(_ notification: Notification) {
        focus.clear()
        TargetMemory.forget()
        stop()
        recorder?.close()
        recorder = nil
    }

    private func shortcutPressed() {
        let now = ContinuousClock.now
        let twice = lastShortcut.map { now - $0 < .milliseconds(400) } ?? false
        lastShortcut = twice ? nil : now
        invoke()
        if twice && controller.model.acceptsTextRequest {
            textRequested = true
            openRequestedText()
        }
    }

    private func openRequestedText() {
        guard textRequested, controller.model.canOpenText, !controller.busy else { return }
        textRequested = false
        controller.openText()
    }

    @objc private func invoke() {
        if let recorder {
            rememberFocus(preservingExisting: true)
            presentWindow(recorder, firstResponder: recorder.contentView)
            return
        }
        if let consent {
            rememberFocus(preservingExisting: true)
            presentWindow(consent)
            return
        }
        // The app the person is in right now, before the Island shows. Every goal sent from this
        // invocation binds that app, not whichever window was in front the first time.
        TargetMemory.remember()
        if controller.model.isVisible && controller.model.phase != .ended {
            panel?.orderFrontRegardless()
            return
        }
        selectedScreen = nil
        #if APEX_DRIVER_PRACTICE
        practiceDisplays = displays()
        #endif
        controller.reveal()
    }

    @objc private func enablePreview() { controller.changeSetting(.enable) }
    @objc private func disablePreview() { controller.changeSetting(.disable) }

    @objc private func emergencyOff() { controller.changeSetting(.emergency) }

    @objc private func togglePause() { controller.togglePause() }
    @objc private func toggleMute() { controller.toggleMute() }

    @objc private func stop() {
        lastShortcut = nil
        textRequested = false
        controller.stop()
    }

    private func rememberFocus(preservingExisting: Bool = false) {
        focus.remember(frontmost: NSWorkspace.shared.frontmostApplication,
                       current: .current,
                       preservingExisting: preservingExisting)
    }

    private func restoreFocus() {
        // Respect a manual switch to another app while a window was open.
        guard let previousApp = focus.takeForRestore(isActive: NSApp.isActive, isTerminated: { $0.isTerminated }) else {
            return
        }
        NSApp.yieldActivation(to: previousApp)
        previousApp.activate(options: [])
    }

    private func position(_ window: NSWindow) {
        if let frame = (selectedScreen ?? NSScreen.main)?.visibleFrame {
            let size = window.frame.size
            let origin = NSPoint(
                x: frame.midX - size.width / 2,
                y: frame.midY - size.height / 2 + frame.height * 0.08
            )
            window.setFrameOrigin(origin)
        } else {
            window.center()
        }
    }

    private func presentWindow(_ window: NSWindow, firstResponder: NSView? = nil) {
        // Cooperative NSApp.activate() is ignored when invoked from a global
        // shortcut while another app owns activation on macOS 14+.
        NSApp.activate(ignoringOtherApps: true)
        window.orderFrontRegardless()
        window.makeKeyAndOrderFront(nil)
        if let firstResponder { window.makeFirstResponder(firstResponder) }
    }

    private func currentLayout() -> IslandLayout? {
        if selectedScreen == nil {
            let pointer = NSEvent.mouseLocation
            selectedScreen = NSScreen.screens.first { $0.frame.contains(pointer) } ?? NSScreen.main
        }
        guard let screen = selectedScreen else { return nil }
        let notch = screen.safeAreaInsets.top > 0
        return IslandLayout(screen: screen.frame, visibleFrame: screen.visibleFrame,
                            left: notch ? screen.auxiliaryTopLeftArea : nil,
                            right: notch ? screen.auxiliaryTopRightArea : nil)
    }

    private func refresh() {
        updateStatusIcon()
        if controller.model.phase != .consent, let consent {
            self.consent = nil
            consent.close()
            restoreFocus()
        }
        if !controller.model.acceptsTextRequest { textRequested = false }
        if controller.model.phase == .ended { lastShortcut = nil }
        syncEscape()
        if !controller.canBecomeKey, let panel, panel.canTakeKey {
            panel.canTakeKey = false
            panel.makeFirstResponder(nil)
            // Relinquish WindowServer's key grab before submitting the text.
            panel.orderOut(nil)
            restoreFocus()
        }
        guard controller.model.isVisible else {
            panel?.orderOut(nil)
            selectedScreen = nil
            return
        }
        guard let layout = currentLayout() else { stop(); return }
        let open = controller.shelf != nil && controller.model.compactProgress(in: layout) == nil
        let frame = layout.panelFrame(shelfOpen: open)
        let view = IslandView(controller: controller, layout: layout, shelfOpen: open)
        let panel = self.panel ?? IslandPanel()
        self.panel = panel
        panel.setFrame(frame, display: true)
        if let hosting {
            hosting.rootView = view
        } else {
            let host = IslandHostingView(rootView: view)
            host.safeAreaRegions = []
            host.sizingOptions = []
            let container = IslandContainer(frame: NSRect(origin: .zero, size: frame.size))
            container.attach(host)
            panel.contentView = container
            hosting = host
        }
        hosting?.hitAreas = layout.hitAreas(shelfOpen: open)
        let enteringText = controller.canBecomeKey && !panel.canTakeKey
        if enteringText { rememberFocus() }
        panel.canTakeKey = controller.canBecomeKey
        if !panel.isVisible { panel.orderFrontRegardless() }
        if enteringText { panel.makeKeyAndOrderFront(nil) }
        // Register the actual covering frame, including the camera gap.
        // Read back a cleared cue only after installing the new hit areas.
        let actual = panel.frame
        controller.updateIslandRects([IslandRects.global(
            frame: actual, primaryScreenHeight: NSScreen.screens.first?.frame.height ?? frame.maxY)],
            presented: panel.isVisible && panel.windowNumber > 0 && actual.size == frame.size
                && actual.maxY == frame.maxY && abs(actual.minX - frame.minX) < 1)
        openRequestedText()
    }

    /// Never request Input Monitoring for Preview. The helper must independently
    /// handle physical Stop when the app is not key or cannot observe global keys.
    private func syncEscape() {
        guard controller.model.doubleEscapeStops else {
            if let localKeys { NSEvent.removeMonitor(localKeys) }
            if let globalKeys { NSEvent.removeMonitor(globalKeys) }
            localKeys = nil
            globalKeys = nil
            return
        }
        guard localKeys == nil else { return }
        localKeys = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard Self.isEscape(event) else { return event }
            return self?.controller.escapePressed() == true ? nil : event
        }
        if CGPreflightListenEventAccess() {
            globalKeys = NSEvent.addGlobalMonitorForEvents(matching: .keyDown) { [weak self] event in
                if Self.isEscape(event) { self?.controller.escapePressed() }
            }
        }
    }

    private static func isEscape(_ event: NSEvent) -> Bool {
        !event.isARepeat && event.keyCode == UInt16(kVK_Escape) &&
            event.modifierFlags.intersection([.control, .command, .option, .shift]).isEmpty
    }

    private func addStatusItem() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        let menu = NSMenu()
        menu.delegate = self
        item.menu = menu
        self.item = item
        updateStatusIcon()
    }

    private func updateStatusIcon() {
        #if APEX_DRIVER_PRACTICE
        item?.length = NSStatusItem.variableLength
        item?.button?.title = PracticeRuntime.planner ? "Dev · Terra" : "Driver Dev"
        item?.button?.toolTip = PracticeRuntime.title
        #elseif APEX_DRIVER_FULL_DEV
        let testing = controller.qualifyingTargetID != nil
        item?.length = NSStatusItem.variableLength
        item?.button?.imagePosition = .imageLeading
        item?.button?.title = testing ? " \(FullDevRuntime.menuTitle) · Testing…" : " \(FullDevRuntime.menuTitle)"
        if let agent = controller.activeAgent {
            let icon = AgentAvatarRenderer.menuBarImage(seed: agent.seed, color: agent.color)
            icon.accessibilityDescription = "\(FullDevRuntime.toolTip) · \(agent.name)"
            item?.button?.image = icon
            item?.button?.toolTip = "\(FullDevRuntime.toolTip) · \(agent.name)"
        } else {
            item?.button?.image = Self.idleStatusIcon()
            item?.button?.toolTip = FullDevRuntime.toolTip
        }
        #else
        // The menu closes as soon as Run Test is pressed. Keep progress visible.
        let testing = controller.qualifyingTargetID != nil
        item?.length = testing ? NSStatusItem.variableLength : NSStatusItem.squareLength
        item?.button?.imagePosition = testing ? .imageLeading : .imageOnly
        item?.button?.title = testing ? " Testing…" : ""
        if let agent = controller.activeAgent {
            let icon = AgentAvatarRenderer.menuBarImage(seed: agent.seed, color: agent.color)
            icon.accessibilityDescription = "ApexDriver · \(agent.name)"
            item?.button?.image = icon
            item?.button?.toolTip = "ApexDriver · \(agent.name)"
        } else {
            item?.button?.image = Self.idleStatusIcon()
            item?.button?.toolTip = "ApexDriver"
        }
        #endif
    }

    static func idleStatusIcon(from bundle: Bundle = .main) -> NSImage? {
        if let image = bundle.image(forResource: "ApexDriverTemplate") {
            image.isTemplate = true
            image.size = NSSize(width: 18, height: 18)
            image.accessibilityDescription = "ApexDriver"
            return image
        }
        return NSImage(systemSymbolName: "sparkle", accessibilityDescription: "ApexDriver")
    }

    public func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        if let result = controller.lastModelTest {
            menu.addItem(result.menuItem())
            menu.addItem(.separator())
        }
        if let agentMenu = DriverAgentMenu.makeSubmenu(
            agents: controller.agents,
            activeID: controller.activeAgent?.id,
            busyTesting: controller.qualifyingTargetID != nil,
            target: self,
            chooseAction: #selector(chooseAgent(_:)),
            testAction: #selector(chooseUntestedAgent(_:))
        ) {
            let header = NSMenuItem(
                title: DriverAgentMenu.title(
                    activeName: controller.activeAgent?.name,
                    isLive: controller.isLive,
                    paused: controller.paused
                ),
                action: nil,
                keyEquivalent: ""
            )
            header.submenu = agentMenu
            menu.addItem(header)
            menu.addItem(.separator())
        }
        menu.addItem(withTitle: "Open ApexDriver", action: #selector(invoke), keyEquivalent: "").target = self
        if controller.isLive && !controller.busy && !controller.liveMedia {
            if !controller.canBecomeKey {
                menu.addItem(withTitle: controller.paused ? "Resume" : "Pause",
                             action: #selector(togglePause), keyEquivalent: "").target = self
            }
            menu.addItem(withTitle: controller.muted ? "Unmute Preview" : "Mute Preview",
                         action: #selector(toggleMute), keyEquivalent: "").target = self
        }
        if controller.model.isVisible {
            #if APEX_DRIVER_PRACTICE
            let stopTitle = "Stop Practice"
            #else
            let stopTitle = "Stop Preview"
            #endif
            menu.addItem(withTitle: stopTitle, action: #selector(stop), keyEquivalent: "").target = self
        }
        #if APEX_DRIVER_PRACTICE
        menu.addItem(.separator())
        addAppearanceItem(to: menu)
        #else
        if controller.model.phase == .idle || controller.model.phase == .ended {
            menu.addItem(.separator())
            let enabled = registrar.current != nil
            menu.addItem(withTitle: (enabled ? "Disable " : "Enable ") + shortcut.label + " while running",
                         action: #selector(toggleShortcut), keyEquivalent: "").target = self
            menu.addItem(withTitle: "Change Shortcut…", action: #selector(recordShortcut), keyEquivalent: "").target = self
            switch loginItem.status {
            case .enabled:
                let login = menu.addItem(withTitle: "Open at Login", action: #selector(toggleLoginItem), keyEquivalent: "")
                login.target = self
                login.state = .on
            case .disabled:
                let login = menu.addItem(withTitle: "Open at Login", action: #selector(toggleLoginItem), keyEquivalent: "")
                login.target = self
                login.state = .off
            case .requiresApproval:
                menu.addItem(withTitle: "Approve Open at Login in System Settings…",
                             action: #selector(openLoginItemSettings), keyEquivalent: "").target = self
                menu.addItem(withTitle: "Disable Open at Login",
                             action: #selector(toggleLoginItem), keyEquivalent: "").target = self
            case .unavailable:
                let login = menu.addItem(withTitle: "Open at Login (Install App)", action: nil, keyEquivalent: "")
                login.isEnabled = false
            }
        }
        menu.addItem(.separator())
        addAppearanceItem(to: menu)
        menu.addItem(.separator())
        addDriverItems(to: menu)
        menu.addItem(.separator())
        if controller.setting == nil {
            // Bind the action to its displayed title. An asynchronous reply
            // while this menu is open must never invert the user's choice.
            if controller.previewDisabled {
                menu.addItem(withTitle: "Turn On Preview", action: #selector(enablePreview), keyEquivalent: "").target = self
            }
            if !controller.previewDisabled || controller.retryDisable {
                menu.addItem(withTitle: "Turn Off Preview", action: #selector(disablePreview), keyEquivalent: "").target = self
            }
        }
        menu.addItem(withTitle: "Turn Off ApexDriver and Unified Computer Use",
                     action: #selector(emergencyOff), keyEquivalent: "").target = self
        menu.addItem(.separator())
        #endif
        menu.addItem(withTitle: "Quit ApexDriver", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
    }

    // MARK: Model decisions, supervised clicks, voice, profile

    private func addDriverItems(to menu: NSMenu) {
        controller.loadProfiles()
        let decide = menu.addItem(withTitle: "Allow model decisions", action: #selector(toggleDecide), keyEquivalent: "")
        decide.target = self
        decide.state = controller.capabilities["decide"] == true ? .on : .off
        let supervised = menu.addItem(withTitle: "Allow supervised clicks…", action: #selector(toggleSupervised), keyEquivalent: "")
        supervised.target = self
        supervised.state = controller.capabilities["supervised"] == true ? .on : .off
        let autopilotAvailable = controller.capabilities["supervised"] == true
        // Without an action the item is disabled by the menu itself; the host refuses it without supervised anyway.
        let autopilot = menu.addItem(withTitle: "Act without asking (Autopilot)…",
                                     action: autopilotAvailable ? #selector(toggleAutopilot) : nil, keyEquivalent: "")
        autopilot.target = autopilotAvailable ? self : nil
        autopilot.state = controller.capabilities["autopilot"] == true ? .on : .off

        let voice = NSMenuItem(title: "Voice", action: nil, keyEquivalent: "")
        let voiceMenu = NSMenu(title: "Voice")
        for (title, mode, provider, action) in [("Off", VoiceMode.off, CloudProvider?.none, #selector(voiceOff)),
                                                ("On this Mac", .local, nil, #selector(voiceLocal)),
                                                ("Cloud · OpenAI…", .cloud, .openai, #selector(voiceCloudOpenAI)),
                                                ("Cloud · Gemini…", .cloud, .gemini, #selector(voiceCloudGemini)),
                                                ("Live screen + mic · Gemini…", .live, nil, #selector(voiceLive))] {
            let item = voiceMenu.addItem(withTitle: title, action: action, keyEquivalent: "")
            item.target = self
            item.state = controller.voiceMode == mode && (provider == nil || provider == controller.cloudProvider) ? .on : .off
        }
        voice.submenu = voiceMenu
        voice.isEnabled = controller.canChooseProfile
        let cloudName = controller.cloudProvider == .openai ? "Cloud · OpenAI" : "Cloud · Gemini"
        voice.title = "Voice: " + (["off": "Off", "local": "On this Mac", "cloud": cloudName, "live": "Live screen + mic"][controller.voiceMode.rawValue] ?? "Off")
        menu.addItem(voice)

        let model = NSMenuItem(title: "Model", action: nil, keyEquivalent: "")
        if controller.profiles.isEmpty {
            model.title = "No qualified model yet"
            model.isEnabled = false
        } else {
            let list = NSMenu(title: "Model")
            for profile in controller.profiles {
                let item = list.addItem(withTitle: profile.name, action: controller.canChooseProfile ? #selector(chooseModel(_:)) : nil,
                                        keyEquivalent: "")
                item.target = self
                item.representedObject = profile.id
                item.state = controller.selectedProfile == profile.id ? .on : .off
            }
            model.title = "Model: " + (controller.profiles.first { $0.id == controller.selectedProfile }?.name ?? "Choose…")
            model.submenu = list
        }
        menu.addItem(model)

        let testItem = NSMenuItem(title: "Test a model…", action: nil, keyEquivalent: "")
        if controller.qualifyingTargetID != nil {
            testItem.title = "Testing model…"
            testItem.isEnabled = false
        } else if controller.qualifyTargets.isEmpty {
            testItem.isEnabled = false
        } else {
            let targetsMenu = NSMenu(title: "Test a model…")
            for target in controller.qualifyTargets {
                let status = target.qualified == "none" ? "Not qualified" : target.qualified
                let entry = targetsMenu.addItem(withTitle: "\(target.name) (\(status))",
                                                action: #selector(testModel(_:)),
                                                keyEquivalent: "")
                entry.target = self
                entry.representedObject = target.id
            }
            testItem.submenu = targetsMenu
        }
        menu.addItem(testItem)
        #if APEX_DRIVER_FULL_DEV
        menu.addItem(.separator())
        let captureTitle: String
        switch helperScreenCaptureAccess {
        case true:
            captureTitle = "Screen Recording: On (screenshots enabled)"
        case false:
            captureTitle = "Screen Recording off (text-only mode)"
        case nil:
            captureTitle = "Screen Recording: Checking…"
        }
        let captureStatus = menu.addItem(withTitle: captureTitle, action: nil, keyEquivalent: "")
        captureStatus.isEnabled = false
        if helperScreenCaptureAccess == false {
            let openSettings = menu.addItem(
                withTitle: "Open Screen Recording Settings…",
                action: #selector(openScreenRecordingSettings),
                keyEquivalent: ""
            )
            openSettings.target = self
        }
        let recheck = menu.addItem(
            withTitle: "Recheck Screen Recording",
            action: #selector(recheckScreenRecording),
            keyEquivalent: ""
        )
        recheck.target = self
        #endif
    }

    private func addAppearanceItem(to menu: NSMenu) {
        let appearance = NSMenuItem(title: "Appearance: \(controller.finish.label)", action: nil, keyEquivalent: "")
        let appearanceMenu = NSMenu(title: "Appearance")
        let glass = appearanceMenu.addItem(withTitle: IslandFinish.glass.label, action: #selector(chooseGlass), keyEquivalent: "")
        glass.target = self
        glass.state = controller.finish == .glass ? .on : .off
        let black = appearanceMenu.addItem(withTitle: IslandFinish.black.label, action: #selector(chooseBlack), keyEquivalent: "")
        black.target = self
        black.state = controller.finish == .black ? .on : .off
        appearance.submenu = appearanceMenu
        menu.addItem(appearance)
    }

    /// Native confirmation first; nothing is sent unless the person agrees.
    private func confirm(_ title: String, _ detail: String, button: String) -> Bool {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = detail
        alert.addButton(withTitle: button)
        alert.addButton(withTitle: "Cancel")
        alert.alertStyle = .warning
        NSApp.activate(ignoringOtherApps: true)
        return alert.runModal() == .alertFirstButtonReturn
    }

    @objc private func toggleDecide() {
        controller.setCapability("decide", on: controller.capabilities["decide"] != true)
    }

    @objc private func toggleSupervised() {
        if controller.capabilities["supervised"] == true {
            controller.setCapability("supervised", on: false)
        } else if confirm("Allow supervised clicks?",
                          "ApexDriver may click, scroll, fill one field at a time, switch apps and restore minimized windows. " +
                          "Each action waits for you to press ⌘↵. Esc declines.", button: "Allow") {
            controller.setCapability("supervised", on: true)
        }
    }

    @objc private func toggleAutopilot() {
        if controller.capabilities["autopilot"] == true {
            controller.setCapability("autopilot", on: false)
        } else if confirm("Turn on Autopilot?",
                          "ApexDriver will click, scroll, fill fields, switch apps and restore minimized windows without waiting for ⌘↵. " +
                          "When it works out the steps itself, it still waits for ⌘↵ before \(ConsentCopy.alwaysAsks). " +
                          "It never types passwords, codes or payment details. " +
                          "Moving the mouse, typing, Esc or Stop takes control back at once.", button: "Turn on") {
            controller.setCapability("autopilot", on: true)
        }
    }

    #if APEX_DRIVER_FULL_DEV
    @objc private func openScreenRecordingSettings() {
        _ = FullDevRuntime.openScreenRecordingSettings()
    }

    @objc private func recheckScreenRecording() {
        DispatchQueue.global(qos: .userInitiated).async {
            let perms = try? FullDevRuntime.readHelperPermissions()
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.helperScreenCaptureAccess = perms?.screenCaptureAccess
                if let perms {
                    let message = perms.screenCaptureAccess
                        ? "Screen Recording is on — screenshots are enabled"
                        : "Screen Recording is still off for Unified Computer Use Full Dev — text-only mode"
                    let kind: ShelfKind = perms.screenCaptureAccess ? .status : .warn
                    self.controller.showNotice(message, kind: kind)
                } else {
                    self.controller.showNotice("Could not check Screen Recording status", kind: .warn)
                }
                self.refresh()
            }
        }
    }
    #endif

    @objc private func voiceOff() { controller.chooseVoice(.off) }
    @objc private func voiceLocal() {
        controller.chooseVoice(.local)
        controller.setCapability("voice_local", on: true)
    }
    @objc private func voiceLive() {
        guard controller.canChooseProfile, confirm("Enable Live screen and microphone?",
            "This enables cloud voice. Each Live session asks before streaming your main display and microphone to Google Gemini Live. Requires a Gemini API key, macOS 14.2 or later, Screen Recording, Speech Recognition and microphone access. API charges may apply.",
            button: "Enable Live") else { return }
        controller.chooseVoice(.live)
        controller.setCapability("voice_cloud", on: true)
    }
    @objc private func voiceCloudOpenAI() { chooseCloud(.openai, "OpenAI") }
    @objc private func voiceCloudGemini() { chooseCloud(.gemini, "Google Gemini") }
    private func chooseCloud(_ provider: CloudProvider, _ name: String) {
        guard confirm("Use cloud voice?",
                      "Your speech leaves this Mac and goes to \(name) to be turned into text. " +
                      "Nothing is recorded by ApexDriver.", button: "Use Cloud Voice") else { return }
        controller.chooseVoice(.cloud, provider: provider)
        controller.setCapability("voice_cloud", on: true)
    }
    @objc private func chooseModel(_ sender: NSMenuItem) {
        controller.chooseProfile(sender.representedObject as? String)
    }

    @objc private func chooseAgent(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? String else { return }
        controller.chooseAgent(id)
    }

    @objc private func chooseUntestedAgent(_ sender: NSMenuItem) {
        guard controller.qualifyingTargetID == nil,
              let agentID = sender.representedObject as? String else { return }
        if let target = controller.qualifyTargets.first(where: { $0.agentID == agentID || $0.id == "agent:\(agentID)" }) {
            promptQualify(target)
        } else {
            controller.chooseAgent(agentID)
        }
    }

    @objc private func chooseGlass() { controller.setFinish(.glass) }
    @objc private func chooseBlack() { controller.setFinish(.black) }

    private func promptQualify(_ target: QualifyTarget) {
        let message: String
        if target.route == "subscription" {
            message = "Runs 20 synthetic safety checks (plus up to 3 image checks if supported) " +
                "using your signed-in CLI subscription. This uses your subscription quota, not API credits."
        } else {
            message = "Runs 20 synthetic safety checks (plus up to 3 image checks if supported) " +
                "on your saved Deck API connection. This uses a few cents on your API account."
        }
        guard confirm("Test \(target.name) for ApexDriver?",
                      message,
                      button: "Run Test") else { return }
        controller.qualifyTarget(target.id)
    }

    @objc private func testModel(_ sender: NSMenuItem) {
        guard controller.qualifyingTargetID == nil,
              let id = sender.representedObject as? String,
              let target = controller.qualifyTargets.first(where: { $0.id == id }) else { return }
        promptQualify(target)
    }

    private func restoreShortcut() {
        guard let saved = UserDefaults.standard.dictionary(forKey: "shortcut"),
              let key = saved["key"] as? Int, let mods = saved["modifiers"] as? Int,
              let code = UInt32(exactly: key), let flags = UInt32(exactly: mods) else { return }
        let candidate = IslandShortcut(keyCode: code, modifiers: flags)
        if candidate.isUsable { shortcut = candidate }
    }

    @objc private func toggleShortcut() {
        if registrar.current == nil { enableShortcut() }
        else {
            registrar.unregister()
            UserDefaults.standard.set(false, forKey: "shortcutEnabled")
        }
    }

    private func enableShortcut() {
        if registerShortcut(shortcut) {
            UserDefaults.standard.set(true, forKey: "shortcutEnabled")
        }
    }

    private func registerShortcut(_ candidate: IslandShortcut) -> Bool {
        switch registrar.register(candidate) {
        case .registered: return true
        case .taken:
            controller.showShortcutNote("Shortcut in use. Choose another in the menu.")
        case .invalid:
            controller.showShortcutNote("Couldn’t register the shortcut. Try again.")
        }
        return false
    }

    @objc private func toggleLoginItem() {
        guard recorder == nil, !controller.model.isVisible || controller.model.phase == .ended else { return }
        switch loginItem.toggle() {
        case .enabled:
            if registrar.current == nil {
                if registerShortcut(shortcut) {
                    UserDefaults.standard.set(true, forKey: "shortcutEnabled")
                    controller.showShortcutNote("Open at Login and \(shortcut.label) are on.", kind: .status)
                }
            } else {
                controller.showShortcutNote("ApexDriver will open at login.", kind: .status)
            }
        case .disabled:
            controller.showShortcutNote("ApexDriver won’t open at login.", kind: .status)
        case .requiresApproval:
            if registrar.current == nil { enableShortcut() }
            controller.showShortcutNote("Approve ApexDriver in Login Items settings.", kind: .warn)
        case .failedToEnable:
            controller.showShortcutNote("Couldn’t turn on Open at Login. Reinstall ApexDriver.", kind: .warn)
        case .failedToDisable:
            controller.showShortcutNote("Couldn’t turn off Open at Login.", kind: .warn)
        case .unavailable:
            controller.showShortcutNote("Install ApexDriver in Applications to open at login.", kind: .warn)
        }
    }

    @objc private func openLoginItemSettings() {
        loginItem.openSettings()
    }

    @objc private func recordShortcut() {
        if let recorder {
            rememberFocus(preservingExisting: true)
            presentWindow(recorder, firstResponder: recorder.contentView)
            return
        }
        guard !controller.model.isVisible || controller.model.phase == .ended else { return }
        rememberFocus()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 370, height: 100),
                              styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.collectionBehavior.insert(.moveToActiveSpace)
        recorder = window
        window.title = "ApexDriver Shortcut"
        let field = ShortcutField(frame: window.contentView!.bounds)
        field.onChange = { [weak self] next in
            guard let self else { return }
            self.recorder?.close()
            self.recorder = nil
            self.restoreFocus()
            guard let next else { return }
            if self.registerShortcut(next) {
                self.shortcut = next
                UserDefaults.standard.set(["key": Int(next.keyCode), "modifiers": Int(next.modifiers)], forKey: "shortcut")
                UserDefaults.standard.set(true, forKey: "shortcutEnabled")
                self.controller.showShortcutNote("Shortcut set to \(next.label)", kind: .status)
            }
        }
        let label = NSTextField(wrappingLabelWithString:
            "Press a shortcut with Option, Control or Command to enable it while running. Esc cancels.")
        label.frame = field.bounds.insetBy(dx: 20, dy: 18)
        field.addSubview(label)
        window.contentView = field
        position(window)
        presentWindow(window, firstResponder: field)
    }

    private func askConsent() {
        guard consent == nil else { return }
        rememberFocus()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: controller.liveMedia ? 520 : 400, height: controller.liveMedia ? 540 : 425),
                              styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.collectionBehavior.insert(.moveToActiveSpace)
        consent = window
        #if APEX_DRIVER_PRACTICE
        window.title = PracticeRuntime.title
        let body = NSTextField(wrappingLabelWithString: PracticeRuntime.planner ? """
            This test uses your Codex subscription (gpt-6.1-terra). It sends your instructions, practice window controls and text, and step results to OpenAI. Use sample data only. No screenshots or microphone audio are sent.

            Try “Select Blue cable, put test in Note, then click Apply once.” Approve each action with ⌘↵. Esc declines. Double Esc stops.

            Only the practice window can be controlled. Saving code closes this session and starts fresh.
            """ : """
            This session controls only its own practice window. No microphone or paid model is used.

            Try “select Blue cable”, then “Type test into Note”. Approve clicks, typing and scrolling with ⌘↵. Esc declines.

            Saving code restarts practice and clears the window.
            """)
        #else
        window.title = "Start an ApexDriver preview?"
        var text = controller.consentText()
        #if APEX_DRIVER_FULL_DEV
        if helperScreenCaptureAccess == false {
            text += "\n\nScreen Recording is off for Unified Computer Use Full Dev.app — running in text-only mode until you enable it in System Settings → Privacy & Security → Screen & System Audio Recording."
        }
        #endif
        let body = NSTextField(wrappingLabelWithString: text)
        #endif
        body.frame = NSRect(x: 20, y: 65, width: controller.liveMedia ? 480 : 360, height: controller.liveMedia ? 455 : 340)
        let start = NSButton(title: "Start Preview", target: self, action: #selector(consentGiven))
        #if APEX_DRIVER_PRACTICE
        start.title = PracticeRuntime.planner ? "Use Codex" : "Start Practice"
        #endif
        let decline = NSButton(title: "Not Now", target: self, action: #selector(consentDeclined))
        decline.keyEquivalent = "\u{1b}"
        let buttons = NSStackView(views: [decline, start])
        buttons.spacing = 10
        buttons.frame = NSRect(x: controller.liveMedia ? 280 : 160, y: 16, width: 220, height: 34)
        window.contentView?.addSubview(body)
        window.contentView?.addSubview(buttons)
        position(window)
        presentWindow(window)
    }

    @objc private func consentGiven() { controller.consentGiven() }
    @objc private func consentDeclined() { controller.consentDeclined() }
}
