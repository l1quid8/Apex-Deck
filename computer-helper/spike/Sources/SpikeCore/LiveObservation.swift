import CoreGraphics
import Foundation
import UniformTypeIdentifiers

/// §3.2 model-visible projection. Keys are frozen; nil optionals encode as explicit `null`.
public enum LiveWithheld: String, Codable, Equatable {
  case modalInserted = "modal_inserted"
  case captureUnavailable = "capture_unavailable"
  case targetGone = "target_gone"
  case occluded
  case incoherent
}

public struct LiveElement: Codable, Equatable {
  public let ref: String, role: String, label: String, enabled: Bool
  public let frame: [Int]
  public let value: String?
  public let actions: [String]
  /// In the window's own sidebar (`LiveNode.sidebar`). On the wire only when true.
  public var sidebar: Bool? = nil
  /// The keyboard is in it. On the wire only when true.
  public var focused: Bool? = nil
  /// A row, or a file's icon, that is selected in its list. On the wire only when true.
  public var selected: Bool? = nil
  /// Where the cursor is in the box that has the keyboard, when that could be read.
  public var caret: LiveCaret? = nil
  /// That box takes a line break as text, so none needs a Return. On the wire only when true.
  public var lines: Bool? = nil
  enum CodingKeys: String, CodingKey {
    case ref, role, label, enabled, frame, value, actions, sidebar, focused, selected, caret, lines
  }
  public func encode(to encoder: Encoder) throws {
    var c = encoder.container(keyedBy: CodingKeys.self)
    try c.encode(ref, forKey: .ref); try c.encode(role, forKey: .role)
    try c.encode(label, forKey: .label); try c.encode(enabled, forKey: .enabled)
    try c.encode(frame, forKey: .frame)
    if let value { try c.encode(value, forKey: .value) } else { try c.encodeNil(forKey: .value) }
    try c.encode(actions, forKey: .actions)
    if sidebar == true { try c.encode(true, forKey: .sidebar) }
    if focused == true { try c.encode(true, forKey: .focused) }
    if selected == true { try c.encode(true, forKey: .selected) }
    try c.encodeIfPresent(caret, forKey: .caret)
    if lines == true { try c.encode(true, forKey: .lines) }
  }
}

/// Where the cursor is in a box, and so what typing does there.
public enum LiveCaret: String, Codable, Equatable, Sendable {
  /// Nothing is selected: typing only adds, before, inside or after the text. An empty box is at its end.
  case start, middle, end
  /// Part of the text, or all of it, is selected: typing replaces that.
  case selection, all

  /// `at`: where the selection starts and how long it is. `count`: how much text there is. `places`: how many stretches
  /// are selected, an empty one being a cursor; typing goes into each.
  public init?(at: [Int], count: Int, places: Int?) {
    guard at.count == 2, at[0] >= 0, at[1] >= 0, at[0] <= count, at[1] <= count - at[0] else { return nil }
    if places ?? 1 > 1 { self = .selection }
    else if at[1] > 0 { self = at[1] == count ? .all : .selection }
    else { self = at[0] == count ? .end : at[0] == 0 ? .start : .middle }
  }
}

public struct LiveImage: Codable, Equatable {
  public let format: String
  public let base64: String
  public init(format: String = "jpeg", base64: String) { self.format = format; self.base64 = base64 }
}

public struct LiveObservation: Codable, Equatable {
  public let view: UInt64, scene: UInt64
  public let app: String, windowTitle: String
  public let imageSize: [Int]
  public let elements: [LiveElement]
  public let image: LiveImage?
  public let withheld: LiveWithheld?
  enum CodingKeys: String, CodingKey {
    case view, scene, app, windowTitle = "window_title", imageSize = "image_size", elements, image, withheld
  }
  public func encode(to encoder: Encoder) throws {
    var c = encoder.container(keyedBy: CodingKeys.self)
    try c.encode(view, forKey: .view); try c.encode(scene, forKey: .scene)
    try c.encode(app, forKey: .app); try c.encode(windowTitle, forKey: .windowTitle)
    try c.encode(imageSize, forKey: .imageSize); try c.encode(elements, forKey: .elements)
    if let image { try c.encode(image, forKey: .image) } else { try c.encodeNil(forKey: .image) }
    if let withheld { try c.encode(withheld, forKey: .withheld) } else { try c.encodeNil(forKey: .withheld) }
  }
}

