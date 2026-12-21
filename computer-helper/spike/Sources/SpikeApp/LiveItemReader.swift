#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore
import Security

/// Read a single standard, focused native file list. Do not walk the
/// desktop, a sidebar, other windows, or file contents.
enum LiveItemReader {
  typealias List = LiveItemList<AXUIElement>

  static func trusted(_ app: NSRunningApplication) -> Bool {
    app.isActive && signed(app)
  }

  private static func signed(_ app: NSRunningApplication) -> Bool {
    let bundle = "com.apple.finder"
    var requirement: SecRequirement?
    var process: SecCode?
    guard app.bundleIdentifier == bundle, !app.isTerminated,
      app.executableURL?.path == "/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder",
      NSRunningApplication.runningApplications(withBundleIdentifier:bundle).map(\.processIdentifier) == [app.processIdentifier],
      SecRequirementCreateWithString("anchor apple and identifier \"com.apple.finder\"" as CFString,[],&requirement) == errSecSuccess,
      let requirement, SecCodeCopyGuestWithAttributes(nil,
        [kSecGuestAttributePid:NSNumber(value:app.processIdentifier)] as CFDictionary,[],&process) == errSecSuccess,
      let process, SecCodeCheckValidity(process,[],requirement) == errSecSuccess else { return false }
    return true
  }

  /// A desktop surface never counts as a standard window. Do not
  /// descend into it, or ignore any other kind of extra surface.
  private static func inventory(_ owner: pid_t) -> [AXUIElement]? {
    let app = AXUIElementCreateApplication(owner)
    guard let all = attr(app,kAXWindowsAttribute) as? [AXUIElement], all.count <= 3,
      all.allSatisfy({ pid($0) == owner }) else { return nil }
    let windows = all.filter {
      !(string($0,kAXRoleAttribute) == "AXScrollArea" && string($0,kAXSubroleAttribute) == "AXDesktop")
    }
    return all.count - windows.count <= 1 ? windows : nil
  }

  private static func attached(_ t: WindowTarget, outline: AXUIElement) -> Bool {
    let owner = t.app.processIdentifier
    guard !t.app.isTerminated, t.app.launchDate == t.launch,
      pid(t.window) == owner, windowNumber(t.window) == t.windowID, rect(t.window) == t.frame,
      string(t.window,kAXRoleAttribute) == kAXWindowRole, string(t.window,kAXSubroleAttribute) == "AXStandardWindow",
      attr(t.window,kAXMinimizedAttribute) as? Bool == false, attr(t.window,kAXModalAttribute) as? Bool == false,
      pid(outline) == owner, same(element(outline,kAXWindowAttribute),t.window),
      string(outline,kAXRoleAttribute) == "AXOutline", attr(outline,kAXEnabledAttribute) as? Bool == true,
      safe(outline,root:owner) else { return false }
    return true
  }

  private static func bound(_ t: WindowTarget, outline: AXUIElement) -> Bool {
    t.app.isActive && attached(t,outline:outline)
  }

  /// Terminal readback only. No input or frame for another action can
  /// come from this read of the original list after focus transferred.
  static func unchangedAfterOpen(_ t: WindowTarget, original: List) -> Bool {
    func intact() -> Bool {
      !t.app.isActive && inventory(t.app.processIdentifier) == [t.window]
        && attached(t,outline:original.outline)
    }
    return signed(t.app) && original.window == t.window && original.selected == nil && intact()
      && list(t,focus:original.outline,verify:intact) == original
  }

  static func window(_ t: WindowTarget, focus: AXUIElement) -> Bool {
    let app = AXUIElementCreateApplication(t.app.processIdentifier)
    return inventory(t.app.processIdentifier) == [t.window] && bound(t,outline:focus)
      && same(element(app,kAXFocusedWindowAttribute),t.window) && same(element(app,kAXFocusedUIElementAttribute),focus)
  }

