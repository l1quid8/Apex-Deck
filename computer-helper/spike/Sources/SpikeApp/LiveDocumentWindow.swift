#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import ApplicationServices
import SpikeCore

/// A filename is a selector, never a URL or a capability. Resolve against all
/// the current app's document windows. Keep the URL and inode in the helper.
enum LiveDocumentWindow {
  enum Position { case source, destination, other }

  /// Reject a late responder change while confirming a named edit. The
  /// caller still owns the final delivery gate and the single write.
  static func confirmEditor(value: String, range: NSRange, gate: () throws -> Void,
    members: () -> Bool, focused: () -> ApexDriver.State?) throws {
    try gate()
    guard members() else { throw Refusal("target_changed") }
    try gate()
    guard focused()?.matches(value,range) == true else { throw Refusal("field_changed") }
    try gate()
  }

  /// Avoid extending a transfer by a full per-attribute timeout on each
  /// read. No missing or late responder can stand in for the requested one.
  static func focused(_ root: AXUIElement, _ key: String, until deadline: Double) -> AXUIElement? {
    let remaining = deadline - ProcessInfo.processInfo.systemUptime
    var value: CFTypeRef?
    guard remaining >= 0.001,
      AXUIElementSetMessagingTimeout(root,Float(min(0.04,remaining))) == .success,
      ProcessInfo.processInfo.systemUptime < deadline,
      AXUIElementCopyAttributeValue(root,key as CFString,&value) == .success,
      ProcessInfo.processInfo.systemUptime < deadline,
      let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
    return (value as! AXUIElement)
  }

  /// The system can return from AXRaise before moving the key window.
  /// Only a direct transfer is valid, and we never issue a second raise.
  static func waitForRaise(read: (Double) -> Position, check: () throws -> Void,
    now: () -> Double = { ProcessInfo.processInfo.systemUptime },
    pause: () -> Void = { Thread.sleep(forTimeInterval:0.006) }) throws {
    let limit = now() + 0.15
    for _ in 0..<25 {
      try check()
      guard now() < limit else { break }
      let position = read(limit)
      try check()
      guard now() < limit else { break }
      switch position {
      case .destination: return
      case .source: pause()
      case .other: throw Refusal("target_changed")
      }
    }
    throw Refusal("target_changed")
  }

  struct File: Equatable {
    let address: [UInt8]
    let volume: dev_t
    let inode: ino_t
    let birth: Int
    let nanos: Int
  }

  static func plausible(_ url: URL) -> Bool {
    guard url.baseURL == nil, url.isFileURL, url.user == nil, url.password == nil,
      url.port == nil, url.host?.isEmpty != false, url.fragment == nil, url.query == nil,
      !url.hasDirectoryPath, let components = URLComponents(url:url,resolvingAgainstBaseURL:false),
      components.percentEncodedPath.hasPrefix("/"), !components.percentEncodedPath.lowercased().contains("%2f"),
      !components.path.contains("//"), !components.path.contains("\\"),
      !components.path.unicodeScalars.contains(where:CharacterSet.controlCharacters.contains)
    else { return false }
    let names = components.path.split(separator:"/")
    return !names.isEmpty && !names.contains("..") && !names.contains(".")
  }

  /// Words that chose the front document must fit no other open one, so each
  /// of those has to be read. A typed file name is settled by the names alone.
  static func unique(_ name: LiveDocumentName, files: [URL?], count: Int, front: Int? = nil,
    text: (Int) -> String? = { _ in nil }) -> Int? {
    guard (1...12).contains(count), count == files.count,
      name.windowCount == nil || name.windowCount == count else { return nil }
    let requested = String(decoding:name.units,as:UTF16.self)
    var result: Int?
    for (index,item) in files.enumerated() {
      guard let item, plausible(item) else { return nil }
      let leaf = item.lastPathComponent
      if let heading = name.heading, index != front {
        guard let text = text(index), !heading.fits(leaf,text:text) else { return nil }
      } else if leaf.caseInsensitiveCompare(requested) == .orderedSame {
        guard result == nil, leaf.utf16.elementsEqual(name.units) else { return nil }
        result = index
      }
    }
    return result
  }

  /// The last thing asked before the write. Another window can be saved under the same name, or given the same first
  /// line, after everything else was read, and then the words no longer say which document is meant.
  static func stillAlone(_ name: LiveDocumentName, at index: Int, count: Int, address: (Int) -> URL?,
    text: (Int) -> String?) -> Bool {
    name.heading == nil || unique(name,files:(0..<count).map(address),count:count,front:index,text:text) == index
  }

