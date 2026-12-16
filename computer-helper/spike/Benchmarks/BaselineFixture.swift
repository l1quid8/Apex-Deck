import AppKit

// UI half of the baseline fixture: two same-titled windows of synthetic rows the helper clicks on.
// Formats and behaviour are fixed by computer-helper/bench/baseline/SCHEMA.md section 2.
// Rows, commands and the event log live in BaselineFixtureEvents.swift.

private let windowTitle = "UCU baseline inventory"
private let size = NSSize(width: 360, height: 460)
private let decoyMask: UInt64 = 0x9E37_79B9_7F4A_7C15
// Rows sit at the top; the status label and blink patch sit at the bottom, well clear of them.
private let rowLeft: CGFloat = 12, rowWidth: CGFloat = 240, rowHeight: CGFloat = 24, rowPitch: CGFloat = 27
private let rowTop: CGFloat = 12
private let patchFrame = NSRect(x: 244, y: 12, width: 104, height: 52)
// Two greys about 127 luma apart, far above pixelsDiffer's per-pixel 12.
private let patchLight = NSColor(white: 0.75, alpha: 1).cgColor
private let patchDark = NSColor(white: 0.25, alpha: 1).cgColor

/// A view whose clicks fall through to whatever is under it.
private final class Passive: NSView {
  override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

/// One window: twelve rows whose identity is the button's tag, plus a selection band behind them.
@MainActor
private final class Inventory {
  let role: String
  let window: NSWindow
  var buttons: [NSButton] = []  // index = row identity
  let band = Passive()

  init(role: String, origin: NSPoint, target: AnyObject, action: Selector) {
    self.role = role
    // Titled only: fixed size, no close box, so the geometry the helper sees never changes.
    window = NSWindow(contentRect: NSRect(origin: origin, size: size), styleMask: [.titled],
      backing: .buffered, defer: false)
    window.title = windowTitle
    window.isReleasedWhenClosed = false
    let content = window.contentView!
    band.wantsLayer = true
    band.layer?.backgroundColor = NSColor(white: 0.3, alpha: 1).cgColor
    band.isHidden = true
    content.addSubview(band)
    for (id, label) in FixtureRows.labels.enumerated() {
      let b = NSButton(title: label, target: target, action: action)
      b.bezelStyle = .push
      b.setButtonType(.momentaryPushIn)  // pressed look while held, no lasting state from a click
      b.tag = id
      // A click never moves focus, so the delayed status update is all ActionCheck can see.
      b.refusesFirstResponder = true
      content.addSubview(b)
      buttons.append(b)
    }
  }

  func lay(seed: UInt64) {
    let order = FixtureRows.order(seed: seed)  // order[position] = row identity
    for (position, id) in order.enumerated() {
      let y = size.height - rowTop - rowHeight - CGFloat(position) * rowPitch
      buttons[id].frame = NSRect(x: rowLeft, y: y, width: rowWidth, height: rowHeight)
    }
  }

  /// Row identity under a window-coordinate point, or -1 outside every row.
  func row(at locationInWindow: NSPoint) -> Int {
    guard let content = window.contentView else { return -1 }
    let p = content.convert(locationInWindow, from: nil)
    return buttons.first { $0.frame.contains(p) }?.tag ?? -1
  }

  func select(_ id: Int?) {
    for b in buttons { b.bezelColor = nil }
    guard let id else { band.isHidden = true; return }
    let f = buttons[id].frame
    // Full-width band (336x27, about 5.5% of the window) plus a tinted bezel: well over the 0.3% threshold.
    band.frame = NSRect(x: 0, y: f.midY - rowPitch / 2, width: size.width, height: rowPitch).insetBy(dx: rowLeft, dy: 0)
    band.isHidden = false
    buttons[id].bezelColor = .systemBlue
  }
}

@MainActor
private final class Fixture: NSObject {
  var main: Inventory!
  var decoy: Inventory!
  let status = NSTextField(labelWithString: "Selected: none")
  let patch = Passive()
  var trial = 0
  var spec: TrialSpec?
  var pending: DispatchWorkItem?
  var blinkTimer: Timer?
  var dark = false
  var isReady = false
  var responders: [ObjectIdentifier: ObjectIdentifier?] = [:]
  var observations: [NSKeyValueObservation] = []
  var monitor: Any?