  private static func children(_ node: AXUIElement) -> [AXUIElement]? {
    guard let list = attr(node,kAXChildrenAttribute) as? [AXUIElement], list.count <= 64 else { return nil }
    return list
  }

  private static func location(_ n: AXUIElement) -> LiveItemLocation? {
    guard let url = attr(n,"AXURL") as? URL else { return nil }
    return LiveItemLocation.read(url)
  }

  static func includesSelection(_ last: String, lastItem: LiveItemLocation?,
    selection: LiveItemLocation?) -> Bool {
    guard let selection, selection == lastItem else { return false }
    return selection.parts.last == Array(last.utf16)
  }

  private static func listPath(_ bar: AXUIElement, selected: LiveItemLocation?, in t: WindowTarget) -> (LiveItemLocation,[String])? {
    guard let crumbs = children(bar), (3...26).contains(crumbs.count) else { return nil }
    let owner = t.app.processIdentifier
    var path = [String]()
    for crumb in crumbs {
      guard pid(crumb) == owner, same(element(crumb,kAXParentAttribute),bar),
        string(crumb,kAXRoleAttribute) == "AXStaticText", let name = string(crumb,kAXValueAttribute),
        !name.isEmpty, let bounds = rect(crumb), !bounds.isEmpty,
        t.frame.insetBy(dx:-1,dy:-1).contains(bounds) else { return nil }
      path.append(name)
    }
    guard let title = string(t.window,kAXTitleAttribute) else { return nil }
    // The final two crumbs may have the same title. Only the URL and
    // exact identity from the selected row distinguish parent and child.
    var index = crumbs.count-1
    guard let tail = location(crumbs[index]) else { return nil }
    if includesSelection(path[index],lastItem:tail,selection:selected) { index -= 1 }
    guard path[index].utf16.elementsEqual(title.utf16),
      let parent = location(crumbs[index]), parent.directory,
      selected?.child(of:parent) != false,
      parent.shows(Array(path.prefix(index+1))) else { return nil }
    switch readString(t.window,kAXDocumentAttribute) {
    case .failed: return nil
    case .empty: break
    case .value(let address):
      guard let url = URL(string:address), LiveItemLocation.read(url) == parent else { return nil }
    }
    return (parent,path)
  }

  private static func child(_ n: AXUIElement, of parent: AXUIElement, in t: WindowTarget) -> Bool {
    pid(n) == t.app.processIdentifier && same(element(n,kAXWindowAttribute),t.window)
      && same(element(n,kAXParentAttribute),parent)
  }

  private static func row(_ row: AXUIElement, outline: AXUIElement, chosen: Bool,
    in t: WindowTarget) -> List.Row? {
    guard child(row,of:outline,in:t), string(row,kAXRoleAttribute) == "AXRow",
      string(row,kAXSubroleAttribute) == "AXOutlineRow", attr(row,"AXDisclosureLevel") as? Int == 0,
      attr(row,"AXDisclosing") as? Bool != true, attr(row,kAXSelectedAttribute) as? Bool == chosen,
      let box = rect(row), let cells = children(row), (1...12).contains(cells.count) else { return nil }
    var result: List.Row?
    for cell in cells {
      guard child(cell,of:row,in:t), string(cell,kAXRoleAttribute) == "AXCell",
        attr(cell,kAXEnabledAttribute) as? Bool == true, let content = children(cell), content.count <= 4 else { return nil }
      for label in content {
        guard child(label,of:cell,in:t), let role = string(label,kAXRoleAttribute) else { return nil }
        if ["AXImage","AXStaticText","AXDisclosureTriangle"].contains(role) { continue }
        guard result == nil, role == kAXTextFieldRole, safe(label,root:t.app.processIdentifier),
          attr(label,kAXEnabledAttribute) as? Bool == true,
          let name = string(label,kAXValueAttribute), let filename = string(label,"AXFilename"),
          name.utf16.elementsEqual(filename.utf16), let file = location(label),
          let field = rect(label), actions(label).contains("AXOpen"),
          let bounds = rect(cell), bounds.contains(field) else { return nil }
        result = List.Row(row:row,cell:cell,label:label,name:Array(name.utf16),location:file,box:box,field:field)
      }
    }
    return result
  }

