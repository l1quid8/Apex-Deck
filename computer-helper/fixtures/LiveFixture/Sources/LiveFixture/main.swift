import AppKit

let options = Options.parse(CommandLine.arguments)
let truth = Truth()

/// Numeric field that publishes its bounds to accessibility (AXMinValue/AXMaxValue) like a real dial target.
final class SizeField: NSTextField {
  override func accessibilityMinValue() -> Any? { NSNumber(value: 8) }
  override func accessibilityMaxValue() -> Any? { NSNumber(value: 72) }
}

final class Blinker: NSView {
  var on = false
  override var isFlipped: Bool { true }
  override func draw(_ r: NSRect) {
    (on ? NSColor.systemRed : NSColor.systemGray).setFill()
    bounds.fill()
  }
}

final class Controller: NSObject, NSTableViewDataSource, NSTableViewDelegate, NSTextFieldDelegate {
  let rows: [String]
  let rowTable = NSTableView()
  let listTable = NSTableView()
  let note = NSTextField()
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
    if (n.object as? NSTextField) === note { truth.note = note.stringValue; truth.emit("note") }
  }
  func controlTextDidEndEditing(_ n: Notification) {
    if (n.object as? NSTextField) === size { commitSize() }
  }
  func commitSize() {
    let v = Double(size.stringValue.trimmingCharacters(in: .whitespaces)) ?? truth.size
    let c = min(72, max(8, v))
    size.stringValue = String(format: "%g", c)
    if c != truth.size { truth.size = c; truth.emit("size") }
  }

  @objc func sliderMoved() { truth.warmth = slider.doubleValue; truth.emit("warmth") }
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

  func build() -> NSWindow {
    let w = NSWindow(contentRect: NSRect(x: 200, y: 200, width: 640, height: 720),
                     styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
    w.title = "Live Fixture"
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
    let doc = NSView(frame: NSRect(x: 0, y: 0, width: 280, height: 700))
    let col2 = NSTableColumn(identifier: .init("l")); col2.width = 240
    listTable.addTableColumn(col2); listTable.headerView = nil
    listTable.dataSource = self; listTable.delegate = self
    listTable.setAccessibilityLabel("Items")
    let inner = scrolled(listTable, NSRect(x: 10, y: 480, width: 250, height: 200)); doc.addSubview(inner)
    let outer = scrolled(doc, NSRect(x: 330, y: 440, width: 295, height: 250))
    outer.setAccessibilityLabel("Outer list"); v.addSubview(outer)

    label("Note", 580)
    note.frame = NSRect(x: 16, y: 556, width: 300, height: 24)
    note.placeholderString = "Note"; note.setAccessibilityLabel("Note")
    note.isEnabled = false; note.delegate = self; v.addSubview(note)

    let dis = NSButton(title: "Archive", target: nil, action: nil)
    dis.frame = NSRect(x: 16, y: 510, width: 120, height: 30); dis.isEnabled = false; v.addSubview(dis)
    // ~3 % of the window area blinks at 2 Hz next to the disabled button (stability checks must tolerate it).
    blinker.frame = NSRect(x: 150, y: 400, width: 120, height: 115); v.addSubview(blinker)

    label("Warmth", 470)
    slider.frame = NSRect(x: 16, y: 445, width: 260, height: 24)
    slider.target = self; slider.action = #selector(sliderMoved)
    slider.setAccessibilityLabel("Warmth"); v.addSubview(slider)

    label("Size", 400)
    size.frame = NSRect(x: 16, y: 376, width: 80, height: 24)
    size.stringValue = "24"; size.setAccessibilityLabel("Size"); size.delegate = self; v.addSubview(size)

    let delayed = NSButton(title: "Apply", target: self, action: #selector(delayedPressed))
    delayed.frame = NSRect(x: 16, y: 330, width: 120, height: 30); v.addSubview(delayed)

    status.frame = NSRect(x: 16, y: 16, width: 608, height: 290)
    status.font = NSFont.monospacedSystemFont(ofSize: 11, weight: .regular)
    status.setAccessibilityLabel("Status"); v.addSubview(status)
    truth.onChange = { [weak self] s in self?.status.stringValue = s }
    status.stringValue = truth.line(event: "start")

    timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
      guard let b = self?.blinker else { return }
      b.on.toggle(); b.needsDisplay = true
    }
    return w
  }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let controller = Controller()
let window = controller.build()
window.makeKeyAndOrderFront(nil)
app.activate(ignoringOtherApps: true)
truth.emit("start")
app.run()