public enum LiveText {
  /// Untrusted UI text: control characters and line breaks stripped, trimmed, ≤ `limit` characters.
  public static func clean(_ s: String, limit: Int = 120) -> String {
    let kept = String(String.UnicodeScalarView(s.unicodeScalars.filter {
      switch $0.properties.generalCategory {
      case .control, .lineSeparator, .paragraphSeparator: return false
      default: return true
      }
    }))
    return String(kept.trimmingCharacters(in: .whitespaces).prefix(limit))
  }
}

/// One element exactly as read at one moment: raw role and subrole, the label (title, else description) and value
/// whole (never cleaned, cut or published; no value for a secure field or one that couldn't be read), and the enabled
/// state as read (nil when it couldn't be read, never assumed true). Every check right before input compares the
/// element against this, not the signature (primitive review of the ab9f59fb candidate: a label or draft that changed
/// past the signature's first 120 characters, or only in a line break, and an enabled state that stopped reading,
/// still passed).
public struct LiveExact: Equatable {
  public let role: String
  public let subrole: String
  public let label: [UInt16]
  /// The title and the description each whole, as read (nil when unreadable): the label shows only one of them, and a
  /// field titled "Message" whose description went from "To Amber" to "To Blue" kept its label (primitive review of the
  /// 011479e5 candidate: the Return still went).
  public let title: [UInt16]?
  public let description: [UInt16]?
  public let value: [UInt16]?
  public let enabled: Bool?
  public init(role: String, subrole: String, label: String, value: String?, enabled: Bool?, title: String?,
              description: String?) {
    let secure = role == "AXSecureTextField" || subrole == "AXSecureTextField"
    self.role = role; self.subrole = subrole; self.label = Array(label.utf16)
    self.title = title.map { Array($0.utf16) }; self.description = description.map { Array($0.utf16) }
    self.value = secure ? nil : value.map { Array($0.utf16) }; self.enabled = enabled
  }

  /// The same element, apart from its value: role, subrole, label, title, description and enabled state, each as read
  /// both times.
  public func sameKind(_ other: LiveExact) -> Bool {
    role == other.role && subrole == other.subrole && label == other.label && title == other.title
      && description == other.description && enabled == other.enabled
  }

  /// A later read may act on it: its role reads, it isn't disabled, and an enabled state read before still reads
  /// (losing evidence is never permission).
  public static func enabledHolds(_ before: Bool?, _ now: Bool?) -> Bool {
    now != false && (before == nil || now != nil)
  }
}

/// The scroll area a named list, table or outline sat in when the view read it, found on the way down from the window
/// (primitive review of 6359e2bc: the list "Messages" moved from area "Conversation A" to "Conversation B" between the
/// look and the scroll, and the scroll bound B, the area it found then, so all three wheel events reached B and B's
/// bar verified them). Helper-local, never on the wire, and kept whether or not the area itself was projected.
public enum LiveArea<H> {
  /// No scroll area above it: every element on the way down from the window read its role, and none was one.
  case outside
  /// The nearest scroll area above it, exactly as it read then.
  case area(H, LiveExact)
  /// A role on the way down, or the area itself, didn't read: nothing may scroll the list.
  case unknown

  /// What the children of an element see, when the element itself sees `self`: a scroll area (read whole by `read`)
  /// becomes the nearest one, an element whose role didn't read makes it unknown, anything else passes it on.
  public func below(role: String?, handle: H, read: () -> LiveExact?) -> LiveArea<H> {
    guard let role, !role.isEmpty else { return .unknown }
    guard role == "AXScrollArea" else { return self }
    guard let exact = read(), !exact.role.isEmpty else { return .unknown }
    return .area(handle, exact)
  }

  /// Roles that record the area they sit in: the named containers that can be scrolled without being the scroll area.
  public static var recorded: Set<String> { ["AXList", "AXTable", "AXOutline"] }
}

/// One AX node as the projector read it. `frame` is global points.
/// Where in the window a node sits. Decides which nodes survive when the window has more than
/// `maxElements` of them.
public enum LiveZone: Int, Sendable { case body, toolbar, sidebar, sheet }

