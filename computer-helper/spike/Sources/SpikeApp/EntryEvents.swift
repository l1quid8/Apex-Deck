import ApplicationServices
import Foundation

/// An action runs synchronously on the helper queue. Pump only the observer's
/// private mode on that thread, never the main loop or another queued action.
/// No callback context, captured text or observer survives the replacement.
final class EntryEvents {
  private static let mode = CFRunLoopMode("dev.apexdeck.ucu.entry" as CFString)
  private let loop = CFRunLoopGetCurrent()!
  private var observer: AXObserver?
  private var subscriptions: [(AXUIElement, CFString)] = []

  init(root: AXUIElement, field: AXUIElement) {
    var created: AXObserver?
    // Handling a source wakes CFRunLoopRunInMode. A notification alone proves
    // nothing about the current value, selection or keyboard destination.
    guard AXObserverCreate(pid(root), { _, _, _, _ in }, &created) == .success,
      let created else { return }
    for (element, name) in [(root, kAXFocusedWindowChangedNotification),
      (root, kAXFocusedUIElementChangedNotification), (field, kAXValueChangedNotification),
      (field, kAXSelectedTextChangedNotification)] {
      if AXObserverAddNotification(created, element, name as CFString, nil) == .success {
        subscriptions.append((element, name as CFString))
      }
    }
    guard !subscriptions.isEmpty else { return }
    observer = created
    CFRunLoopAddSource(loop, AXObserverGetRunLoopSource(created), Self.mode)
  }

  func wait() {
    // Even a partially supported or silent observer gets a fresh read in 20 ms.
    guard observer != nil else { return Thread.sleep(forTimeInterval: 0.02) }
    CFRunLoopRunInMode(Self.mode, 0.02, true)
  }

  deinit {
    guard let observer else { return }
    CFRunLoopRemoveSource(loop, AXObserverGetRunLoopSource(observer), Self.mode)
    for (element, name) in subscriptions {
      AXObserverRemoveNotification(observer, element, name)
    }
  }
}