  /// A collapsed native status strip is represented *below* the window.
  /// It and its single text child must both be inert. No general unknown
  /// role or active menu receives an exemption.
  static func collapsed(_ box: CGRect, child: CGRect, window: CGRect) -> Bool {
    !box.isEmpty && !child.isEmpty && box.contains(child)
      && box.minX == window.minX && box.width == window.width && box.minY == window.maxY
      && box.height <= 40 && !child.intersects(window)
  }

  private static func inertStatus(_ node: AXUIElement, in t: WindowTarget) -> Bool {
    func inert(_ e: AXUIElement) -> Bool {
      var names: CFArray?
      return pid(e) == t.app.processIdentifier && attr(e,kAXFocusedAttribute) as? Bool == false
        && AXUIElementCopyActionNames(e,&names) == .success && (names as? [String])?.isEmpty == true
    }
    guard inert(node), let box = rect(node), let items = children(node), items.count == 1,
      let label = items.first, string(label,kAXRoleAttribute) == kAXStaticTextRole,
      same(element(label,kAXParentAttribute),node), inert(label), let frame = rect(label),
      children(label)?.isEmpty == true else { return false }
    return collapsed(box,child:frame,window:t.frame)
  }

  static func read(_ t: WindowTarget) -> List? {
    let app = AXUIElementCreateApplication(t.app.processIdentifier)
    guard trusted(t.app), let focus = element(app,kAXFocusedUIElementAttribute), window(t,focus:focus)
    else { return nil }
    return list(t,focus:focus,verify:{ window(t,focus:focus) })
  }

  private static func list(_ t: WindowTarget, focus: AXUIElement, verify: () -> Bool) -> List? {
    var lists = 0, visits = 0, strips = 0
    var direct = [AXUIElement]()
    var bar: AXUIElement?
    func find(_ node: AXUIElement, depth: Int) -> Bool {
      visits += 1
      guard depth <= 8, visits <= 96, pid(node) == t.app.processIdentifier,
        let role = string(node,kAXRoleAttribute) else { return false }
      switch readString(node,kAXSubroleAttribute) {
      case .failed: return false
      case .value(let subrole):
        if ["AXSourceList","AXSearchField","AXDialog","AXSystemDialog"].contains(subrole)
          || Policy.protectedRole(role,subrole) { return false }
      case .empty: break
      }
      switch role {
      case "AXUnknown":
        guard depth == 3, strips == 0, inertStatus(node,in:t) else { return false }
        strips += 1
      case "AXMenuButton":
        // Validate the complete set of window controls together below.
        guard depth == 1 else { return false }
      case "AXOutline":
        guard same(node,focus) else { return false }
        lists += 1
      case "AXList":
        guard bar == nil, same(element(node,kAXWindowAttribute),t.window) else { return false }
        bar = node
      case "AXWindow","AXSplitGroup","AXScrollArea","AXGroup":
        guard (role != "AXWindow" || depth == 0), let items = children(node),
          items.allSatisfy({ find($0,depth:depth+1) }) else { return false }
        if depth == 0 { direct = items }
      case "AXScrollBar","AXSplitter","AXButton","AXStaticText","AXImage","AXGrowArea": break
      default: return false
      }
      return true
    }
    guard find(t.window,depth:0), lists == 1, let bar,
      let chrome = LiveListChrome.read(t,outline:focus,bar:bar,children:direct),
      let all = attr(focus,"AXRows") as? [AXUIElement], all.count <= 32,
      let visible = attr(focus,"AXVisibleRows") as? [AXUIElement], all == visible,
      let selection = attr(focus,"AXSelectedRows") as? [AXUIElement], selection.count <= 1,
      let elements = children(focus) else { return nil }
    var rows = [List.Row]()
    for child in elements {
      guard let role = string(child,kAXRoleAttribute) else { return nil }
      if role == "AXColumn" || role == "AXGroup" { continue }
      guard let value = row(child,outline:focus,chosen:selection.contains(child),in:t) else { return nil }
      rows.append(value)
    }
    let selected = rows.first(where:{ selection.contains($0.row) })?.location
    guard selection.isEmpty == (selected == nil), let (directory,path) = listPath(bar,selected:selected,in:t),
      let list = List(window:t.window,outline:focus,frame:t.frame,parent:directory,path:path,rows:rows,
      all:all,visible:visible,selected:selection,
      directoryLabel:selection.isEmpty ? children(bar)?.last : nil,chrome:chrome), verify(),
      children(t.window) == direct,
      attr(focus,"AXSelectedRows") as? [AXUIElement] == selection else { return nil }
    return list
  }