public struct LiveNode<H> {
  public var zone: LiveZone = .body
  /// The app's focused UI element.
  public var focused = false
  public var role: String, subrole: String, label: String
  public var value: String?
  public var enabled: Bool
  /// The enabled state exactly as read: nil when it couldn't be (`enabled` then shows true).
  public var enabledRead: Bool?
  /// The title and the description each exactly as read, nil when unreadable (`LiveExact.title`, `.description`).
  public var titleRead: String?
  public var descriptionRead: String?
  public var frame: CGRect?
  public var actions: [String]
  public var handle: H
  /// Set for a line of text read off the frame (`handle` is then the element under it). Never on the wire.
  public var recognized: LiveRecognized?
  /// For a list, table or outline: the scroll area it sat in when read (`LiveArea`). nil otherwise.
  public var area: LiveArea<H>?
  /// In the list down the left edge of the window, before its first divider: picking there changes what is shown.
  public var sidebar = false
  /// Selected in its list (rows and icons only).
  public var selected = false
  /// For an item that can be opened: the address of what it opens, as the app gave it. Never on the wire.
  public var address: String?
  /// Set by `LiveObservationBuilder.placed`, for the box that has the keyboard.
  public var caret: LiveCaret?
  public var lines = false
  public init(role: String, subrole: String = "", label: String, value: String? = nil, enabled: Bool = true,
              frame: CGRect?, actions: [String] = [], handle: H, zone: LiveZone = .body, focused: Bool = false) {
    self.zone = zone; self.focused = focused
    self.role = role; self.subrole = subrole; self.label = label; self.value = value
    self.enabled = enabled; self.enabledRead = enabled; self.frame = frame; self.actions = actions; self.handle = handle
  }
}

/// What a ref resolves to: the native element, plus what was true when it was projected, so
/// pre-dispatch revalidation can tell "same element, same place" from "something else now".
public struct LiveEntry<H> {
  public let handle: H
  public let role: String
  public let frame: CGRect
  /// What the person was shown about this element (label, value, enabled), compared again right
  /// before an effect: the same node whose meaning changed under an open cue must not be acted on.
  public let signature: String
  /// A line of text read off the frame: `handle`, `role`, `frame` and `signature` are its backing element's.
  public let recognized: LiveRecognized?
  /// The element's whole value as it read when projected, UTF-16 unit by unit: never cleaned, cut or published, and
  /// nil when it couldn't be read or the element is secure. A draft that changed past what the signature keeps (its
  /// first 120 characters, line breaks dropped) still differs here (primitive review of the 0a262acf candidate).
  public let value: [UInt16]?
  /// The element exactly as projected (for a word or pixel, its backing element's): what every check before input
  /// compares. nil only for an entry built without a read, which no check accepts.
  public let exact: LiveExact?
  /// For a list, table or outline: the scroll area it sat in when the view read it (`LiveArea`). nil for anything
  /// else, and for a line of text read off the frame; a named scroll of a container with none never goes.
  public let area: LiveArea<H>?
  /// `LiveNode.address`: the same item may only be opened while it still leads there.
  public var address: String?
  public init(handle: H, role: String, frame: CGRect, signature: String = "", recognized: LiveRecognized? = nil,
              value: [UInt16]? = nil, exact: LiveExact? = nil, area: LiveArea<H>? = nil) {
    self.handle = handle; self.role = role; self.frame = frame; self.signature = signature; self.recognized = recognized
    self.value = value; self.exact = exact; self.area = area
  }

  /// Secure fields contribute no value. Text is cleaned exactly as the projection cleans it.
  public static func signature(label: String, value: String?, enabled: Bool, secure: Bool) -> String {
    let shown = secure ? "secure field" : LiveText.clean(label)
    let content = secure ? "" : (value.map { LiveText.clean($0) } ?? "")
    return [shown, content, enabled ? "1" : "0"].joined(separator: "\u{1F}")
  }
}

/// Native state for the latest view only; any other view number is `stale`.
public struct ViewTable<H> {
  public private(set) var view: UInt64 = 0
  public private(set) var geometry: LiveGeometry?
  private var entries: [String: LiveEntry<H>] = [:]
  public init() {}
  public var count: Int { entries.count }

