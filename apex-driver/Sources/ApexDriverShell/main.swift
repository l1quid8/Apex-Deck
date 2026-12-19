import AppKit
import ApexDriverApp

#if APEXDRIVER_PREVIEW
let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
#if APEX_DRIVER_PRACTICE
// Reloading a Dock tile can resize the desktop and stop practice during
// consent. The Driver Dev menu remains available for a fresh reveal.
app.setActivationPolicy(.accessory)
#else
app.setActivationPolicy(.regular)
#endif
app.run()
#else
print("Build the opt-in ApexDriver Preview bundle to run this app.")
#endif
