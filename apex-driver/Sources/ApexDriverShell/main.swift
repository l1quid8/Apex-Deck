import AppKit
import ApexDriverApp

#if APEXDRIVER_PREVIEW
// Keep the Dock and menu bar available for a fresh reveal.
let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.regular)
app.run()
#else
print("Build the opt-in ApexDriver Preview bundle to run this app.")
#endif