  /// Installs a newer view, dropping the old one. Equal/older numbers are refused so a late
  /// result can never replace newer state.
  public mutating func install(view: UInt64, geometry: LiveGeometry?, entries: [String: LiveEntry<H>]) throws {
    guard view > self.view else { throw Refusal("stale") }
    self.view = view; self.geometry = geometry; self.entries = entries
  }
  public mutating func clear() { entries = [:]; geometry = nil }
  public func resolve(ref: String, view: UInt64) throws -> LiveEntry<H> {
    guard view == self.view, self.view != 0 else { throw Refusal("stale") }
    guard let e = entries[ref] else { throw Refusal("unknown_ref") }
    return e
  }
}

public enum LiveObservationBuilder {
  public static let maxElements = 400
  /// Roles a person or the model can act on. Switches are checkboxes (subrole AXSwitch) or `AXSwitch`
  /// depending on the macOS version; segmented controls expose their segments as radio buttons.
  public static let actionableRoles: Set<String> = [
    "AXButton", "AXCheckBox", "AXSwitch", "AXRadioButton", "AXPopUpButton", "AXMenuButton", "AXTextField",
    "AXTextArea", "AXSearchField", "AXComboBox", "AXSlider", "AXIncrementor", "AXStepper", "AXLink",
    "AXDisclosureTriangle", "AXMenuItem", "AXSegmentedControl", "AXColorWell", "AXDateField", "AXTimeField",
    "AXTab",
  ]
  public static let allowedRoles: Set<String> = actionableRoles.union([
    "AXRow", "AXCell", "AXStaticText", "AXTabGroup", "AXScrollArea", "AXList", "AXTable",
    "AXOutline", "AXImage", "AXHeading", "AXMenu",
  ])

  /// Lower is kept first: the focused element and anything in a sheet or popover, then enabled
  /// toolbar and sidebar controls, then other enabled controls, then disabled ones, then passive
  /// text and containers.
  static func rank<H>(_ n: LiveNode<H>) -> Int {
    let role = n.role == "AXSecureTextField" ? "AXTextField" : n.role
    let actionable = actionableRoles.contains(role)
    if n.focused { return 0 }
    if n.zone == .sheet { return actionable ? 0 : 3 }
    if actionable { return !n.enabled ? 4 : (n.zone == .toolbar || n.zone == .sidebar ? 1 : 2) }
    if role == "AXRow" || role == "AXTabGroup" { return n.zone == .sidebar ? 1 : 3 }
    return 5
  }

  /// At most `limit` of the allowed nodes, chosen by `rank` then reading order, and returned in
  /// reading order so refs still run top to bottom.
  public static func prioritize<H>(_ nodes: [LiveNode<H>], limit: Int = maxElements) -> [LiveNode<H>] {
    let kept = nodes.enumerated().filter { allowedRoles.contains($0.element.role == "AXSecureTextField" ? "AXTextField" : $0.element.role) }
    if kept.count <= limit { return kept.map(\.element) }
    return kept.sorted { (rank($0.element), $0.offset) < (rank($1.element), $1.offset) }
      .prefix(limit).sorted { $0.offset < $1.offset }.map(\.element)
  }
  static let actionNames: [String: String] = [
    "AXPress": "press", "AXIncrement": "increment", "AXDecrement": "decrement",
    "AXShowMenu": "show_menu", "AXPick": "pick", "AXConfirm": "confirm", "AXCancel": "cancel",
  ]

  /// What opening an item would open, told from its address as text and the system's own types: a folder, or a document
  /// to read, look at or listen to. Anything unknown, and anything that could run, install, unpack, mount or join another
  /// app, is only "open". Never asks the disk, which could put a permission question in front of the person.
  public static func opening(_ address: String?) -> String {
    guard let url = address.flatMap({ URLComponents(string: $0) }), url.scheme?.lowercased() == "file",
      ["", "localhost"].contains(url.host ?? ""), !url.path.hasPrefix("/.file/") else { return "open" }
    let ext = (url.path as NSString).pathExtension
    // Every type with that extension counts: ".ts" is a film and also a script.
    let types = UTType.types(tag: ext, tagClass: .filenameExtension, conformingTo: nil)
    func any(_ kinds: [UTType]) -> Bool { types.contains { type in kinds.contains { type.conforms(to: $0) } } }
    if url.percentEncodedPath.hasSuffix("/") { return any([.package, .bundle]) ? "open" : "open_folder" }
    guard let type = UTType(filenameExtension: ext),
      !any([.sourceCode, .executable, .archive, .calendarEvent, .toDoItem, .contact, .internetLocation, .internetShortcut,
        .resolvable, .playlist]),
      [.text, .pdf, .image, .audiovisualContent, .spreadsheet, .presentation, .compositeContent].contains(where: { type.conforms(to: $0) }),
      // An app's own kind of text, such as a configuration profile, tells that app what to do.
      !type.conforms(to: .text) || type.isPublic || type.conforms(to: .plainText) else { return "open" }
    return "open_document"
  }

