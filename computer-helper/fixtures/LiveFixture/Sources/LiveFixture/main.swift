import AppKit

let options = Options.parse(CommandLine.arguments)
let practice = CommandLine.arguments.contains("--practice")
let truth = Truth()

final class ListDocument: NSView {
  override var isFlipped: Bool { true }
}

/// Numeric field that publishes its bounds to accessibility (AXMinValue/AXMaxValue) like a real dial target.
final class SizeField: NSTextField {
  override func accessibilityMinValue() -> Any? { NSNumber(value: 8) }
  override func accessibilityMaxValue() -> Any? { NSNumber(value: 72) }
  var didSetValue: (() -> Void)?
  override func setAccessibilityValue(_ value: Any?) {
    // NSTextField takes a string. Commit it to the same model as a manual edit
    // even when there is no field editor or subsequent end-editing notification.
    guard let text = value as? String, let number = Double(text), number.isFinite else { return }
    stringValue = text
    didSetValue?()
  }
}

final class Blinker: NSView {
  var on = false
  override var isFlipped: Bool { true }
  override func draw(_ r: NSRect) {
    (on ? NSColor.systemRed : NSColor.systemGray).setFill()
    bounds.fill()
  }
}

/// Words drawn straight onto the window, with nothing in the accessibility tree: what ApexDriver reads off the
/// frame (docs/apexdriver/visible-text-targets.md).
final class DrawnWords: NSView {
  /// Swapped for "Jazz Session 2" in the same place once the file after `--swap-words-when` exists: a title
  /// one character away, changing under an unchanged container, which only the pre-click re-check can see.
  var text = "Jazz Session 1"
  override func isAccessibilityElement() -> Bool { false }
  override func draw(_ r: NSRect) {
    (text as NSString).draw(at: NSPoint(x: 4, y: 4),
      withAttributes: [.font: NSFont.systemFont(ofSize: 16, weight: .medium), .foregroundColor: NSColor.labelColor])
  }
}

/// A target drawn only as pixels: no words, no accessibility element. ApexDriver can reach it only by a screenshot
/// pixel (docs/apexdriver/click-anywhere.md). Turns blue once the file after `--swap-pixels-when` exists (the
/// pixels changed under an unchanged window) and reports a click as a `pixel_click` truth line.
final class PixelTarget: NSView {
  var swapped = false
  override func isAccessibilityElement() -> Bool { false }
  override func draw(_ r: NSRect) {
    (swapped ? NSColor(calibratedRed: 0, green: 0.35, blue: 1, alpha: 1)
             : NSColor(calibratedRed: 1, green: 0.55, blue: 0, alpha: 1)).setFill()
    NSBezierPath(ovalIn: bounds.insetBy(dx: 2, dy: 2)).fill()
  }
  override func mouseDown(with event: NSEvent) { truth.emit("pixel_click") }
}

final class Controller: NSObject, NSTableViewDataSource, NSTableViewDelegate, NSTextFieldDelegate {
  let rows: [String]
  let rowTable = NSTableView()
  let listTable = NSTableView()
  let note = NSTextField()
  private var noteObservation: NSKeyValueObservation?
  private var swapTimer: Timer?
  private var pixelTimer: Timer?
  let size = SizeField()
  let slider = NSSlider(value: 0.5, minValue: 0, maxValue: 1, target: nil, action: nil)
  let status = NSTextField(wrappingLabelWithString: "")
  let blinker = Blinker()
  var timer: Timer?

  override init() {
    rows = seededOrder(["Blue adapter", "Blue cable"], seed: options.seed)
    super.init()
    truth.rowOrder = rows
  }

  func tableView(_ t: NSTableView, numberOfRowsInSection s: Int) -> Int { 0 }
  func numberOfRows(in t: NSTableView) -> Int { t === rowTable ? rows.count : 50 }
  func tableView(_ t: NSTableView, viewFor c: NSTableColumn?, row: Int) -> NSView? {
    let f = NSTextField(labelWithString: t === rowTable ? rows[row] : "Item \(row + 1)")
    f.setAccessibilityLabel(f.stringValue)
    return f
  }
  func tableViewSelectionDidChange(_ n: Notification) {
    guard let t = n.object as? NSTableView, t === rowTable else { return }
    let r = rowTable.selectedRow
    truth.selectedRow = r >= 0 ? rows[r] : nil
    note.isEnabled = r >= 0  // "Note" stays disabled until a row is selected
    truth.emit("select")
  }

