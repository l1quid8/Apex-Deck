import XCTest
@testable import SpikeCore

final class LiveObservationTests: XCTestCase {
  let frame = CGRect(x: 0, y: 0, width: 200, height: 100)
  func geo() throws -> LiveGeometry { try LiveGeometry(windowFrame: frame, scale: 1, imageSize: IntSize(200, 100), generation: 1) }
  func node(_ role: String, _ label: String, at x: CGFloat = 10, value: String? = nil, subrole: String = "", handle: Int = 0) -> LiveNode<Int> {
    LiveNode(role: role, subrole: subrole, label: label, value: value, frame: CGRect(x: x, y: 10, width: 40, height: 20),
             actions: ["AXPress", "AXWeird"], handle: handle)
  }

  func testEncodesExactKeysWithExplicitNulls() throws {
    let (obs, _) = LiveObservationBuilder.build(view: 21, scene: 4, app: "Calculator", windowTitle: "Calculator",
      geometry: try geo(), nodes: [node("AXButton", "7")], image: nil)
    let enc = JSONEncoder(); enc.outputFormatting = [.sortedKeys]
    let json = String(data: try enc.encode(obs), encoding: .utf8)!
    XCTAssertEqual(json, #"{"app":"Calculator","elements":[{"actions":["press"],"enabled":true,"frame":[10,10,40,20],"label":"7","ref":"e1","role":"AXButton","value":null}],"image":null,"image_size":[200,100],"scene":4,"view":21,"window_title":"Calculator","withheld":null}"#)
  }

  /// Primitive review of the ab9f59fb candidate: each entry keeps its element exactly as read (whole label and value,
  /// the enabled state as read), while the published element stays cleaned and cut.
  func testEachEntryKeepsItsElementExactlyAsRead() throws {
    let long = String(repeating: "a", count: 130) + "\nend"
    var unknown = node("AXButton", long, handle: 1)
    unknown.enabledRead = nil
    let secure = node("AXTextField", "pw", at: 60, value: "hunter2", subrole: "AXSecureTextField", handle: 2)
    let field = node("AXTextArea", "Note", at: 110, value: long, handle: 3)
    let (obs, table) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(),
      nodes: [unknown, secure, field], image: nil)
    XCTAssertEqual(obs.elements[0].label.count, 120)
    XCTAssertEqual(table["e1"]?.exact, LiveExact(role: "AXButton", subrole: "", label: long, value: nil, enabled: nil,
      title: nil, description: nil))
    XCTAssertEqual(obs.elements[0].enabled, true, "shown as enabled, kept as unread")
    XCTAssertNil(table["e2"]?.exact?.value)
    XCTAssertEqual(table["e3"]?.exact?.value, Array(long.utf16))
    XCTAssertEqual(table["e3"]?.exact?.enabled, true)
  }

