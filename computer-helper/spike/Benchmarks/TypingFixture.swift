import AppKit
import CryptoKit
import SwiftUI

// Report from the app's submit handlers, independently of what Accessibility reads back.
// Only the time, digest and field name cross the process boundary.
let ready = URL(fileURLWithPath: CommandLine.arguments[1])
func record(_ field: String, _ text: String) {
  let submitted = ProcessInfo.processInfo.systemUptime
  let digest = Data(SHA256.hash(data: Data(text.utf8))).base64EncodedString()
  let line = Data("\(field) \(digest) \(submitted)\n".utf8)
  FileHandle.standardOutput.write(line)
}

final class Receiver: NSObject {
  @objc func submit(_ sender: NSTextField) { record("AppKit", sender.stringValue) }
}

struct BoundField: View {
  @State var value = "seed"
  var body: some View {
    TextField("SwiftUI", text: $value).onSubmit { record("SwiftUI", value) }
  }
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let window = NSWindow(contentRect: NSRect(x: 60, y: 60, width: 390, height: 116),
  styleMask: [.titled, .closable], backing: .buffered, defer: false)
window.title = "UCU typing benchmark"
let receiver = Receiver()
let native = NSTextField(string: "seed")
native.frame = NSRect(x: 16, y: 70, width: 358, height: 24)
// Measure Return only. Moving focus to SwiftUI must not submit the AppKit field.
native.cell?.sendsActionOnEndEditing = false
native.target = receiver
native.action = #selector(Receiver.submit)
let bound = NSHostingView(rootView: BoundField())
bound.frame = NSRect(x: 16, y: 20, width: 358, height: 28)
window.contentView?.addSubview(native)
window.contentView?.addSubview(bound)
window.order(.below, relativeTo: 0)
try Data().write(to: ready)
app.run()