  static func file(_ url: URL) -> File? {
    guard plausible(url), url.path.utf8.elementsEqual(url.resolvingSymlinksInPath().path.utf8),
      let values = try? url.resourceValues(forKeys:[.isRegularFileKey,.isAliasFileKey,.isSymbolicLinkKey,.volumeIsLocalKey]),
      values.isRegularFile == true, values.isAliasFile == false, values.isSymbolicLink == false,
      values.volumeIsLocal == true else { return nil }
    var info = stat()
    guard url.withUnsafeFileSystemRepresentation({ path in
      guard let path else { return false }
      return lstat(path,&info) == 0 && (info.st_mode & S_IFMT) == S_IFREG
    }) else { return nil }
    return File(address:Array(url.absoluteString.utf8),volume:info.st_dev,inode:info.st_ino,
      birth:info.st_birthtimespec.tv_sec,nanos:info.st_birthtimespec.tv_nsec)
  }

  struct Entry {
    let id: CGWindowID
    let window: AXUIElement
    let frame: CGRect
    let url: URL
    /// The editor its text was read from, when the name is words this document must not fit.
    var editor: AXUIElement?
    func matches(_ other: Self) -> Bool {
      id == other.id && CFEqual(window,other.window) && frame == other.frame
        && url.absoluteString.utf8.elementsEqual(other.url.absoluteString.utf8)
    }
  }

  struct Inventory {
    let entries: [Entry]
    let file: File
    let index: Int
    var selected: Entry { entries[index] }
    func matches(_ other: Self) -> Bool {
      index == other.index && file == other.file && entries.count == other.entries.count &&
        zip(entries,other.entries).allSatisfy { $0.matches($1) }
    }
  }

  /// The text of another open document. A tab, a second editor or an unfinished
  /// read could hide that it fits the same words, so none of them counts as read.
  private static func editor(in window: AXUIElement, owner: pid_t) -> AXUIElement? {
    let editor = LivePageTracker.document(window,isWebArea:{ node -> Bool? in
      guard pid(node) == owner, let role = string(node,kAXRoleAttribute), role != "AXTabGroup" else { return nil }
      return role == "AXTextArea"
    },children:{ node -> [AXUIElement]? in
      var raw: CFTypeRef?
      switch AXUIElementCopyAttributeValue(node,kAXChildrenAttribute as CFString,&raw) {
      case .success: return raw as? [AXUIElement]
      case .attributeUnsupported, .noValue: return []
      default: return nil
      }
    })
    return editor.unique ? editor.first : nil
  }

  private static func address(of window: AXUIElement) -> URL? {
    guard let document = attr(window,kAXDocumentAttribute) else { return nil }
    return (document as? URL) ?? (document as? String).flatMap(URL.init(string:))
  }

  /// Fail on a hidden, unreadable, additional or duplicate document. Look
  /// up a file identity only for the unique matching local URL.
  static func inventory(_ name: LiveDocumentName, front: WindowTarget) -> Inventory? {
    let owner = front.app.processIdentifier, root = AXUIElementCreateApplication(owner)
    guard front.app.isActive, !front.app.isTerminated, front.app.launchDate == front.launch,
      NSWorkspace.shared.frontmostApplication?.processIdentifier == owner,
      same(element(root,kAXFocusedWindowAttribute),front.window),
      let windows = attr(root,kAXWindowsAttribute) as? [AXUIElement], (1...12).contains(windows.count) else { return nil }
    var count = 0
    guard AXUIElementGetAttributeValueCount(root,kAXWindowsAttribute as CFString,&count) == .success,
      count == windows.count, name.windowCount == nil || name.windowCount == count else { return nil }
    let rows = LiveHelperBackend.windowRows()
    let visible = rows.filter { $0.pid == owner && LiveTargetChoice.visible($0) && LiveTargetChoice.roomy($0) }
    guard visible.count == count, LiveTargetChoice.preserved(rows:rows,ownPID:getpid(),pid:owner,windowID:front.windowID,
      bundle:{ NSRunningApplication(processIdentifier:$0)?.bundleIdentifier },usable:{ _ in true }) != nil
    else { return nil }
    var entries = [Entry]()
    for window in windows {
      guard pid(window) == owner, let id = windowNumber(window),
        !entries.contains(where:{ $0.id == id || CFEqual($0.window,window) }),
        let row = visible.first(where:{ $0.windowID == id }), let frame = rect(window), row.frame == frame,
        string(window,kAXRoleAttribute) == kAXWindowRole, string(window,kAXSubroleAttribute) == "AXStandardWindow",
        attr(window,kAXMainAttribute) as? Bool == (id == front.windowID),
        attr(window,kAXModalAttribute) as? Bool == false, attr(window,kAXMinimizedAttribute) as? Bool == false,
        let url = address(of:window)
      else { return nil }
      entries.append(Entry(id:id,window:window,frame:frame,url:url))
    }
    entries.sort { $0.id < $1.id }
    guard let place = entries.firstIndex(where: { $0.id == front.windowID && CFEqual($0.window,front.window) && $0.frame == front.frame }),
      let index = unique(name,files:entries.map { $0.url },count:count,front:place,text:{
        entries[$0].editor = editor(in:entries[$0].window,owner:owner)
        return entries[$0].editor.flatMap { string($0,kAXValueAttribute) }
      }),
      let file = file(entries[index].url),
      let after = attr(root,kAXWindowsAttribute) as? [AXUIElement], windows.count == after.count,
      zip(windows,after).allSatisfy({ CFEqual($0,$1) }),
      !front.app.isTerminated, front.app.isActive, same(element(root,kAXFocusedWindowAttribute),front.window)
    else { return nil }
    return Inventory(entries:entries,file:file,index:index)
  }

