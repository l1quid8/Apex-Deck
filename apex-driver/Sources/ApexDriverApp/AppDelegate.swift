import AppKit
import SwiftUI

/// Wires the panel, the menu bar item, the shortcut and the consent sheet to
/// the controller. Nothing here talks to the network or the microphone.
@MainActor
public final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuDelegate {
    private let controller: IslandController
    private let registrar: ShortcutRegistrar
    private var panel: IslandPanel?
    private var hosting: IslandHostingView<AnyView>?
    private var item: NSStatusItem?
    private var consent: NSWindow?
    private var pauseItem: NSMenuItem?
    private var stopItem: NSMenuItem?
    private var previewItem: NSMenuItem?
    private var shelfVisible = false
    private var shortcut = IslandShortcut.standard

    public override init() {
        let controller = IslandController(makeRuntime: { RuntimeChoice.restore().make() })
        self.controller = controller
        var fire: (() -> Void)?
        registrar = ShortcutRegistrar { fire?() }
        super.init()
        fire = { [weak self] in self?.invoke() }
        controller.onNeedsConsent = { [weak self] in self?.askConsent() }
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        // Wire the panel before anything can change state, so a notice raised
        // during launch is actually drawn.
        controller.observe { [weak self] in self?.refresh() }
        restoreShortcut()
        addStatusItem()
        let hint = "\(shortcut.label) is already in use. Pick another from the menu bar item."
        let badHint = "That shortcut cannot be used. Pick another from the menu bar item."
        switch registrar.register(shortcut) {
        case .registered: break
        case .taken: controller.showShortcutConflict(hint)
        case .invalid: controller.showShortcutConflict(badHint)
        }
    }

    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    // MARK: Reveal

    private var lastInvoke = ContinuousClock.now - .seconds(10)

    /// Option+Space, the menu bar item and the Dock all land here. Repeated
    /// invocation re-fronts the same HUD; it never starts a second session.
    /// Option+Space twice opens text entry, as does the keyboard icon.
    @objc public func invoke() {
        let now = ContinuousClock.now
        let twice = now - lastInvoke < .milliseconds(450)
        lastInvoke = now
        if controller.isActive {
            if twice { controller.openText() } else { front() }
            return
        }
        controller.reveal()
        front()
    }

    /// Launched again from Finder, the Dock, Applications or the Deck launcher
    /// while already resident: reveal the same HUD.
    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        invoke()
        return true
    }

    private func front() {
        refresh()
        guard let panel, controller.model.isVisible else { return }
        if controller.canBecomeKey {
            panel.makeKeyAndOrderFront(nil)
        } else {
            panel.orderFrontRegardless()
        }
    }

    // MARK: Panel

    private func makePanel() -> IslandPanel {
        let panel = IslandPanel()
        let host = IslandHostingView(rootView: AnyView(IslandView(controller: controller,
                                                                 layout: currentLayout() ?? emptyLayout,
                                                                 shelfOpen: shelfVisible,
                                                                 actions: actions)),
                                     shape: { [weak self] in self?.shape() ?? [] })
        // A flipped container keeps NSHostingView's own size from resizing the
        // panel; the panel frame comes from layout alone.
        let container = IslandContainer(frame: NSRect(x: 0, y: 0, width: 400, height: IslandLayout.barHeight))
        container.attach(host)
        panel.contentView = container
        hosting = host
        return panel
    }

    private var actions: IslandActions {
        IslandActions(
            mute: { [weak self] in self?.controller.toggleMute() },
            pause: { [weak self] in self?.controller.togglePause() },
            stop: { [weak self] in self?.controller.stop() },
            text: { [weak self] in self?.controller.openText() },
            details: { [weak self] in self?.controller.showDetails() },
            copy: { [weak self] in self?.controller.copyShelf() }
        )
    }

    private var emptyLayout: IslandLayout {
        IslandLayout(screen: CGRect(x: 0, y: 0, width: 400, height: 300), left: nil, right: nil)!
    }

    private func currentLayout() -> IslandLayout? {
        IslandPlacement.current(screens: Self.screens(), pointer: NSEvent.mouseLocation)
    }

    private static func screens() -> [IslandScreen] {
        NSScreen.screens.map {
            IslandScreen(frame: $0.frame,
                         visibleFrame: $0.visibleFrame,
                         leftArea: $0.auxiliaryTopLeftArea,
                         rightArea: $0.auxiliaryTopRightArea)
        }
    }

    private func union(_ rects: [CGRect]) -> CGRect {
        rects.dropFirst().reduce(rects.first ?? .zero) { $0.union($1) }
    }

    /// Local hit areas: each wing, plus the shelf while it is open. Everything
    /// else lets the click fall through to the app underneath.
    private func shape() -> [CGRect] {
        guard let layout = currentLayout() else { return [] }
        return layout.hitAreas(shelfOpen: shelfVisible)
    }

    /// Re-lays out after every state change, and hides the panel when idle,
    /// stopped or otherwise nothing is on screen.
    private func refresh() {
        dismissOrphanedConsent()
        guard controller.model.isVisible else {
            panel?.orderOut(nil)
            panel?.canTakeKey = false
            shelfVisible = false
            updateStatusItem()
            return
        }
        let panel = self.panel ?? makePanel()
        self.panel = panel
        let open = controller.shelf != nil && !controller.isIdle
        shelfVisible = open
        guard let layout = currentLayout() else {
            panel.orderOut(nil)
            updateStatusItem()
            return
        }
        let bounds = open ? layout.exclusion : union(layout.placement.wings)
        panel.setFrame(NSRect(x: bounds.minX, y: bounds.minY,
                              width: bounds.width, height: bounds.height), display: false)
        hosting?.rootView = AnyView(IslandView(controller: controller, layout: layout,
                                               shelfOpen: open, actions: actions))
        hosting?.shape = { [weak self] in self?.shape() ?? [] }
        panel.canTakeKey = controller.canBecomeKey
        if controller.canBecomeKey {
            panel.makeKeyAndOrderFront(nil)
        } else if !panel.isVisible {
            panel.orderFrontRegardless()
        }
        updateStatusItem()
    }

    private func updateStatusItem() {
        item?.button?.image = NSImage(systemSymbolName: controller.isLive ? "waveform" : "sparkle",
                                      accessibilityDescription: "ApexDriver")
        item?.button?.toolTip = "ApexDriver · \(shortcut.label)"
    }

    // MARK: Menu

    private func addStatusItem() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.button?.image = NSImage(systemSymbolName: "sparkle", accessibilityDescription: "ApexDriver")
        item.button?.toolTip = "ApexDriver · \(shortcut.label)"
        let menu = NSMenu()
        menu.delegate = self
        menu.addItem(withTitle: "Open ApexDriver", action: #selector(invoke), keyEquivalent: "").target = self
        menu.addItem(.separator())
        let pause = NSMenuItem(title: "Pause Session", action: #selector(pauseFromMenu), keyEquivalent: "")
        pause.target = self
        pauseItem = pause
        menu.addItem(pause)
        let stop = NSMenuItem(title: "Stop Session", action: #selector(stopFromMenu), keyEquivalent: "")
        stop.target = self
        stopItem = stop
        menu.addItem(stop)
        menu.addItem(.separator())
        let preview = NSMenuItem(title: "Preview the Interface Only", action: #selector(togglePreview(_:)),
                                 keyEquivalent: "")
        preview.target = self
        previewItem = preview
        menu.addItem(preview)
        menu.addItem(withTitle: "Change Shortcut…", action: #selector(recordShortcut), keyEquivalent: "").target = self
        menu.addItem(.separator())
        menu.addItem(withTitle: "Quit ApexDriver", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        item.menu = menu
        self.item = item
        updateStatusItem()
    }

    public func menuNeedsUpdate(_ menu: NSMenu) {
        pauseItem?.title = controller.paused ? "Resume Session" : "Pause Session"
        pauseItem?.isEnabled = controller.model.phase == .ready || controller.model.phase == .paused
        stopItem?.isEnabled = controller.isActive || controller.model.phase == .ended
        previewItem?.state = RuntimeChoice.restore() == .preview ? .on : .off
        updateStatusItem()
    }

    @objc private func pauseFromMenu() { controller.togglePause() }

    @objc private func stopFromMenu() { controller.stop() }

    @objc private func togglePreview(_ sender: NSMenuItem) {
        let next: RuntimeChoice = RuntimeChoice.restore() == .preview ? .installed : .preview
        next.persist()
        sender.state = next == .preview ? .on : .off
    }

    // MARK: Shortcut

    private func restoreShortcut() {
        guard let saved = UserDefaults.standard.dictionary(forKey: "shortcut"),
              let key = saved["key"] as? Int, let mods = saved["modifiers"] as? Int,
              key >= 0, mods >= 0 else { return }
        let candidate = IslandShortcut(keyCode: UInt32(key), modifiers: UInt32(mods))
        if candidate.isUsable { shortcut = candidate }
    }

    private func persistShortcut() {
        UserDefaults.standard.set(["key": Int(shortcut.keyCode), "modifiers": Int(shortcut.modifiers)],
                                  forKey: "shortcut")
    }

    @objc private func recordShortcut() {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 380, height: 132),
                              styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.title = "ApexDriver Shortcut"
        let field = ShortcutField(frame: NSRect(x: 0, y: 0, width: 160, height: 34))
        field.shortcut = shortcut
        field.onChange = { [weak self] next in self?.apply(next, from: window) }
        let label = NSTextField(wrappingLabelWithString:
            "Press the keys you want. Esc keeps the current shortcut. " +
            "If the shortcut is already used by another app, ApexDriver says so and keeps the old one.")
        label.font = .systemFont(ofSize: 12)
        let stack = NSStackView(views: [label, field])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 12
        stack.edgeInsets = NSEdgeInsets(top: 16, left: 18, bottom: 16, right: 18)
        stack.frame = window.contentView!.bounds
        stack.autoresizingMask = [.width, .height]
        window.contentView?.addSubview(stack)
        window.center()
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        window.makeFirstResponder(field)
        field.startRecording()
    }

    private func apply(_ next: IslandShortcut, from window: NSWindow) {
        let previous = shortcut
        switch registrar.register(next) {
        case .registered:
            shortcut = next
            persistShortcut()
            controller.showShortcutRegistered("Shortcut is now \(next.label)")
        case .taken, .invalid:
            _ = registrar.register(previous)
            controller.showShortcutConflict("\(next.label) is already in use. Keeping \(previous.label).")
        }
        window.close()
    }

    // MARK: Consent

    private func askConsent() {
        guard consent == nil else { return }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 420, height: 200),
                              styleMask: [.titled], backing: .buffered, defer: false)
        window.title = "ApexDriver"
        window.isReleasedWhenClosed = false
        let body = NSTextField(wrappingLabelWithString:
            "ApexDriver will watch this Mac while the session runs and act on what you ask. " +
            "Preview only for now: no microphone and no computer control yet. " +
            "Stop at any time with the Island, double Escape, or by quitting ApexDriver.")
        body.font = .systemFont(ofSize: 12.5)
        let allow = NSButton(title: "Start Session", target: self, action: #selector(consentGiven))
        allow.keyEquivalent = "\r"
        allow.bezelStyle = .rounded
        let decline = NSButton(title: "Not Now", target: self, action: #selector(consentDeclined))
        decline.keyEquivalent = "\u{1b}"
        decline.bezelStyle = .rounded
        let buttons = NSStackView(views: [decline, allow])
        buttons.spacing = 10
        let stack = NSStackView(views: [body, buttons])
        stack.orientation = .vertical
        stack.alignment = .trailing
        stack.spacing = 18
        stack.edgeInsets = NSEdgeInsets(top: 20, left: 20, bottom: 18, right: 20)
        body.alignment = .left
        stack.setFrameSize(NSSize(width: 420, height: 200))
        window.contentView = stack
        window.center()
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        consent = window
    }

    /// A Stop from the Island while the sheet is up cancels the reservation,
    /// so the sheet goes with it.
    private func dismissOrphanedConsent() {
        guard let consent, controller.model.phase != .consent else { return }
        self.consent = nil
        consent.orderOut(nil)
    }

    @objc private func consentGiven() {
        consent?.orderOut(nil)
        consent = nil
        controller.consentGiven()
        front()
    }

    @objc private func consentDeclined() {
        consent?.orderOut(nil)
        consent = nil
        controller.consentDeclined()
    }
}