  func start() {
    main = Inventory(role: "main", origin: NSPoint(x: 60, y: 80), target: self, action: #selector(press(_:)))
    // Side by side with a 24 pt gap, never overlapping.
    decoy = Inventory(role: "decoy", origin: NSPoint(x: 60 + size.width + 24, y: 80), target: self,
      action: #selector(press(_:)))
    let content = main.window.contentView!
    status.frame = NSRect(x: rowLeft, y: 24, width: 220, height: 20)
    content.addSubview(status)
    patch.frame = patchFrame
    patch.wantsLayer = true
    patch.layer?.backgroundColor = patchLight
    content.addSubview(patch)
    main.lay(seed: 0)
    decoy.lay(seed: decoyMask)

    monitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .leftMouseUp]) { [weak self] event in
      MainActor.assumeIsolated { self?.received(event) }
      return event  // observe only, never swallow
    }
    for inv in [main!, decoy!] {
      // Behind everything and never activated or made key by the fixture itself.
      inv.window.order(.below, relativeTo: 0)
      responders[ObjectIdentifier(inv.window)] = inv.window.firstResponder.map(ObjectIdentifier.init)
      observations.append(inv.window.observe(\.firstResponder, options: [.new]) { [weak self] window, _ in
        MainActor.assumeIsolated { self?.responderChanged(window) }
      })
    }
    // Next run-loop turn, so both windows have been ordered in and drawn once.
    DispatchQueue.main.async {
      MainActor.assumeIsolated {
        self.isReady = true
        FixtureLog.shared.ready(main: self.main.window.windowNumber, decoy: self.decoy.window.windowNumber,
          blinkArea: self.blinkArea())
      }
    }
    FixtureCommands.listen { command in
      MainActor.assumeIsolated { self.handle(command) }
    }
  }

  /// The patch's share of the whole window frame, title bar included, since the helper's
  /// thumbnail photographs the whole window. Smaller than its share of the content area alone.
  func blinkArea() -> Double {
    let w = main.window.frame
    return Double(patch.frame.width * patch.frame.height) / Double(w.width * w.height)
  }

  func handle(_ command: FixtureCommand) {
    switch command {
    case .quit:
      NSApp.terminate(nil)
    case .trial(let s):
      pending?.cancel()
      pending = nil
      spec = s
      trial = s.trial
      status.stringValue = "Selected: none"
      main.select(nil)
      decoy.select(nil)
      main.lay(seed: s.seed)
      decoy.lay(seed: s.seed ^ decoyMask)
      setBlink(s.blink)
      for inv in [main!, decoy!] {
        inv.window.contentView?.layoutSubtreeIfNeeded()
        inv.window.displayIfNeeded()
      }
      // t0 proxy: the trial's frames were applied and drawn by displayIfNeeded() above; this
      // fires on the next main run-loop turn, after that display pass was committed. It is an
      // app-side proxy, not compositor feedback (the log labels it "app_display_pass").
      let t = s.trial, target = s.target
      DispatchQueue.main.async { FixtureLog.shared.presented(trial: t, target: target) }
    }
  }

  func setBlink(_ on: Bool) {
    blinkTimer?.invalidate()
    blinkTimer = nil
    paint(dark: false)
    guard on else { return }
    let timer = Timer(timeInterval: 0.1, repeats: true) { [weak self] _ in
      MainActor.assumeIsolated { guard let self else { return }; self.paint(dark: !self.dark) }
    }
    timer.tolerance = 0
    RunLoop.main.add(timer, forMode: .common)
    blinkTimer = timer
  }

  func paint(dark: Bool) {
    self.dark = dark
    CATransaction.begin()
    CATransaction.setDisableActions(true)  // a hard flip, no fade between the greys
    patch.layer?.backgroundColor = dark ? patchDark : patchLight
    CATransaction.commit()
  }

  func inventory(_ window: NSWindow?) -> Inventory? {
    guard let window else { return nil }
    return window === main.window ? main : window === decoy.window ? decoy : nil
  }

  func received(_ event: NSEvent) {
    guard let inv = inventory(event.window) else { return }
    FixtureLog.shared.received(trial: trial, window: inv.role, row: inv.row(at: event.locationInWindow),
      kind: event.type == .leftMouseDown ? "down" : "up", eventTime: event.timestamp)
  }

  @objc func press(_ sender: NSButton) {
    guard let inv = inventory(sender.window) else { return }
    let id = sender.tag
    FixtureLog.shared.action(trial: trial, window: inv.role, row: id)
    // A decoy click, or a no-change trial, changes nothing visible.
    guard inv === main, let s = spec, s.change else { return }
    pending?.cancel()
    let t = trial
    let work = DispatchWorkItem { [weak self] in
      MainActor.assumeIsolated {
        guard let self, self.trial == t else { return }
        self.pending = nil
        self.status.stringValue = "Selected: \(FixtureRows.labels[id])"
        self.main.select(id)
        FixtureLog.shared.state(trial: t, row: id)
      }
    }
    if s.delayMs == 0 {
      work.perform()
    } else {
      pending = work
      DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(s.delayMs), execute: work)
    }
  }

  func responderChanged(_ window: NSWindow) {
    let key = ObjectIdentifier(window)
    let now = window.firstResponder.map(ObjectIdentifier.init)
    let before = responders[key] ?? nil
    responders[key] = now
    guard isReady, now != before, let inv = inventory(window) else { return }
    FixtureLog.shared.focus(trial: trial, window: inv.role)
  }
}

@main
struct BaselineFixtureMain {
  @MainActor static func main() {
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    let fixture = Fixture()
    fixture.start()
    withExtendedLifetime(fixture) { app.run() }
  }
}