  enum Publication { case pending, ready, conflict }

  /// Finder may advertise a new window before it publishes the new
  /// title and focused outline. A known different recipient is terminal.
  static func publication<H: Equatable>(source: H, outline: H, sourceID: CGWindowID, destination: H,
    active: H?, control: H?, owner: H?, role: String?, expected: [UInt16],
    title: String?, id: CGWindowID?, frame: CGRect?) -> Publication {
    if let title, !title.isEmpty && !title.utf16.elementsEqual(expected) { return .conflict }
    if let id, id == sourceID || id == 0 { return .conflict }
    if let role, role != "AXOutline" { return .conflict }
    if let active, active != source && active != destination { return .conflict }
    if let owner, owner != source && owner != destination { return .conflict }
    if let owner, let active, owner != active { return .conflict }
    if let control, let window = owner ?? active, (window == source) != (control == outline) {
      return .conflict
    }
    guard active == destination, control != nil, owner == destination, role != nil,
      let title, !title.isEmpty, id != nil, let frame, !frame.isEmpty, !frame.isInfinite else { return .pending }
    return .ready
  }

  static func held<H: Equatable>(_ selected: H, source: [H]?, destination: [H]?) -> Bool {
    source == [selected] && destination == []
  }

  /// Read-only proof after one invocation. The second window is never
  /// promoted to a target and cannot authorize further input.
  static func effect(_ t: WindowTarget, original: List, request: LiveItemRequest) -> List.Effect? {
    let owner = t.app.processIdentifier
    let app = AXUIElementCreateApplication(owner)
    guard trusted(t.app), let windows = inventory(owner), windows.contains(t.window) else { return .conflict }
    let active = element(app,kAXFocusedWindowAttribute)
    let control = element(app,kAXFocusedUIElementAttribute)
    let focusWindow = control.flatMap { element($0,kAXWindowAttribute) }
    let role = control.flatMap { string($0,kAXRoleAttribute) }
    if windows == [t.window] {
      if let active, !same(active,t.window) { return .conflict }
      if let focusWindow, !same(focusWindow,t.window) { return .conflict }
      if let role, role != "AXOutline" { return .conflict }
      if request.action == .select, let control, !same(control,original.outline) { return .conflict }
      guard let latest = read(t) else { return nil }
      if request.source == .similarFiles {
        guard latest.rows == original.rows, latest.parent == original.parent,
          let i = original.target(request), let j = original.peer(for:request,at:i),
          visible(latest.rows[j],in:t), visible(latest.rows[i],in:t) else { return .conflict }
      }
      return .single(latest)
    }
    guard request.action == .openFolder, windows.count == 2, original.window == t.window,
      let index = original.target(request), let other = windows.first(where:{ !same($0,t.window) })
    else { return .conflict }
    let id = windowNumber(other), frame = rect(other), title = string(other,kAXTitleAttribute)
    switch publication(source:t.window,outline:original.outline,sourceID:t.windowID,destination:other,
      active:active,control:control,owner:focusWindow,role:role,expected:request.name,title:title,id:id,frame:frame) {
    case .conflict: return .conflict
    case .pending: return nil
    case .ready: break
    }
    guard let id, let frame, let title, let outline = control else { return nil }
    let destination = WindowTarget(app:t.app,launch:t.launch,window:other,windowID:id,frame:frame,title:title)
    func pair() -> Bool {
      inventory(owner) == windows && bound(t,outline:original.outline) && bound(destination,outline:outline)
        && string(other,kAXTitleAttribute)?.utf16.elementsEqual(request.name) == true
        && same(element(app,kAXFocusedWindowAttribute),other) && same(element(app,kAXFocusedUIElementAttribute),outline)
    }
    guard pair() else { return .conflict }
    guard let source = list(t,focus:original.outline,verify:pair),
      let opened = list(destination,focus:outline,verify:pair) else { return pair() ? nil : .conflict }
    let selected = original.rows[index]
    guard held(selected.row,source:attr(original.outline,"AXSelectedRows") as? [AXUIElement],
      destination:attr(outline,"AXSelectedRows") as? [AXUIElement]),
      attr(selected.row,kAXSelectedAttribute) as? Bool == true, location(selected.label) == selected.location,
      pair() else { return .conflict }
    return .pair(source:source,destination:opened,id:id)
  }

