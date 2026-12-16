// Minimal standalone typing driver for the Unified Computer Use typing bench.
//
// It posts the same two primitives the helper has: an accessibility value write
// (silent, what set_value does) and real key events (what type_text does). It
// never grades anything itself; the fixture server does that from app state.
//
// Build: swiftc -O drivers/typebench.swift -o dist/typebench
// Needs Accessibility for this binary only. Nothing is installed.
//
// Usage:
//   typebench --method axwrite|axfocus|keystroke --field native|react|search \
//             --text "..." [--submit] [--title "UCU typing bench"]
//
// Fields are matched by their visible label, not by position, because the
// browser's own address bar is a text field too.

import AppKit
import ApplicationServices
import Foundation

func fail(_ code: String, _ detail: String = "") -> Never {
  let payload: [String: Any] = ["ok": false, "error": code, "detail": detail]
  let data = try! JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys])
  FileHandle.standardOutput.write(data)
  FileHandle.standardOutput.write(Data([10]))
  exit(1)
}

func succeed(_ fields: [String: Any]) -> Never {
  var payload = fields
  payload["ok"] = true
  let data = try! JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys])
  FileHandle.standardOutput.write(data)
  FileHandle.standardOutput.write(Data([10]))
  exit(0)
}

func value(_ element: AXUIElement, _ attribute: String) -> CFTypeRef? {
  var out: CFTypeRef?
  guard AXUIElementCopyAttributeValue(element, attribute as CFString, &out) == .success else { return nil }
  return out
}

func children(_ element: AXUIElement) -> [AXUIElement] {
  (value(element, kAXChildrenAttribute as String) as? [AXUIElement]) ?? []
}

/// Bounded depth-first walk collecting editable fields, keyed by their label.
func fields(_ root: AXUIElement, into found: inout [String: AXUIElement], visited: inout Int) {
  guard visited < 4000 else { return }
  visited += 1
  for child in children(root) {
    guard let role = value(child, kAXRoleAttribute as String) as? String else { continue }
    let editable = role == kAXTextFieldRole || role == kAXTextAreaRole || role == "AXSearchField"
    if editable {
      for attribute in [kAXTitleAttribute as String, kAXDescriptionAttribute as String] {
        guard let label = value(child, attribute) as? String else { continue }
        for wanted in ["Native field", "React controlled field", "Search field"] where label.contains(wanted) {
          found[wanted] = found[wanted] ?? child
        }
      }
    }
    fields(child, into: &found, visited: &visited)
  }
}

func frame(_ element: AXUIElement) -> CGRect? {
  var point = CGPoint.zero, size = CGSize.zero
  guard let position = value(element, kAXPositionAttribute as String),
    let extent = value(element, kAXSizeAttribute as String) else { return nil }
  AXValueGetValue(position as! AXValue, .cgPoint, &point)
  AXValueGetValue(extent as! AXValue, .cgSize, &size)
  guard size.width > 1, size.height > 1 else { return nil }
  return CGRect(origin: point, size: size)
}

func post(_ text: String) {
  for unit in text.utf16 {
    for down in [true, false] {
      let event = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down)!
      var character = unit
      event.keyboardSetUnicodeString(stringLength: 1, unicodeString: &character)
      event.post(tap: .cghidEventTap)
    }
  }
}

func chord(_ key: CGKeyCode, _ flags: CGEventFlags) {
  let source = CGEventSource(stateID: .hidSystemState)
  for down in [true, false] {
    let event = CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: down)!
    event.flags = down ? flags : flags
    event.post(tap: .cghidEventTap)
  }
}

func pressReturn() {
  let source = CGEventSource(stateID: .hidSystemState)
  for down in [true, false] {
    let event = CGEvent(keyboardEventSource: source, virtualKey: 36, keyDown: down)!
    event.flags = []
    event.post(tap: .cghidEventTap)
  }
}

// -- arguments ---------------------------------------------------------------

