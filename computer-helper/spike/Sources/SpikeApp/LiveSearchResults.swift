#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

enum LiveWebSource: String, Equatable {
  case results, blank
}

/// Pin the native container and its ordered child handles. The last
/// recheck is just one bounded AX read after the pointer recipient lookup.
struct LiveResultList<H: Equatable>: Equatable {
  let container: H
  let children: [H]
  let branches: [H]

  init?(rows: [H], area: H, parent: (H) -> H?, read: (H) -> [H]?) {
    guard (2..<LiveObservationBuilder.maxElements).contains(rows.count) else { return nil }
    var paths = [[H]]()
    for row in rows {
      var current = row, path = [row]
      while current != area {
        guard path.count <= Policy.maxAncestry, let next = parent(current), !path.contains(next) else { return nil }
        path.append(next)
        current = next
      }
      paths.append(path)
    }
    // Scattered navigation links under the document itself are not a list.
    guard let common = paths[0].dropFirst().first(where:{ node in
      paths.allSatisfy { $0.contains(node) }
    }), common != area, let children = read(common), children.count >= rows.count,
      children.count <= LiveObservationBuilder.maxElements else { return nil }
    var previous = -1
    var branches = [H]()
    for path in paths {
      guard let index = path.firstIndex(of:common), index > 0 else { return nil }
      let branch = path[index-1]
      guard let at = children.firstIndex(of:branch), at > previous, children.lastIndex(of:branch) == at else { return nil }
      previous = at
      branches.append(branch)
    }
    self.container = common
    self.children = children
    self.branches = branches
  }

  func holds(read: (H) -> [H]?) -> Bool {
    guard let current = read(container) else { return false }
    return children == current
  }
}

extension LiveResultList where H == AXUIElement {
  static func read(_ rows: [H], area: H) -> Self? {
    let owner = pid(area)
    guard owner > 0 else { return nil }
    return Self(rows:rows,area:area,parent:{ node in
      guard let parent = element(node,kAXParentAttribute), pid(parent) == owner else { return nil }
      return parent
    },read:{ container in
      guard let role = string(container,kAXRoleAttribute), ["AXList","AXGroup","AXTable","AXOutline"].contains(role)
      else { return nil }
      return attr(container,kAXChildrenAttribute) as? [H]
    })
  }

  func current() -> Bool {
    holds { attr($0,kAXChildrenAttribute) as? [H] }
  }
}

/// A query in the address alone can be incidental. Require the same
/// nonempty query in a native search form and in the current document
/// title, plus distinct, ordered native results in that document. No
/// addresses, query text or persistent identifiers leave this helper.
struct LiveSearchResults<H: Equatable>: Equatable {
  typealias Control = LiveSearchForm<H>.Control
  struct Row: Equatable {
    let control: Control
    let title: [UInt16]
    let address: [UInt8]
    let heading: H?
  }

  let area: H
  let bounds: CGRect
  let revision: UInt32
  let address: [UInt8]
  let title: [UInt16]
  let form: LiveSearchForm<H>
  let rows: [Row]
  let inventory: LiveResultList<H>
  let queryPeer: LiveQueryPeer<H>?