  private static func visible(_ row: List.Row, in t: WindowTarget) -> Bool {
    let point = CGPoint(x:row.field.midX,y:row.field.midY)
    return LiveNativePointer.strictPermit(point,in:t,matching:row.label) != nil
  }

  /// Creation concerns the visible directory itself. Use the path bar's
  /// exact local URL and native label rather than any of its child rows.
  static func creationField(_ list: List, request: LiveItemRequest, in t: WindowTarget,
    exempt: [CGRect]) -> CGRect? {
    guard list.permitsCreation(request), let label = list.directoryLabel,
      let bar = element(label,kAXParentAttribute), string(bar,kAXRoleAttribute) == "AXList",
      child(label,of:bar,in:t), children(bar)?.last == label,
      string(label,kAXRoleAttribute) == "AXStaticText", location(label) == list.parent,
      let name = request.parent, string(label,kAXValueAttribute)?.utf16.elementsEqual(name) == true,
      string(t.window,kAXTitleAttribute)?.utf16.elementsEqual(name) == true,
      let field = rect(label), !field.isEmpty, t.frame.contains(field),
      !exempt.contains(where:{ $0.intersects(field) || $0.intersects(CGRect(
        x:t.frame.minX,y:t.frame.minY,width:t.frame.width,height:36)) }),
      !list.rows.contains(where:{ row in exempt.contains { $0.intersects(row.field) } }),
      focusedAndEmpty(list,in:t) else { return nil }
    return field
  }

  typealias DirectoryHit = LiveDirectoryHit<AXUIElement>

  /// The system may hit the path bar itself instead of a static label.
  /// Only accept that bar when the complete native layout uniquely
  /// identifies the same terminal component. Never click this element.
  static func creationHit(_ list: List, request: LiveItemRequest, in t: WindowTarget,
    field: CGRect, exempt: [CGRect]) -> DirectoryHit? {
    guard let label = list.directoryLabel, let bar = list.chrome?.bar,
      creationField(list,request:request,in:t,exempt:exempt) == field,
      same(element(label,kAXParentAttribute),bar), let bounds = rect(bar), let elements = children(bar),
      (3...26).contains(elements.count) else { return nil }
    var frames = [CGRect]()
    for e in elements {
      guard child(e,of:bar,in:t), string(e,kAXRoleAttribute) == "AXStaticText",
        let frame = rect(e), t.frame.insetBy(dx:-1,dy:-1).contains(frame) else { return nil }
      frames.append(frame)
    }
    let app = AXUIElementCreateApplication(t.app.processIdentifier)
    var hit: AXUIElement?
    guard AXUIElementCopyElementAtPosition(app,Float(field.midX),Float(field.midY),&hit) == .success,
      let hit, same(element(hit,kAXWindowAttribute),t.window), pid(hit) == t.app.processIdentifier,
      let pin = DirectoryHit(bar:bar,bounds:bounds,children:elements,frames:frames,leaf:label,field:field,hit:hit),
      stillVisible(pin) else { return nil }
    return pin
  }