  /// `nodes` with the keyboard where it is now: what a key sent on this look is held to, never where it was when the read
  /// began. `caret` and `lines` are read from `focus` itself. Words read off the picture share the element under them and
  /// never count.
  public static func placed<H>(_ nodes: [LiveNode<H>], focus: H?, caret: LiveCaret?, lines: Bool = false, same: (H, H) -> Bool)
    -> [LiveNode<H>] {
    nodes.map { node in
      var node = node
      node.focused = node.recognized == nil && focus.map { same($0, node.handle) } ?? false
      node.caret = node.focused ? caret : nil
      node.lines = node.focused && lines
      return node
    }
  }

  /// `nodes` arrive depth-first. Elements are kept only if allow-listed and visible in the image.
  public static func build<H>(view: UInt64, scene: UInt64, app: String, windowTitle: String,
                              geometry: LiveGeometry, nodes: [LiveNode<H>], image: LiveImage?,
                              withheld: LiveWithheld? = nil) -> (LiveObservation, [String: LiveEntry<H>]) {
    let size = [geometry.imageSize.width, geometry.imageSize.height]
    let app = LiveText.clean(app), title = LiveText.clean(windowTitle)
    if let withheld {
      return (LiveObservation(view: view, scene: scene, app: app, windowTitle: title, imageSize: size,
                              elements: [], image: nil, withheld: withheld), [:])
    }
    var out: [LiveElement] = []
    var table: [String: LiveEntry<H>] = [:]
    for n in nodes {
      if out.count >= maxElements { break }
      let secure = n.subrole == "AXSecureTextField" || n.role == "AXSecureTextField"
      let role = n.role == "AXSecureTextField" ? "AXTextField" : n.role
      guard allowedRoles.contains(role), let f = n.frame,
        let r = try? geometry.imageRect(f, currentGeneration: geometry.generation) else { continue }
      let ref = "e\(out.count + 1)"
      let actions = n.actions.compactMap { actionNames[$0] } + (n.actions.contains("AXOpen") ? [opening(n.address)] : [])
      out.append(LiveElement(ref: ref, role: role, label: secure ? "secure field" : LiveText.clean(n.label),
                             enabled: n.enabled, frame: [r.x, r.y, r.w, r.h],
                             value: secure ? nil : n.value.map { LiveText.clean($0) }, actions: actions,
                             sidebar: n.sidebar ? true : nil, focused: n.focused ? true : nil, selected: n.selected ? true : nil,
                             caret: n.focused && !secure ? n.caret : nil, lines: n.focused && !secure && n.lines ? true : nil))
      table[ref] = n.recognized.map {
        LiveEntry(handle: n.handle, role: $0.backingRole, frame: $0.backingFrame, signature: $0.backingSignature, recognized: $0,
                  exact: $0.backingExact)
      } ?? LiveEntry(handle: n.handle, role: role, frame: f,
                     signature: LiveEntry<H>.signature(label: n.label, value: n.value, enabled: n.enabled, secure: secure),
                     value: secure ? nil : n.value.map { Array($0.utf16) },
                     exact: LiveExact(role: n.role, subrole: n.subrole, label: n.label, value: n.value, enabled: n.enabledRead,
                                       title: n.titleRead, description: n.descriptionRead),
                     area: n.area)
      table[ref]?.address = n.address
    }
    return (LiveObservation(view: view, scene: scene, app: app, windowTitle: title, imageSize: size,
                            elements: out, image: image, withheld: nil), table)
  }
}
