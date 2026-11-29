# Unified Computer Use: lean native rebuild (Option B + A)

Plan by Forge, contract and corrections by Jigga, 2026-11-28.

## What the person should see

An agent can drive Brave, Electron apps and other native Mac apps with a screenshot,
then a real click, typing, a key press or scrolling. The app comes to the front while
the agent acts. The pointer and keyboard are the real ones. No more
`fresh_snapshot_required`, `pixel_target_has_no_control` or `scroll_not_supported_use_reveal`.
Deck's own background browser keeps working exactly as before.

## Corrections to the first plan

1. **Deck's browser uses the element tools.** `crates/apex-host/src/personal_worker/browser/work.rs`
   implements `read_screen`, `click(element)`, `reveal`, `scroll(element)` and `type_text(element)`
   on its own CDP refs, with no link to the vendored engine. Those tool names and arguments stay.
   The native side gains coordinate arguments next to them.
2. **Native `read_screen` stays, bounded.** It lists numbered elements with their frames.
   Native `click(element)` clicks the middle of that frame with a real mouse event. Same tool
   surface for browser and native, no AX state machine.
3. **Lazy helper start is out of scope.** Per-turn registration is the turn's authority. We only
   cache the `codesign` check, which is what costs time.

## Shared contract (every stream builds against this)

`SpikeCore`
- `Policy.target(_ bundle: String, fullAccess: Bool = false) -> Bool`: format check only. The
  Unified Computer Use app itself (`dev.apexdeck.unified-computer-use`, `.nightly`) is refused only
  when `fullAccess == false`. No other app is blocked.
- `ScreenshotPolicy.select(_:id:pid:frame:fullAccess:)` keeps the exact-window match, drops `match.safe`.

`SpikeApp/AX.swift` (Accessibility)
```swift
struct WindowTarget { let app: NSRunningApplication; let launch: Date?; let window: AXUIElement
  let windowID: CGWindowID; let frame: CGRect; let title: String }
struct ElementRef { let frame: CGRect; let role: String; let label: String }
struct Snapshot { let id: String; let target: WindowTarget; let elements: [ElementRef]; let output: String }
final class Accessibility {
  var targetBundle: String; var verifyIdentity: ((NSRunningApplication) throws -> Void)?
  func trusted() -> Bool
  func running(_ bundle: String) throws -> NSRunningApplication
  func browser(_ app: NSRunningApplication) -> Bool
  func listWindowInfos() throws -> [WindowInfo]          // unchanged
  func window() throws -> WindowTarget                   // fast: focused or best window, no tree walk
  func read(_ t: WindowTarget) -> Snapshot               // bounded walk: 2,000 nodes, 0.75 s, 500 elements, 24 KB
  func verify(_ t: WindowTarget) throws                  // same app launch, window present, frame unchanged
  func focus(_ t: WindowTarget) throws                   // activate app, AXRaise window, wait ≤1.5 s for frontmost
}
```
Secure/password elements: listed as "protected field", value never read.

`SpikeApp/Screenshot.swift`
```swift
struct ScreenshotScope { snapshot, windowID, frame, width, height; func point(x:y:) throws -> CGPoint } // unchanged
final class WindowScreenshot { init(latch: Latch)
  func capture(id: String, target: WindowTarget, snapshot: String) throws -> ([String: Any], ScreenshotScope) }
```
One SCShareableContent lookup, one capture, zero AX walks. Refuse minimized/hidden windows.

`SpikeApp/Input.swift`
```swift
final class Input { init(ax: Accessibility, latch: Latch)
  func click(at: CGPoint, button: String /*left|right|middle*/, count: Int /*1...3*/, target: WindowTarget, id: String) throws
  func drag(from: CGPoint, to: CGPoint, target: WindowTarget, id: String) throws
  func scroll(at: CGPoint, direction: String, amount: Int /*1...20*/, target: WindowTarget, id: String) throws
  func type(_ text: String, target: WindowTarget, id: String) throws
  func key(_ name: String, target: WindowTarget, id: String) throws
}
```
Each call: `ax.focus(target)`, `ax.verify(target)`, check the point is inside `target.frame`,
`latch.beginAction(id)`, post events to `.cghidEventTap` from a `.privateState` source,
`latch.endAction(id)`. `latch.check(id)` between events so Stop and human input still win.
`ActivityTap` stays as is.
Self-approval guard: `Input.init` also takes `fullAccess: Bool`. Below Full access, a click,
drag or scroll whose point lands on a window owned by this helper's own process (its permission
prompts) is refused with `point_on_computer_use_prompt`. Full access skips the check.

## Streams

1. Policy + auth refresh: `SpikeCore/Core.swift`, `SpikeCore/Screenshot.swift`, `TurnRegistry.swift`, `SpikeCoreTests`.
2. Observation: `AX.swift`, `SpikeApp/Screenshot.swift`.
3. Input: `Input.swift`.
4. Host: `crates/apex-host/src/computer.rs` codesign cache.
5. Integration (Jigga): delete engine, `Server.swift`, `BrowserBroker.swift`, `CursorOverlayIntegration.swift`,
   `Package.swift`, build scripts, tests, docs.