  private static func stillVisible(_ anchor: DirectoryHit) -> Bool {
    let frames = anchor.children.map(rect)
    return anchor.stillMatches(children:children(anchor.bar),bounds:rect(anchor.bar),frames:frames)
  }

  static func creationPermit(_ list: List, request: LiveItemRequest, in t: WindowTarget,
    anchor: DirectoryHit, exempt: [CGRect]) -> LiveNativePointer.Permit? {
    let field = anchor.field
    guard creationHit(list,request:request,in:t,field:field,exempt:exempt) == anchor,
      let permit = LiveNativePointer.strictPermit(CGPoint(x:field.midX,y:field.midY),in:t,matching:anchor.hit),
      stillVisible(anchor), permit.holds() else { return nil }
    return permit
  }

  static func ready(_ expected: List, request: LiveItemRequest, in t: WindowTarget, exempt: [CGRect]) -> Bool {
    guard let index = expected.target(request) else { return false }
    let row = expected.rows[index]
    var writable = DarwinBoolean(false)
    guard !exempt.contains(where:{ $0.intersects(row.field) }), same(t.window,expected.window),
      AXUIElementIsAttributeSettable(expected.outline,"AXSelectedRows" as CFString,&writable) == .success, writable.boolValue,
      window(t,focus:expected.outline), child(row.label,of:row.cell,in:t), child(row.cell,of:row.row,in:t),
      child(row.row,of:expected.outline,in:t), rect(row.label) == row.field, rect(row.row) == row.box,
      actions(row.label).contains("AXOpen"), attr(row.label,kAXEnabledAttribute) as? Bool == true,
      string(row.label,kAXValueAttribute)?.utf16.elementsEqual(row.name) == true,
      attr(row.row,kAXSelectedAttribute) as? Bool == false,
      (attr(expected.outline,"AXSelectedRows") as? [AXUIElement])?.isEmpty == true,
      location(row.label) == row.location, safe(row.label,root:t.app.processIdentifier) else { return false }
    let app = AXUIElementCreateApplication(t.app.processIdentifier)
    var hit: AXUIElement?
    guard AXUIElementCopyElementAtPosition(app,Float(row.field.midX),Float(row.field.midY),&hit) == .success,
      same(hit,row.label) else { return false }
    if request.source != nil {
      guard let deadline = Thread.current.threadDictionary["axDeadline"] as? Double,
        let title = string(t.window,kAXTitleAttribute), Array(title.utf16) == expected.parent.parts.last,
        expected.sourceHolds(request,exempt:exempt,visible:{ visible($0,in:t) },resolve:{
          Self.row($0.row,outline:expected.outline,chosen:false,in:t)
        }),
        attr(expected.outline,"AXRows") as? [AXUIElement] == expected.rows.map(\.row),
        attr(expected.outline,"AXVisibleRows") as? [AXUIElement] == expected.rows.map(\.row),
        ProcessInfo.processInfo.systemUptime < deadline else { return false }
    }
    return focusedAndEmpty(expected,in:t)
  }

  static func focusedAndEmpty(_ expected: List, in t: WindowTarget) -> Bool {
    let app = AXUIElementCreateApplication(t.app.processIdentifier)
    guard same(t.window,expected.window), let chrome = expected.chrome,
      let direct = children(t.window), direct == chrome.children,
      LiveListChrome.read(t,outline:expected.outline,bar:chrome.bar,children:direct) == chrome,
      window(t,focus:expected.outline) else { return false }
    return (attr(expected.outline,"AXSelectedRows") as? [AXUIElement])?.isEmpty == true
      && same(element(app,kAXFocusedWindowAttribute),expected.window)
      && same(element(app,kAXFocusedUIElementAttribute),expected.outline)
  }
}
#endif
