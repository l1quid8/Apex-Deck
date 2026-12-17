import AppKit
import ApexDriverApp

// Accessory app: no Dock tile, no window of its own, menu bar item only.
let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.accessory)
app.run()