  /// What the Host judges a key by: which box has the keyboard, whether typing there only adds, and which rows are picked.
  func testTheKeyboardAndSelectedRowsAreOnTheWireOnlyWhereTheyAre() throws {
    var row = node("AXRow", "Agenda.txt", handle: 1); row.selected = true
    let note = node("AXTextArea", "Note", at: 60, value: "Agenda", handle: 2)
    // It had the keyboard when the read began, and has it no longer.
    var button = node("AXButton", "Done", at: 110, handle: 3); button.focused = true
    // A word read off the picture shares the element under it.
    var word = node("AXStaticText", "Agenda", at: 60, handle: 2)
    word.recognized = LiveRecognized(point: .zero, box: .zero, text: "Agenda", backingRole: "AXTextArea", backingFrame: .zero, backingSignature: "")
    let placed = LiveObservationBuilder.placed([row, note, button, word], focus: 2, caret: .end, lines: true, same: ==)
    let (obs, _) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(), nodes: placed, image: nil)
    let wire = try obs.elements.map { try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode($0)) as? [String: Any]) }
    XCTAssertEqual(wire.map { $0["focused"] as? Bool }, [nil, true, nil, nil])
    XCTAssertEqual(wire.map { $0["caret"] as? String }, [nil, "end", nil, nil])
    XCTAssertEqual(wire.map { $0["lines"] as? Bool }, [nil, true, nil, nil])
    XCTAssertEqual(wire.map { $0["selected"] as? Bool }, [true, nil, nil, nil])
    XCTAssertEqual(try JSONDecoder().decode(LiveObservation.self, from: JSONEncoder().encode(obs)), obs)
    // Nobody's: nothing is said to have it. A password box never says what is in it.
    XCTAssertFalse(LiveObservationBuilder.placed(placed, focus: nil, caret: .end, same: ==).contains { $0.focused || $0.caret != nil })
    let secret = LiveObservationBuilder.placed([node("AXTextField", "pw", subrole: "AXSecureTextField", handle: 4)], focus: 4, caret: .selection, same: ==)
    let (hidden, _) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(), nodes: secret, image: nil)
    XCTAssertEqual(hidden.elements[0].focused, true); XCTAssertNil(hidden.elements[0].caret)
  }

  /// An item that can be opened says so with exactly one more word, for what it is. Its address is kept for the check
  /// before it opens and never leaves the helper.
  func testAnItemThatCanBeOpenedSaysWhatItIs() throws {
    func item(_ address: String?, _ actions: [String]) -> LiveNode<Int> {
      var item = node("AXTextField", "Reports"); item.address = address; item.actions = actions
      return item
    }
    var word = node("AXStaticText", "Reports")
    word.recognized = LiveRecognized(point: .zero, box: .zero, text: "Reports", backingRole: "AXTextField", backingFrame: .zero, backingSignature: "")
    let (obs, table) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(), nodes: [
      item("file:///Users/me/Reports/", ["AXOpen", "AXWeird"]), item("file:///Users/me/plan.pdf", ["AXPress", "AXOpen", "AXShowMenu"]),
      item("file:///Applications/Tool.app/", ["AXOpen"]), item(nil, ["AXOpen"]), item(nil, ["AXPress"]), word], image: nil)
    XCTAssertEqual(obs.elements.map(\.actions),
      [["open_folder"], ["press", "show_menu", "open_document"], ["open"], ["open"], ["press"], ["press"]])
    XCTAssertEqual((1...6).map { table["e\($0)"]?.address }, ["file:///Users/me/Reports/", "file:///Users/me/plan.pdf",
      "file:///Applications/Tool.app/", nil, nil, nil])
    let wire = String(decoding: try JSONEncoder().encode(obs), as: UTF8.self)
    for part in ["file:", "Users", "plan.pdf", "Tool.app"] { XCTAssertFalse(wire.contains(part), part) }
  }

  /// What an item is comes from its address as text and the system's own types. Only a plain folder and something to
  /// read, look at or listen to are named. Whatever could run, install, unpack, mount or join another app is "open".
  func testWhatAnItemOpensAsIsReadFromItsAddress() {
    func check(_ kind: String, _ addresses: [String?]) {
      for address in addresses { XCTAssertEqual(LiveObservationBuilder.opening(address), kind, address ?? "no address") }
    }
    func files(_ names: [String]) -> [String] { names.map { "file:///Users/me/" + $0 } }
    check("open_folder", files(["Reports/", "Q3%20Reports/", "%C3%89t%C3%A9/", ".hidden/", "v1.2/", "photos.jpg/", "backup.zip/", "a.pdf/b/"])
      + ["file:///", "file:///Volumes/Backup/", "file://localhost/Users/me/Reports/", "FILE:///Users/me/Reports/"])
    check("open_document", files(["txt", "rtf", "html", "csv", "json", "xml", "log", "pdf", "png", "jpg", "jpeg", "heic", "gif", "tiff",
      "svg", "mp3", "m4a", "wav", "mov", "mp4", "docx", "xlsx", "pptx", "xls", "ppt", "epub", "webarchive"].map { "plan." + $0 }))
    check("open_document", files(["PLAN.PDF", "Q3%20plan.pdf", "plan.2026.pdf", "tool.command.pdf", "a%23b.pdf", "Tool.app/notes.txt"]))
    // Runs: scripts, source code, programs. ".ts" is a film and a script.
    check("open", files(["sh", "command", "tool", "py", "js", "scpt", "applescript", "swift", "c", "jar", "exe", "app", "ts"].map { "plan." + $0 }))
    // Installs or changes settings, unpacks, mounts.
    check("open", files(["pkg", "mpkg", "mobileconfig", "terminal", "plist", "zip", "gz", "tar", "7z", "dmg", "iso", "DMG"].map { "plan." + $0 }))
    // Joins another app or leads elsewhere.
    check("open", files(["ics", "vcf", "webloc", "url", "inetloc", "fileloc", "m3u", "jnlp"].map { "plan." + $0 }))
    // A folder that is one thing: an app, a bundle, a library, a document kept as a package.
    check("open", files(["Tool.app/", "Tool.APP/", "Tool.framework/", "Tool.bundle/", "Tool.kext/", "Tool.prefPane/", "Tool.pkg/",
      "Tool.workflow/", "Tool.scptd/", "Disk.sparsebundle/", "Photos.photoslibrary/", "plan.rtfd/"]))
    // The last extension is the one that counts, and only a whole one.
    check("open", files(["plan.pdf.command", "plan.pdf.app/", "plan.tar.gz", "plan.pdf%20", "plan.pdf%0A", "plan.command%2F", "plan.", "plan"]))
    check("open", files(["README", ".bashrc", ".pdf", "plan.qzxqzx"]))
    // No address, no file, another machine, or a reference that says nothing about what it is.
    check("open", [nil, "", "plan.pdf", "Reports/", "/Users/me/Reports/", "https://example.com/plan.pdf", "https://example.com/reports/",
      "smb://server/share/", "file://server/share/", "file://server/share/plan.pdf", "file:///.file/id=6571367.4295391",
      "file:///.file/id=6571367.4295391/"])
  }

  func testAllowListAndRefsAreSequential() throws {
    let nodes = [node("AXGroup", "g"), node("AXButton", "a", handle: 1), node("AXWindow", "w"), node("AXLink", "b", handle: 2)]
    let (obs, table) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(), nodes: nodes, image: nil)
    XCTAssertEqual(obs.elements.map(\.ref), ["e1", "e2"])
    XCTAssertEqual(table["e2"]?.handle, 2)
  }

  func testOffscreenNodesDropped() throws {
    let nodes = [node("AXButton", "in"), node("AXButton", "out", at: 500)]
    let (obs, _) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(), nodes: nodes, image: nil)
    XCTAssertEqual(obs.elements.count, 1)
  }

  func testCapsAt400() throws {
    let nodes = (0..<450).map { node("AXButton", "b\($0)", handle: $0) }
    let (obs, table) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(), nodes: nodes, image: nil)
    XCTAssertEqual(obs.elements.count, 400); XCTAssertEqual(obs.elements.last?.ref, "e400"); XCTAssertEqual(table.count, 400)
  }

  func testControlsFromBigAppsAreAllowed() {
    for role in ["AXCheckBox", "AXSwitch", "AXRadioButton", "AXPopUpButton", "AXMenuButton", "AXLink", "AXDisclosureTriangle",
                 "AXMenuItem", "AXSegmentedControl", "AXTabGroup", "AXRow", "AXOutline", "AXTable"] {
      XCTAssertTrue(LiveObservationBuilder.allowedRoles.contains(role), role)
    }
    XCTAssertFalse(LiveObservationBuilder.allowedRoles.contains("AXGroup"))
  }

  /// A synthetic Safari/Settings-like window: a long run of passive text and rows ahead of the controls.
  func testPrioritizeKeepsFocusSheetToolbarAndSidebarControlsWhenOverTheCap() {
    var nodes = (0..<500).map { node("AXStaticText", "t\($0)", handle: $0) }
    nodes += (0..<300).map { LiveNode(role: "AXButton", label: "body\($0)", frame: CGRect(x: 10, y: 10, width: 40, height: 20), handle: 1000 + $0) }
    let tool = LiveNode(role: "AXButton", label: "back", frame: CGRect(x: 10, y: 10, width: 40, height: 20), handle: 2000, zone: .toolbar)
    let side = LiveNode(role: "AXRow", label: "General", frame: CGRect(x: 10, y: 10, width: 40, height: 20), handle: 2001, zone: .sidebar)
    let sw = LiveNode(role: "AXCheckBox", subrole: "AXSwitch", label: "Wi-Fi", frame: CGRect(x: 10, y: 10, width: 40, height: 20), handle: 2002)
    let sheet = LiveNode(role: "AXButton", label: "Allow", frame: CGRect(x: 10, y: 10, width: 40, height: 20), handle: 2003, zone: .sheet)
    let focus = LiveNode(role: "AXTextField", label: "url", frame: CGRect(x: 10, y: 10, width: 40, height: 20), handle: 2004, focused: true)
    let disabled = LiveNode(role: "AXButton", label: "off", enabled: false, frame: CGRect(x: 10, y: 10, width: 40, height: 20), handle: 2005)
    nodes += [tool, side, sw, sheet, focus, disabled]
    let kept = LiveObservationBuilder.prioritize(nodes)
    XCTAssertEqual(kept.count, 400)
    let handles = Set(kept.map(\.handle))
    for h in [2000, 2001, 2002, 2003, 2004, 2005] { XCTAssertTrue(handles.contains(h), "\(h)") }
    // All 300 enabled body buttons beat passive text; text fills the rest.
    XCTAssertEqual(kept.filter { $0.role == "AXButton" && $0.enabled }.count, 300 + 2)
    // Reading order is preserved.
    XCTAssertEqual(kept.map(\.handle), kept.map(\.handle).sorted())
  }

  func testOnlyASidebarItemSaysSoOnTheWire() throws {
    let plain = LiveElement(ref: "e1", role: "AXButton", label: "Dark", enabled: true, frame: [1, 1, 9, 9], value: nil, actions: [])
    var side = plain; side.sidebar = true
    XCTAssertFalse(String(decoding: try JSONEncoder().encode(plain), as: UTF8.self).contains("sidebar"))
    XCTAssertTrue(String(decoding: try JSONEncoder().encode(side), as: UTF8.self).contains("\"sidebar\":true"))
    XCTAssertEqual(try JSONDecoder().decode(LiveElement.self, from: JSONEncoder().encode(side)), side)
  }

  func testPrioritizeUnderTheCapKeepsEverythingAllowedInOrder() {
    let nodes = [node("AXGroup", "g", handle: 0), node("AXSwitch", "s", handle: 1), node("AXTabGroup", "t", handle: 2), node("AXButton", "b", handle: 3)]
    XCTAssertEqual(LiveObservationBuilder.prioritize(nodes).map(\.handle), [1, 2, 3])
  }

  func testSanitizing() {
    XCTAssertEqual(LiveText.clean("a\u{0}b\nc\u{7}d\u{2028}e"), "abcde")
    XCTAssertEqual(LiveText.clean(String(repeating: "x", count: 300)).count, 120)
    XCTAssertEqual(LiveText.clean("  hi  "), "hi")
  }

  func testSecureFieldRedacted() throws {
    let n = node("AXTextField", "Password", value: "hunter2", subrole: "AXSecureTextField")
    let old = node("AXSecureTextField", "Pin", at: 60, value: "1234")
    let (obs, _) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(), nodes: [n, old], image: nil)
    for e in obs.elements { XCTAssertEqual(e.label, "secure field"); XCTAssertNil(e.value); XCTAssertEqual(e.role, "AXTextField") }
    let json = String(data: try JSONEncoder().encode(obs), encoding: .utf8)!
    XCTAssertFalse(json.contains("hunter2")); XCTAssertFalse(json.contains("1234"))
  }

  func testWithheldEmptiesElementsAndImage() throws {
    let (obs, table) = LiveObservationBuilder.build(view: 2, scene: 1, app: "A", windowTitle: "T", geometry: try geo(),
      nodes: [node("AXButton", "x")], image: LiveImage(base64: "AAAA"), withheld: .modalInserted)
    XCTAssertTrue(obs.elements.isEmpty); XCTAssertNil(obs.image); XCTAssertTrue(table.isEmpty)
    XCTAssertEqual(obs.withheld, .modalInserted)
    let json = String(data: try JSONEncoder().encode(obs), encoding: .utf8)!
    XCTAssertTrue(json.contains(#""withheld":"modal_inserted""#))
  }

  func testViewTableLatestOnly() throws {
    var t = ViewTable<Int>()
    let e = LiveEntry(handle: 9, role: "AXButton", frame: frame)
    XCTAssertThrowsError(try t.resolve(ref: "e1", view: 0))
    try t.install(view: 5, geometry: nil, entries: ["e1": e])
    XCTAssertEqual(try t.resolve(ref: "e1", view: 5).handle, 9)
    XCTAssertThrowsError(try t.resolve(ref: "e1", view: 4)) { XCTAssertEqual(($0 as? Refusal)?.code, "stale") }
    XCTAssertThrowsError(try t.resolve(ref: "e2", view: 5)) { XCTAssertEqual(($0 as? Refusal)?.code, "unknown_ref") }
    XCTAssertThrowsError(try t.install(view: 5, geometry: nil, entries: [:]))
    try t.install(view: 6, geometry: nil, entries: [:])
    XCTAssertThrowsError(try t.resolve(ref: "e1", view: 5))
    XCTAssertThrowsError(try t.resolve(ref: "e1", view: 6))
  }

  /// Primitive review of 6359e2bc: a list records the scroll area it sits in as the view read it, carried down from
  /// the window, so a scroll binds that one and never the one it sits in later.
  func testAListRecordsTheScrollAreaTheViewReadItIn() throws {
    func exact(_ title: String, role: String = "AXScrollArea") -> LiveExact {
      LiveExact(role: role, subrole: "", label: title, value: nil, enabled: true, title: title, description: nil)
    }
    // Window -> group -> area 9 "Conversation A" -> group -> list.
    var seen = LiveArea<Int>.outside
    seen = seen.below(role: "AXWindow", handle: 1, read: { XCTFail("only an area is read"); return nil })
    seen = seen.below(role: "AXGroup", handle: 2, read: { nil })
    guard case .outside = seen else { return XCTFail("no area yet") }
    seen = seen.below(role: "AXScrollArea", handle: 9, read: { exact("Conversation A") })
    seen = seen.below(role: "AXGroup", handle: 4, read: { nil })
    guard case .area(9, let a) = seen else { return XCTFail("area 9") }
    XCTAssertEqual(a, exact("Conversation A"))
    // A nearer area replaces it; an unreadable role, or an area that doesn't read, makes it unknown.
    guard case .area(10, _) = seen.below(role: "AXScrollArea", handle: 10, read: { exact("Inner") }) else { return XCTFail() }
    guard case .unknown = seen.below(role: "", handle: 5, read: { nil }) else { return XCTFail() }
    guard case .unknown = seen.below(role: nil, handle: 5, read: { nil }) else { return XCTFail() }
    guard case .unknown = seen.below(role: "AXScrollArea", handle: 10, read: { nil }) else { return XCTFail() }
    guard case .unknown = seen.below(role: "AXScrollArea", handle: 10, read: { exact("x", role: "") }) else { return XCTFail() }
    // Unknown stays unknown below anything but a readable area.
    guard case .unknown = LiveArea<Int>.unknown.below(role: "AXGroup", handle: 6, read: { nil }) else { return XCTFail() }
    guard case .area(11, _) = LiveArea<Int>.unknown.below(role: "AXScrollArea", handle: 11, read: { exact("B") })
    else { return XCTFail() }

    // The entry keeps it; a line of text read off the frame keeps none.
    var list = LiveNode(role: "AXList", label: "Messages", frame: frame, handle: 3)
    list.area = .area(9, exact("Conversation A"))
    var word = LiveNode(role: "AXStaticText", label: "hello", frame: frame, handle: 3)
    word.recognized = LiveRecognized(point: CGPoint(x: frame.midX, y: frame.midY), box: frame, text: "hello",
      backingRole: "AXList", backingFrame: frame, backingSignature: "")
    let (_, table) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(),
      nodes: [list, word], image: nil)
    guard case .area(9, _)? = table["e1"]?.area else { return XCTFail("the list's area") }
    XCTAssertNil(table["e2"]?.area)
    XCTAssertEqual(LiveArea<Int>.recorded, ["AXList", "AXTable", "AXOutline"])
  }

  func testImageEncodedAndNeverNullWhenGiven() throws {
    let (obs, _) = LiveObservationBuilder.build(view: 1, scene: 1, app: "A", windowTitle: "T", geometry: try geo(), nodes: [LiveNode<Int>](), image: LiveImage(base64: "QQ=="))
    let json = String(data: try JSONEncoder().encode(obs), encoding: .utf8)!
    XCTAssertTrue(json.contains(#""image":{"#) && json.contains(#""format":"jpeg""#))
  }
}