  struct Proof {
    let name: LiveDocumentName
    let inventory: Inventory
    let destination: WindowTarget
    let field: AXUIElement
    let original: ApexDriver.State
    let epoch: UInt64
    let responder: AXUIElement
    let source: CGWindowID

    func stillPresent() -> Bool {
      guard let expected = name.windowCount ?? name.heading.map({ _ in inventory.entries.count }) else { return true }
      let root = AXUIElementCreateApplication(destination.app.processIdentifier)
      let entries = inventory.entries
      guard LiveInventoryCount.recheck(expected,owner:root,attribute:kAXWindowsAttribute,
        original:entries.map(\.window),ordered:false) else { return false }
      return LiveDocumentWindow.stillAlone(name,at:inventory.index,count:entries.count,
        address:{ LiveDocumentWindow.address(of:entries[$0].window) },
        text:{ entries[$0].editor.flatMap { string($0,kAXValueAttribute) } })
    }

    func matches(_ other: Proof, raised: Bool) -> Bool {
      name == other.name && inventory.matches(other.inventory) &&
        !destination.app.isTerminated && destination.app.processIdentifier == other.destination.app.processIdentifier &&
        destination.launch == other.destination.launch &&
        destination.title.utf16.elementsEqual(other.destination.title.utf16) && CFEqual(field,other.field) &&
        original.matches(other.original.value,other.original.selection) && epoch == other.epoch &&
        (raised ? other.source == destination.windowID && CFEqual(field,other.responder)
                : source == other.source && CFEqual(responder,other.responder))
    }
  }

  /// Prove only the selected document's editor. Its window may be behind
  /// another window of this same application. Nothing is raised here.
  static func proof(_ name: LiveDocumentName, front: WindowTarget, epoch: UInt64, projector: LiveProjector) -> Proof? {
    let owner = front.app.processIdentifier
    let root = AXUIElementCreateApplication(owner)
    guard let before = inventory(name,front:front),
      let responder = element(root,kAXFocusedUIElementAttribute), pid(responder) == owner,
      same(element(responder,kAXWindowAttribute),front.window),
      string(responder,kAXRoleAttribute) == "AXTextArea" else { return nil }
    let entry = before.selected
    let focused = front.windowID == entry.id
    guard let title = string(entry.window,kAXTitleAttribute),
      focused || actions(entry.window).contains(kAXRaiseAction) else { return nil }
    let read = projector.read(window:entry.window,windowID:entry.id,frame:entry.frame,
      budget:0.32,checkImage:true,forEdit:true)
    let fields = read.nodes.filter { ActionCheck.textRoles.contains($0.role) }
    guard read.imageSafe, read.ax.frame == entry.frame, let tree = read.editTree,
      !tree.contains(where:{ ["AXSheet","AXPopover","AXMenu","AXWebArea","AXList","AXTable","AXOutline","AXTabGroup"].contains($0.role) }),
      fields.count == 1, let node = fields.first, node.role == "AXTextArea",
      tree.filter({ ActionCheck.textRoles.contains($0.role) }).count == 1,
      let value = node.value, value.utf16.count <= 8192,
      node.focused == focused, CFEqual(node.handle,responder) == focused else { return nil }
    let field = node.handle
    let state = LiveHelperBackend.liveRead(field)
    guard state.readable, !state.secure, state.rawRole == "AXTextArea",
      pid(field) == owner, same(element(field,kAXWindowAttribute),entry.window),
      LiveEditDocument.read(field,window:entry.window,operation:"document") == before.file.address,
      let snapshot = LiveFocusedEdit.snapshot(field), snapshot.focused == focused, snapshot.state.selection.length == 0,
      snapshot.state.value.utf16.elementsEqual(value.utf16), string(field,kAXSelectedTextAttribute) == "",
      LiveFocusedEdit.validSelection(snapshot.state.selection,in:value),
      let after = inventory(name,front:front), before.matches(after),
      same(element(root,kAXFocusedUIElementAttribute),responder) else { return nil }
    let destination = WindowTarget(app:front.app,launch:front.launch,window:entry.window,
      windowID:entry.id,frame:entry.frame,title:title)
    return Proof(name:name,inventory:before,destination:destination,field:field,original:snapshot.state,
      epoch:epoch,responder:responder,source:front.windowID)
  }
}
#endif
