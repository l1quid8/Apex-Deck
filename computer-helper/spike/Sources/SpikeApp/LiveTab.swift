#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// Only the user's full title and optional size cross the boundary. Keep exact UTF-16
/// identity, including distinctions Swift's normalized String equality loses.
struct LiveTabTitle: Equatable {
  let units: [UInt16]
  let opensLink: Bool
  private(set) var tabCount: Int?
  private(set) var source: LiveWebSource?
  private(set) var address: LiveBlankAddress?
  init?(_ value: Any?) {
    if let object = value as? [String:Any], let destination = LiveBlankAddress(object) {
      units = []
      opensLink = false
      source = .blank
      address = destination
      return
    }
    guard let object = value as? [String:Any], let text = object["title"] as? String,
      text.utf16.count <= 100, Self.valid(text) else { return nil }
    if object.count == 1 { opensLink = false }
    else if let raw = object["tab_count"] {
      guard object.count == 2, let count = LiveInventoryCount.read(raw,maximum:64) else { return nil }
      opensLink = false
      tabCount = count
    } else {
      guard object["disposition"] as? String == "new_active" else { return nil }
      if let raw = object["source"] {
        guard object.count == 3, let name = raw as? String, let condition = LiveWebSource(rawValue:name), condition == .results
        else { return nil }
        source = condition
      } else if object.count != 2 { return nil }
      opensLink = true
    }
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
  private let inventory: Bool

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

  /// A nil goal snapshots the selected tab. Such a snapshot cannot
  /// authorize switching to a tab by title, or vice versa.
  init?(goal: LiveTabTitle?, buttons: [Button], pageTitle: String, metrics: Bool) {
    guard goal?.address == nil, goal?.opensLink != true, ((goal == nil ? 1 : 2)...64).contains(buttons.count), LiveTabTitle.valid(pageTitle),
      goal?.tabCount == nil || goal?.tabCount == buttons.count,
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
      if decorated && (goal != nil || button.label.contains(Self.separator)) {
        return Self.undecorated(button.label).map { Array($0.utf16) }
      }
      return Array(button.label.utf16)
    }
    guard titles.count == buttons.count, titles[selected].elementsEqual(pageTitle.utf16),
      Set(titles).count == titles.count else { return nil }
    if let goal {
      guard let index = titles.firstIndex(of:goal.units) else { return nil }
      target = index
    } else { target = selected }
    inventory = goal == nil
    self.buttons = buttons
    // A new tab can initially omit its memory reading. An inventory never
    // selects by name. Pin every raw label, including any existing metric.
    self.titles = goal == nil ? buttons.map { Array($0.label.utf16) } : titles
    self.decorated = decorated
    self.selected = selected
  }

  func matches(_ next: Self, afterPress: Bool) -> Bool {
    guard !inventory, !next.inventory, selected != target, target == next.target, decorated == next.decorated,
      next.selected == (afterPress ? target : selected),
      titles == next.titles, buttons.count == next.buttons.count else { return false }
    return zip(buttons,next.buttons).allSatisfy { a,b in a.handle == b.handle && a.frame == b.frame }
  }

  func sameSource(_ next: Self) -> Bool {
    inventory && next.inventory && selected == next.selected && decorated == next.decorated && titles == next.titles
      && zip(buttons,next.buttons).allSatisfy { a,b in a.handle == b.handle && a.frame == b.frame }
  }

  /// Navigation may change the selected tab's title, never its handle,
  /// the tab order, or any other tab. Check the URL independently.
  func loadedSameTab(_ next: Self) -> Bool {
    guard inventory, next.inventory, selected == next.selected, buttons.count == next.buttons.count
    else { return false }
    return buttons.indices.allSatisfy { i in
      buttons[i].handle == next.buttons[i].handle && buttons[i].frame == next.buttons[i].frame
        && (i == selected || titles[i] == next.titles[i])
    }
  }

  /// Adding a tab reflows the strip. Remove exactly the newly selected
  /// handle from the comparison, retaining every previous handle and title
  /// in order. The destination document must also independently match.
  func openedOne(_ next: Self) -> Bool {
    guard inventory, next.inventory,
      buttons.count + 1 == next.buttons.count,
      !buttons.contains(where:{ $0.handle == next.buttons[next.selected].handle }) else { return false }
    return buttons.indices.allSatisfy { original in
      let index = original < next.selected ? original : original + 1
      guard buttons[original].handle == next.buttons[index].handle else { return false }
      if titles[original] == next.titles[index] { return true }
      // Only the previously selected tab may gain its first measurement.
      // Its original raw title was corroborated by the active document.
      guard original == selected, next.decorated,
        !buttons[original].label.contains(Self.separator),
        let clean = Self.undecorated(next.buttons[index].label) else { return false }
      return clean.utf16.elementsEqual(titles[original])
    }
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

  /// A lack of writable text attributes alone cannot exclude a protected
  /// or editable control. Missing metadata is distinct from a failed read.
  static func passive(_ read: (String) -> (AXError,CFTypeRef?)) -> Bool {
    ["AXEditable","AXProtected","AXProtectedContent"].allSatisfy { key in
      let (error,value) = read(key)
      switch error {
      case .attributeUnsupported, .noValue: return value == nil
      case .success:
        guard let value, CFGetTypeID(value) == CFBooleanGetTypeID() else { return false }
        return value as? Bool == false
      default: return false
      }
    }
  }

  /// A switch can restore focus to a link. This readback has no action
  /// path and is never available for opening links or navigating a tab.
  static func restoredLink<H: Equatable>(goal: LiveTabTitle?, afterPress: Bool, selectedTarget: Bool,
    subrole: String?, enabled: Bool?, focused: Bool?, bounds: CGRect?, document: CGRect,
    focus: H, area: H, isolated: () -> Bool, readOnly: () -> Bool,
    parent: (H) -> H?, layout: (H) -> (String,String)?) -> Bool {
    guard afterPress, let goal, !goal.opensLink, goal.address == nil, !goal.units.isEmpty,
      selectedTarget, focus != area, subrole == "", enabled == true, focused == true,
      let bounds, bounds.width > 0, bounds.height > 0, !bounds.isInfinite,
      !document.isEmpty, !document.isInfinite, document.contains(bounds),
      isolated(), readOnly() else { return false }
    var first = true
    return LiveWebField.path(from:focus,to:area,parent:parent,group:{ node in
      defer { first = false }
      guard let (role,kind) = layout(node), !Policy.protectedRole(role,kind) else { return false }
      if role == "AXHeading" { return first && kind.isEmpty }
      return role == "AXGroup" && (kind.isEmpty || kind == "AXLandmarkMain")
    }) != nil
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
