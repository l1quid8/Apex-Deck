#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation

/// Complete, unscrolled list and the native handles used to address it.
/// A visible name alone cannot authorize either operation.
struct LiveItemList<H: Equatable>: Equatable {
  struct Row: Equatable {
    let row, cell, label: H
    let name: [UInt16]
    let location: LiveItemLocation
    let box, field: CGRect
  }
  let window, outline: H
  let frame: CGRect
  let parent: LiveItemLocation
  let rows: [Row]
  let selected: Int?

  init?(window: H, outline: H, frame: CGRect, parent: LiveItemLocation, path: [String],
    rows: [Row], all: [H], visible: [H], selected: [H]) {
    guard !frame.isEmpty, !frame.isInfinite, rows.count <= 32, all == visible, rows.map(\.row) == all,
      selected.count <= 1, selected.allSatisfy(all.contains) else { return nil }
    for (i,item) in rows.enumerated() {
      guard item.location.child(of:parent), item.name == item.location.parts.last,
        item.row != item.cell, item.row != item.label, item.cell != item.label,
        !item.box.isEmpty, !item.field.isEmpty, frame.contains(item.box), item.box.contains(item.field),
        rows.prefix(i).allSatisfy({ prior in
          prior.row != item.row && prior.label != item.label && prior.cell != item.cell
          && prior.location.chain.last != item.location.chain.last && prior.box.maxY <= item.box.minY
          && String(decoding:prior.name,as:UTF16.self).caseInsensitiveCompare(
               String(decoding:item.name,as:UTF16.self)) != .orderedSame
        }) else { return nil }
    }
    let index = selected.first.flatMap { all.firstIndex(of:$0) }
    guard parent.shows(path,selected:index.map { rows[$0].name }) else { return nil }
    self.window = window
    self.outline = outline
    self.frame = frame
    self.parent = parent
    self.rows = rows
    self.selected = index
  }

  func target(_ request: LiveItemRequest) -> Int? {
    guard selected == nil, let i = rows.firstIndex(where:{ $0.name == request.name }),
      request.action != .openFolder || rows[i].location.directory else { return nil }
    return i
  }

  func matches(_ later: Self, for request: LiveItemRequest) -> Bool {
    guard let i = target(request), later.window == window, later.frame == frame else { return false }
    switch request.action {
    case .select:
      return later.parent == parent && later.outline == outline && later.rows == rows && later.selected == i
    case .openFolder:
      return later.parent == rows[i].location && later.selected == nil
    }
  }

  /// No second write. An interrupted read or a different result cannot
  /// turn a successful API return into proof of the requested effect.
  func confirm(_ request: LiveItemRequest, check: () throws -> Void, read: () -> Self?,
    now: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime },
    wait: () -> Void = { Thread.sleep(forTimeInterval:0.045) }) rethrows -> Bool {
    let end = now() + 1.6
    var confirmed: Self?
    for _ in 0..<18 {
      try check()
      guard now() < end else { return false }
      let next = read()
      try check()
      guard now() < end else { return false }
      if let next, matches(next,for:request) {
        if let confirmed { return next == confirmed }
        confirmed = next
      } else if confirmed != nil || (next != nil && next != self) { return false }
      wait()
    }
    return false
  }
}
#endif