let labels = ["native": "Native field", "react": "React controlled field", "search": "Search field"]
var options: [String: String] = [:]
var submit = false
var index = 1
let argv = CommandLine.arguments
while index < argv.count {
  let key = argv[index]
  if key == "--submit" { submit = true; index += 1; continue }
  guard key.hasPrefix("--"), index + 1 < argv.count else { fail("bad_arguments", key) }
  options[String(key.dropFirst(2))] = argv[index + 1]
  index += 2
}

guard let method = options["method"], ["axwrite", "axfocus", "keystroke"].contains(method) else { fail("bad_method") }
guard let fieldName = options["field"], let label = labels[fieldName] else { fail("bad_field") }
guard let text = options["text"] else { fail("bad_text") }
let title = options["title"] ?? "UCU typing bench"
// The fixture server takes a fresh port every run, so the page URL is the only
// thing that tells this run's window apart from one a crashed run left behind.
let wanted = options["url"]

if !AXIsProcessTrusted() { fail("accessibility_not_granted", "enable this binary in System Settings > Privacy & Security > Accessibility") }

// -- find the window that actually holds the fields --------------------------

// Chromium builds its accessibility tree lazily, on the first AX request, so a
// window can exist with no reachable fields for a moment. Keep asking for a few
// seconds instead of calling the window missing.
var target: AXUIElement?
var app: NSRunningApplication?
let deadline = Date().addingTimeInterval(8)
repeat {
for candidate in NSWorkspace.shared.runningApplications where candidate.activationPolicy == .regular {
  let ax = AXUIElementCreateApplication(candidate.processIdentifier)
  guard let windows = value(ax, kAXWindowsAttribute as String) as? [AXUIElement] else { continue }
  for window in windows {
    guard let name = value(window, kAXTitleAttribute as String) as? String, name.contains(title) else { continue }
    if let wanted, (value(window, kAXDocumentAttribute as String) as? String) != wanted { continue }
    var found: [String: AXUIElement] = [:]
    var visited = 0
    fields(window, into: &found, visited: &visited)
    guard found[label] != nil else { continue }
    target = window
    app = candidate
    break
  }
  if target != nil { break }
}
if target == nil { Thread.sleep(forTimeInterval: 0.25) }
} while target == nil && Date() < deadline
guard let window = target, let owner = app else { fail("window_or_field_not_found", "\(title) / \(label)") }
if method != "axwrite" { owner.activate(options: []) }

var found: [String: AXUIElement] = [:]
var visited = 0
fields(window, into: &found, visited: &visited)
guard let element = found[label] else { fail("field_not_found", label) }

// -- act ---------------------------------------------------------------------

/// Click the middle of the field, so it holds keyboard focus.
func click(_ element: AXUIElement) {
  guard let box = frame(element) else { fail("field_has_no_frame", label) }
  let center = CGPoint(x: box.midX, y: box.midY)
  for down in [true, false] {
    CGEvent(mouseEventSource: nil, mouseType: down ? .leftMouseDown : .leftMouseUp, mouseCursorPosition: center, mouseButton: .left)!.post(tap: .cghidEventTap)
  }
  Thread.sleep(forTimeInterval: 0.15)
}

switch method {
case "axwrite":
  let result = AXUIElementSetAttributeValue(element, kAXValueAttribute as CFString, text as CFTypeRef)
  guard result == .success else { fail("ax_write_refused", "\(result.rawValue)") }
case "axfocus":
  // The silent write, then a click so a commit key has somewhere to land.
  let result = AXUIElementSetAttributeValue(element, kAXValueAttribute as CFString, text as CFTypeRef)
  guard result == .success else { fail("ax_write_refused", "\(result.rawValue)") }
  Thread.sleep(forTimeInterval: 0.1)
  click(element)
default:
  click(element)
  // Replace rather than append: the field may still hold the last trial's text.
  chord(0, .maskCommand)  // Cmd-A
  Thread.sleep(forTimeInterval: 0.05)
  chord(51, [])  // Delete
  Thread.sleep(forTimeInterval: 0.05)
  post(text)
}

if submit {
  Thread.sleep(forTimeInterval: 0.25)
  pressReturn()
}

Thread.sleep(forTimeInterval: 0.35)
succeed(["method": method, "field": fieldName, "chars": text.count, "submit": submit])