  func controlTextDidChange(_ n: Notification) {
    if (n.object as? NSTextField) === note { noteChanged() }
  }
  private var readingNote = false
  func noteChanged() {
    // During first focus, NSCell.stringValue can itself set objectValue.
    // Keep the observer synchronous, but read once per outermost change.
    guard !readingNote else { return }
    readingNote = true
    defer { readingNote = false }
    let value = note.stringValue
    guard truth.note != value else { return }
    truth.note = value
    truth.emit("note")
  }
  func controlTextDidEndEditing(_ n: Notification) {
    if (n.object as? NSTextField) === size { commitSize() }
  }
  func commitSize() {
    let v = Double(size.stringValue.trimmingCharacters(in: .whitespaces)) ?? truth.size
    let c = v.isFinite ? min(72, max(8, v)) : truth.size
    size.stringValue = NSNumber(value: c).stringValue
    if c != truth.size { truth.size = c; truth.emit("size") }
  }

  @objc func sliderMoved() {
    guard slider.doubleValue != truth.warmth else { return }
    truth.warmth = slider.doubleValue
    truth.emit("warmth")
  }
  @objc func delayedPressed() {
    DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(options.delayMs)) {
      truth.delayedCount += 1
      truth.emit("delayed")
    }
  }

  func scrolled(_ doc: NSView, _ frame: NSRect) -> NSScrollView {
    let s = NSScrollView(frame: frame)
    s.hasVerticalScroller = true
    s.documentView = doc
    s.borderType = .lineBorder
    return s
  }

  func track(_ scroll: NSScrollView, inner: Bool) {
    let clip = scroll.contentView
    func update(initial: Bool) {
      let y = clip.bounds.minY
      let limit = max(0, clip.documentRect.height - clip.bounds.height)
      let previous = inner ? truth.innerY : truth.outerY
      if inner { truth.innerY = y; truth.innerMax = limit }
      else { truth.outerY = y; truth.outerMax = limit }
      if !initial, previous != y { truth.emit(inner ? "inner_scroll" : "outer_scroll") }
    }
    update(initial: true)
    clip.postsBoundsChangedNotifications = true
    _ = NotificationCenter.default.addObserver(forName: NSView.boundsDidChangeNotification,
      object: clip, queue: .main) { _ in update(initial: false) }
  }

  func build() -> NSWindow {
    let w = NSWindow(contentRect: NSRect(x: 200, y: 200, width: 640, height: 720),
                     styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
    w.title = practice ? "Driver Dev Practice" : "Live Fixture"
    let v = w.contentView!
    func label(_ s: String, _ y: CGFloat) {
      let l = NSTextField(labelWithString: s); l.frame = NSRect(x: 16, y: y, width: 120, height: 20); v.addSubview(l)
    }

    // Inventory rows (y measured from bottom in AppKit).
    let col = NSTableColumn(identifier: .init("c")); col.width = 280
    rowTable.addTableColumn(col); rowTable.headerView = nil
    rowTable.dataSource = self; rowTable.delegate = self
    rowTable.setAccessibilityLabel("Inventory")
    let rs = scrolled(rowTable, NSRect(x: 16, y: 620, width: 300, height: 70)); v.addSubview(rs)

    // Outer scroll view holding a tall document with a nested 50-item scroll list near the top.
    let doc = ListDocument(frame: NSRect(x: 0, y: 0, width: 270, height: 700))
    let col2 = NSTableColumn(identifier: .init("l")); col2.width = 240
    listTable.addTableColumn(col2); listTable.headerView = nil
    listTable.dataSource = self; listTable.delegate = self
    // The viewport fits inside the window. The 50-row document itself is too tall
    // to be an eligible scroll target under LiveVerifier's containment check.
    let inner = scrolled(listTable, NSRect(x: 10, y: 14, width: 250, height: 200))
    inner.setAccessibilityLabel("Items")
    doc.addSubview(inner)
    let outer = scrolled(doc, NSRect(x: 330, y: 440, width: 295, height: 250))
    outer.setAccessibilityLabel("Outer list"); v.addSubview(outer)

    label("Note", 580)
    note.frame = NSRect(x: 16, y: 556, width: 300, height: 24)
    note.placeholderString = "Note"; note.setAccessibilityLabel("Note")
    // Accessibility writes can update the cell without a text-editing notification.
    noteObservation = note.cell?.observe(\.objectValue) { [weak self] _, _ in self?.noteChanged() }
    note.isEnabled = false; note.delegate = self; v.addSubview(note)

    let dis = NSButton(title: "Archive", target: nil, action: nil)
    dis.frame = NSRect(x: 16, y: 510, width: 120, height: 30); dis.isEnabled = false; v.addSubview(dis)
    // ~3 % of the window area blinks at 2 Hz next to the disabled button (stability checks must tolerate it).
    blinker.frame = NSRect(x: 330, y: 306, width: 120, height: 115); v.addSubview(blinker)

    label("Warmth", 470)
    slider.frame = NSRect(x: 16, y: 445, width: 260, height: 24)
    slider.target = self; slider.action = #selector(sliderMoved)
    slider.setAccessibilityLabel("Warmth"); v.addSubview(slider)

    label("Size", 400)
    size.frame = NSRect(x: 16, y: 376, width: 80, height: 24)
    size.stringValue = "24"; size.setAccessibilityLabel("Size"); size.delegate = self; v.addSubview(size)
    size.didSetValue = { [weak self] in self?.commitSize() }

    let delayed = NSButton(title: "Apply", target: self, action: #selector(delayedPressed))
    delayed.frame = NSRect(x: 16, y: 330, width: 120, height: 30); v.addSubview(delayed)

    let drawn = DrawnWords(frame: NSRect(x: 150, y: 380, width: 170, height: 28))
    v.addSubview(drawn)
    let args = CommandLine.arguments
    if let i = args.firstIndex(of: "--swap-words-when"), i + 1 < args.count {
      let trigger = args[i + 1]
      swapTimer = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { timer in
        guard FileManager.default.fileExists(atPath: trigger) else { return }
        drawn.text = "Jazz Session 2"; drawn.needsDisplay = true; timer.invalidate()
      }
    }

    let pixels = PixelTarget(frame: NSRect(x: 180, y: 322, width: 48, height: 48))
    v.addSubview(pixels)
    if let i = args.firstIndex(of: "--swap-pixels-when"), i + 1 < args.count {
      let trigger = args[i + 1]
      pixelTimer = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { timer in
        guard FileManager.default.fileExists(atPath: trigger) else { return }
        pixels.swapped = true; pixels.needsDisplay = true; timer.invalidate()
      }
    }

    let sample = NSView(frame: NSRect(x: 466, y: 306, width: 120, height: 115))
    sample.wantsLayer = true
    v.addSubview(sample)
    status.frame = NSRect(x: 16, y: 16, width: 608, height: 260)
    status.font = NSFont.systemFont(ofSize: 15, weight: .medium)
    status.setAccessibilityLabel("Status"); v.addSubview(status)
    truth.onChange = { [weak self] in
      let row = truth.selectedRow ?? "No selection"
      self?.status.stringValue = "\(row)  ·  \(truth.note.count) characters  ·  Applied \(truth.delayedCount) times"
      sample.layer?.backgroundColor = NSColor(calibratedRed: truth.warmth, green: 0.4,
        blue: 1 - truth.warmth, alpha: 1).cgColor
    }
    v.layoutSubtreeIfNeeded()
    track(inner, inner: true)
    track(outer, inner: false)

    timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
      guard let b = self?.blinker else { return }
      b.on.toggle(); b.needsDisplay = true
    }
    return w
  }
}

// A crashed practice helper must not leave a convincing but disconnected window.
if practice {
  let parent = getppid()
  guard parent > 1 else { exit(1) }
  _ = Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { _ in
    if getppid() != parent { exit(0) }
  }
}
let app = NSApplication.shared
let background = CommandLine.arguments.contains("--background")
// Adding a Dock tile can resize the Dock and trigger the Island's display
// change stop during consent. Keep the practice window active without a tile.
app.setActivationPolicy(background || practice ? .accessory : .regular)
let controller = Controller()
let window = controller.build()
if background {
  window.orderBack(nil)
  // In front of other windows without taking focus or keystrokes (the drawn-words check needs it uncovered).
  if CommandLine.arguments.contains("--front") { window.orderFrontRegardless() }
} else {
  window.makeKeyAndOrderFront(nil)
  app.activate(ignoringOtherApps: true)
}
if practice {
  NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: window,
    queue: .main) { _ in NSApp.terminate(nil) }
}
truth.emit("start")
app.run()
