import AppKit
import Carbon.HIToolbox
import SwiftUI

@MainActor
public final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuDelegate {
    private let controller = IslandController()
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
    private var previousApp: NSRunningApplication?

    public func applicationDidFinishLaunching(_ notification: Notification) {
        controller.observe { [weak self] in self?.refresh() }
        controller.onNeedsConsent = { [weak self] in self?.askConsent() }
        restoreShortcut()
        addStatusItem()
        let workspace = NSWorkspace.shared.notificationCenter
        for name in [NSWorkspace.willSleepNotification, NSWorkspace.screensDidSleepNotification,
                     NSWorkspace.sessionDidResignActiveNotification] {
            workspace.addObserver(self, selector: #selector(sessionUnavailable(_:)), name: name, object: nil)
        }
        DistributedNotificationCenter.default().addObserver(
            self, selector: #selector(sessionUnavailable(_:)), name: Notification.Name("com.apple.screenIsLocked"),
            object: nil, suspensionBehavior: .deliverImmediately)
        if UserDefaults.standard.bool(forKey: "shortcutEnabled") {
            enableShortcut()
            if registrar.current == nil { return }
        }
        invoke()
    }

    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        invoke()
        return false
    }

    public func applicationDidChangeScreenParameters(_ notification: Notification) {
        if controller.model.isVisible { stop() }
    }

    public func applicationWillTerminate(_ notification: Notification) {
        sessionUnavailable(notification)
        registrar.unregister()
        NSWorkspace.shared.notificationCenter.removeObserver(self)
        DistributedNotificationCenter.default().removeObserver(self)
    }

    @objc private func sessionUnavailable(_ notification: Notification) {
        previousApp = nil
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
        guard textRequested, controller.model.phase == .ready, !controller.busy else { return }
        textRequested = false
        controller.openText()
    }

    @objc private func invoke() {
        guard recorder == nil else { recorder?.makeKeyAndOrderFront(nil); return }
        if let consent { consent.makeKeyAndOrderFront(nil); return }
        if controller.model.isVisible && controller.model.phase != .ended {
            panel?.orderFrontRegardless()
            return
        }
        selectedScreen = nil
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

    private func rememberFocus() {
        let front = NSWorkspace.shared.frontmostApplication
        previousApp = front == .current ? nil : front
    }

    private func restoreFocus() {
        defer { previousApp = nil }
        // Respect a manual switch to another app while a window was open.
        guard NSApp.isActive, let previousApp, !previousApp.isTerminated else { return }
        NSApp.yieldActivation(to: previousApp)
        previousApp.activate(options: [])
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
        let open = controller.shelf != nil
        let bounds = layout.exclusion
        let height = IslandLayout.barHeight + (open ? IslandLayout.shelfHeight : 0)
        let frame = NSRect(x: bounds.minX, y: bounds.maxY - height, width: bounds.width, height: height)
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
        item.button?.image = NSImage(systemSymbolName: "sparkle", accessibilityDescription: "ApexDriver")
        item.button?.toolTip = "ApexDriver"
        let menu = NSMenu()
        menu.delegate = self
        item.menu = menu
        self.item = item
    }

    public func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        menu.addItem(withTitle: "Open ApexDriver", action: #selector(invoke), keyEquivalent: "").target = self
        if controller.isLive && !controller.busy {
            if !controller.canBecomeKey {
                menu.addItem(withTitle: controller.paused ? "Resume" : "Pause",
                             action: #selector(togglePause), keyEquivalent: "").target = self
            }
            menu.addItem(withTitle: controller.muted ? "Unmute Preview" : "Mute Preview",
                         action: #selector(toggleMute), keyEquivalent: "").target = self
        }
        if controller.model.isVisible {
            menu.addItem(withTitle: "Stop Preview", action: #selector(stop), keyEquivalent: "").target = self
        }
        if controller.model.phase == .idle || controller.model.phase == .ended {
            menu.addItem(.separator())
            let enabled = registrar.current != nil
            menu.addItem(withTitle: (enabled ? "Disable " : "Enable ") + shortcut.label + " while running",
                         action: #selector(toggleShortcut), keyEquivalent: "").target = self
            menu.addItem(withTitle: "Change Shortcut…", action: #selector(recordShortcut), keyEquivalent: "").target = self
        }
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
        menu.addItem(withTitle: "Quit ApexDriver", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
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

    @objc private func recordShortcut() {
        if let recorder { recorder.makeKeyAndOrderFront(nil); return }
        guard !controller.model.isVisible || controller.model.phase == .ended else { return }
        rememberFocus()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 370, height: 100),
                              styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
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
                self.controller.showShortcutNote("Shortcut set to \(next.label)")
            }
        }
        let label = NSTextField(wrappingLabelWithString:
            "Press a shortcut with Option, Control or Command to enable it while running. Esc cancels.")
        label.frame = field.bounds.insetBy(dx: 20, dy: 18)
        field.addSubview(label)
        window.contentView = field
        window.center()
        window.makeKeyAndOrderFront(nil)
        NSApp.activate()
        window.makeFirstResponder(field)
    }

    private func askConsent() {
        guard consent == nil else { return }
        rememberFocus()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 175),
                              styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        consent = window
        window.title = "Start an ApexDriver preview?"
        let body = NSTextField(wrappingLabelWithString:
            "This local preview reserves the desktop for up to two minutes. Typed instructions stay on this Mac. " +
            "The microphone, screen capture and computer control stay off.")
        body.frame = NSRect(x: 20, y: 65, width: 360, height: 90)
        let start = NSButton(title: "Start Preview", target: self, action: #selector(consentGiven))
        let decline = NSButton(title: "Not Now", target: self, action: #selector(consentDeclined))
        decline.keyEquivalent = "\u{1b}"
        let buttons = NSStackView(views: [decline, start])
        buttons.spacing = 10
        buttons.frame = NSRect(x: 160, y: 16, width: 220, height: 34)
        window.contentView?.addSubview(body)
        window.contentView?.addSubview(buttons)
        window.center()
        window.makeKeyAndOrderFront(nil)
        NSApp.activate()
    }

    @objc private func consentGiven() { controller.consentGiven() }
    @objc private func consentDeclined() { controller.consentDeclined() }
}