  init?(area: H, origin: LiveWebProof.Page, bounds: CGRect, title: String?,
    form: LiveSearchForm<H>?, nodes: [LiveNode<H>], proof: (H) -> LiveWebProof?, owned: (H) -> Bool,
    headingOf: (H,H) -> Bool, inventory: ([H]) -> LiveResultList<H>?,
    queryPeer: ((Row) -> LiveQueryPeer<H>?)? = nil) {
    guard !bounds.isEmpty, nodes.count < LiveObservationBuilder.maxElements,
      let form, let units = form.field.exact.value, !units.isEmpty, units.count <= 120,
      owned(form.field.handle), owned(form.button.handle),
      let title, !title.isEmpty, title.utf16.count <= 512 else { return nil }
    let query = String(decoding:units,as:UTF16.self)
    guard LiveText.clean(query).utf16.elementsEqual(units), !query.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty,
      origin.contains(query), Self.namesQuery(title,query:query) else { return nil }

    let top = max(form.field.frame.maxY,form.button.frame.maxY)
    var visible = [Row]()
    for node in nodes where node.role == "AXLink" {
      guard let box = node.frame, box.minY >= top, bounds.intersects(box),
        let proof = proof(node.handle), let heading = proof.title, !heading.isEmpty else { continue }
      // Look for an actual link title, not a thumbnail, list label,
      // navigation control or nearby text. A title without metadata
      // must itself have a corresponding native heading.
      var headingHandle: H?
      if !node.label.utf16.starts(with:(heading+" ").utf16) {
        let matching = nodes.filter { item in
          item.role == "AXHeading" && item.recognized == nil &&
            (item.label.isEmpty ? item.value ?? "" : item.label).utf16.elementsEqual(heading.utf16)
            && item.frame.map { !$0.isEmpty && box.insetBy(dx:-1,dy:-1).contains($0) } == true
        }
        if matching.isEmpty { continue }
        guard matching.count == 1, let match = matching.first, owned(match.handle),
          headingOf(match.handle,node.handle) else { return nil }
        headingHandle = match.handle
      }
      // A trailing partial row cannot establish an additional result.
      if box.maxY > bounds.maxY { continue }
      guard proof.stillAtOrigin(origin), let link = proof.target, link.host == origin.host,
        owned(node.handle), node.actions.contains(kAXPressAction),
        let control = Control(node,in:bounds) else { return nil }
      let row = Row(control:control,title:Array(heading.utf16),address:Array(link.address.utf8),heading:headingHandle)
      guard !visible.contains(where:{ $0.control.handle == node.handle || $0.address == row.address
        || $0.title == row.title }) else { return nil }
      visible.append(row)
    }
    let peer: LiveQueryPeer<H>?
    if visible.count == 1, let corroborated = queryPeer?(visible[0]) {
      peer = corroborated
    } else {
      guard visible.count >= 2 else { return nil }
      peer = nil
    }
    visible.sort { $0.control.frame.minY < $1.control.frame.minY }
    var bottom = top, left = bounds.minX, right = bounds.maxX
    for row in visible {
      let box = row.control.frame
      left = max(left,box.minX)
      right = min(right,box.maxX)
      guard left < right, box.minY >= bottom else { return nil }
      bottom = box.maxY
    }
    guard let pinned = inventory(visible.map(\.control.handle) + (peer.map { [$0.link] } ?? [])) else { return nil }
    if let peer, peer.container != pinned.container || peer.branches != pinned.branches { return nil }
    self.queryPeer = peer
    self.inventory = pinned
    self.area = area
    self.bounds = bounds
    revision = origin.revision
    address = Array(origin.address.utf8)
    self.title = Array(title.utf16)
    self.form = form
    rows = visible
  }

  /// An ordinary article heading is insufficient. Require a delimited
  /// positive duration outside the title. Do not silently skip a row
  /// with ambiguous metadata and promote another one in its place.
  func media(at position: UInt64) -> (control:Control,duration:Double)? {
    guard queryPeer == nil, rows.count >= 2, (1...5).contains(position), rows.count >= position else { return nil }
    var duration = 0
    for row in rows.prefix(Int(position)) {
      let label = row.control.exact.label
      guard label.count <= 512, label.starts(with:row.title + [32]) else { return nil }
      let suffix = String(decoding:label.dropFirst(row.title.count + 1),as:UTF16.self)
      let components = suffix.components(separatedBy:", ")
      guard components.count <= 3 else { return nil }
      var last = 3
      duration = 0
      for part in components {
        let fields = part.components(separatedBy:" ")
        guard fields.count == 2, let number = Int(fields[0]), (0...9999).contains(number),
          String(number) == fields[0],
          let unit = ["second","minute","hour"].firstIndex(where:{ $0 + (number == 1 ? "" : "s") == fields[1] }),
          unit < last, last == 3 || number < 60 else { return nil }
        last = unit
        duration += number * [1,60,3600][unit]
      }
      guard duration > 0 else { return nil }
    }
    return (rows[Int(position) - 1].control,Double(duration))
  }

