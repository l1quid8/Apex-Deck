#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// Only the user's full title crosses the local boundary. Keep exact UTF-16
/// identity, including distinctions Swift's normalized String equality loses.
struct LiveTabTitle: Equatable {
  let units: [UInt16]
  init?(_ value: Any?) {
    guard let object = value as? [String:Any], object.count == 1, let text = object["title"] as? String,
      text.utf16.count <= 100, Self.valid(text) else { return nil }
    units = Array(text.utf16)
  }

  static func valid(_ text: String) -> Bool {
    LivePolicy.fieldValueOK(text) && LivePolicy.typeTextOK(text)
      && text == text.trimmingCharacters(in:.whitespacesAndNewlines)
      && !text.contains("…") && !text.hasSuffix("...")
      && text.unicodeScalars.allSatisfy { $0.properties.generalCategory != .format }
  }
}

/// A tab group from native browser chrome. Web content is never searched
/// for a matching label. A tab's address is not part of this operation.
struct LiveTabStrip<Handle: Equatable> {
  struct Button {
    let handle: Handle
    let label: String
    let selected: Bool
    let frame: CGRect
  }

  let buttons: [Button]
  let target: Int
  let selected: Int
  private let titles: [[UInt16]]
  private let decorated: Bool

  // Some signed Chromium browsers append a live memory measurement to
  // *every* tab's accessible name. Strip it only as a complete group when
  // the loaded page independently confirms the active tab's clean title.
  private static var separator: String { " - Memory usage - " }
  private static func undecorated(_ label: String) -> String? {
    let fields = label.components(separatedBy:separator)
    guard fields.count == 2, LiveTabTitle.valid(fields[0]) else { return nil }
    let measure = fields[1].split(separator:" ",omittingEmptySubsequences:false)
    guard measure.count == 2, ["KB","MB","GB"].contains(measure[1]) else { return nil }
    let quantity = measure[0].split(separator:".",omittingEmptySubsequences:false)
    guard (1...2).contains(quantity.count), (1...6).contains(quantity[0].count),
      quantity.count == 1 || (1...2).contains(quantity[1].count),
      quantity.allSatisfy({ $0.utf8.allSatisfy { (48...57).contains($0) } }) else { return nil }
    return fields[0]
  }

  init?(goal: LiveTabTitle, buttons: [Button], pageTitle: String, metrics: Bool) {
    guard (2...64).contains(buttons.count), LiveTabTitle.valid(pageTitle),
      buttons.indices.allSatisfy({ i in
        let box = buttons[i].frame
        let center = CGPoint(x:box.midX,y:box.midY)
        return !box.isEmpty && !box.isInfinite && box.width > 0 && box.height > 0
          && [box.minX,box.minY,box.maxX,box.maxY].allSatisfy(\.isFinite)
          && !buttons.indices.contains(where:{ $0 != i && buttons[$0].frame.contains(center) })
          && LiveTabTitle.valid(buttons[i].label)
          && !buttons[..<i].contains(where:{ $0.handle == buttons[i].handle })
      }) else { return nil }
    let active = buttons.indices.filter { buttons[$0].selected }
    guard active.count == 1, let selected = active.first else { return nil }
    let decorated = buttons.contains { $0.label.contains(Self.separator) }
    guard !decorated || metrics else { return nil }
    let titles: [[UInt16]] = buttons.compactMap { button in
      if decorated { return Self.undecorated(button.label).map { Array($0.utf16) } }
      return Array(button.label.utf16)
    }
    guard titles.count == buttons.count, titles[selected].elementsEqual(pageTitle.utf16),
      Set(titles).count == titles.count, let target = titles.firstIndex(of:goal.units)
    else { return nil }
    self.buttons = buttons
    self.titles = titles
    self.decorated = decorated
    self.target = target
    self.selected = selected
  }

  func matches(_ next: Self, afterPress: Bool) -> Bool {
    guard selected != target, target == next.target, decorated == next.decorated,
      next.selected == (afterPress ? target : selected),
      titles == next.titles, buttons.count == next.buttons.count else { return false }
    return zip(buttons,next.buttons).allSatisfy { a,b in a.handle == b.handle && a.frame == b.frame }
  }
}

/// A tab activation can complete after AXPress returns. The same unchanged
/// source tab can be observed again. A conflicting observation ends the
/// check immediately and there is no dispatch closure to repeat.
enum LiveTabReadback {
  enum Sample { case pending, selected, conflict }

  static func bounded(deadline: Double?, now: () -> Double = { ProcessInfo.processInfo.systemUptime },
    read: () -> Bool) -> Bool {
    guard let deadline, now() < deadline, read() else { return false }
    return now() < deadline
  }

  /// Browsers restore the selected page's keyboard focus on activation.
  /// This can corroborate the destination, never authorize a tab press.
  static func restoredField(afterPress: Bool, selectedTarget: Bool, role: String, subrole: String?,
    enabled: Bool?, focused: Bool?, bounds: CGRect?, document: CGRect,
    inDocument: () -> Bool) -> Bool {
    guard afterPress, selectedTarget, ActionCheck.textRoles.contains(role), let subrole,
      !Policy.protectedRole(role,subrole), enabled == true, focused == true,
      let bounds, bounds.width > 0, bounds.height > 0, !bounds.isInfinite,
      !document.isEmpty, !document.isInfinite, document.contains(bounds) else { return false }
    return inDocument()
  }
  static func verify(check: () throws -> Void, read: () -> Sample,
    now: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime },
    wait: () -> Void = { Thread.sleep(forTimeInterval:0.04) }) rethrows -> Bool {
    let deadline = now() + 1.4
    while now() < deadline {
      try check()
      let sample = read()
      try check()
      guard now() < deadline else { return false }
      switch sample {
      case .pending: wait()
      case .selected: return true
      case .conflict: return false
      }
    }
    return false
  }
}
#endif