  private static func namesQuery(_ title: String, query: String) -> Bool {
    let part = Array(query.utf16)
    let whole = Array(title.utf16)
    if whole == part { return true }
    func delimiter(_ scalar: Unicode.Scalar?) -> Bool {
      guard let scalar else { return false }
      return CharacterSet.punctuationCharacters.contains(scalar) || scalar == "|"
    }
    if whole.starts(with:part) {
      let suffix = String(decoding:whole.dropFirst(part.count),as:UTF16.self).trimmingCharacters(in:.whitespaces)
      if delimiter(suffix.unicodeScalars.first) { return true }
    }
    if whole.suffix(part.count).elementsEqual(part) {
      let prefix = String(decoding:whole.dropLast(part.count),as:UTF16.self).trimmingCharacters(in:.whitespaces)
      return delimiter(prefix.unicodeScalars.last)
    }
    return false
  }
}

/// The stable results list and the exact terminal state of the one
/// authorized edit. The original form is retained only to identify the
/// original document and rows, never as permission to submit a new value.
struct LiveEditedResults<H: Equatable> {
  let before: LiveSearchResults<H>
  let form: LiveSearchForm<H>
  let selection: NSRange

  init?(before: LiveSearchResults<H>, form: LiveSearchForm<H>, frame: CGRect, query: String, selection: NSRange) {
    guard form.follows(before.form,query:query), form.field.frame == frame,
      before.form.field.exact.value != form.field.exact.value,
      selection == NSRange(location:query.utf16.count,length:0) else { return nil }
    self.before = before
    self.form = form
    self.selection = selection
  }

  func matches(_ rows: LiveSearchResults<H>?, form current: LiveSearchForm<H>, query: String, selection caret: NSRange) -> Bool {
    rows == before && current == form && caret == selection && form.field.exact.value == Array(query.utf16)
  }
}

extension LiveSearchResults where H == AXUIElement {
  func queryCurrent(owner: pid_t) -> Bool {
    if let queryPeer { return queryPeer.current(owner:owner,inventory:inventory) }
    return inventory.current()
  }

  static func headingOf(_ heading: AXUIElement, link: AXUIElement) -> Bool {
    guard pid(heading) == pid(link), string(heading,kAXRoleAttribute) == "AXHeading",
      let parent = element(heading,kAXParentAttribute) else { return false }
    return CFEqual(parent,link) || LiveWebView.belongs(parent,to:link)
  }

  /// The full projected rows are compared again on refresh and inside
  /// the input callback. Re-read their raw handles after slower tab
  /// strip checks so a same-address SPA update cannot reuse a title.
  func holds(in document: LiveWebView.Document, owner: pid_t, focusedFrame: CGRect? = nil,
    edited: LiveEditedResults<H>? = nil) -> Bool {
    guard CFEqual(document.area,area), pid(area) == owner, bounds == document.bounds,
      revision == document.page.revision, document.page.address.utf8.elementsEqual(address),
      form.stillOwned(in:area) else { return false }
    func unchanged(_ control: Control, pinned: CGRect? = nil) -> Bool {
      let node = control.handle
      guard pid(node) == owner, LiveWebView.topDocument(node,is:area), rect(node) == (pinned ?? control.frame),
        actions(node) == control.actions else { return false }
      let live = LiveHelperBackend.liveRead(node)
      return live.readable && !live.secure && live.exact == control.exact
    }
    for row in rows {
      if let heading = row.heading, !Self.headingOf(heading,link:row.control.handle) { return false }
      guard unchanged(row.control),
        LiveWebView.address(row.control.handle)?.absoluteString.utf8.elementsEqual(row.address) == true
      else { return false }
    }
    if let edited, edited.before != self || focusedFrame != nil { return false }
    return unchanged(edited?.form.field ?? form.field,pinned:focusedFrame) && unchanged(form.button)
      && string(area,kAXTitleAttribute)?.utf16.elementsEqual(title) == true
      && LiveWebView.address(area)?.absoluteString.utf8.elementsEqual(address) == true
      && attr(area,"AXLoaded") as? Bool == true
  }
}
#endif
