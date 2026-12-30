import XCTest
@testable import SpikeCore

/// Words read off the bound window's frame become clickable items (docs/apexdriver/visible-text-targets.md).
final class LiveTextTargetsTests: XCTestCase {
  let win = CGRect(x: 100, y: 50, width: 800, height: 600)

  func line(_ text: String, x: CGFloat = 200, y: CGFloat = 200, w: CGFloat = 200, h: CGFloat = 20) -> LiveTextLine {
    LiveTextLine(text: text, box: CGRect(x: x, y: y, width: w, height: h))
  }
  func node(_ role: String, _ label: String, _ frame: CGRect, value: String? = nil, subrole: String = "") -> LiveNode<Int> {
    LiveNode(role: role, subrole: subrole, label: label, value: value, frame: frame, handle: 0)
  }

  // MARK: mapping

  func testVisionBoxesBecomeGlobalTopLeftPoints() {
    // Vision: normalized, origin bottom-left. The top-left quarter of the window:
    let box = LiveTextMerge.globalBox(CGRect(x: 0, y: 0.5, width: 0.5, height: 0.5), windowFrame: win)
    XCTAssertEqual(box, CGRect(x: 100, y: 50, width: 400, height: 300))
    let bottomRight = LiveTextMerge.globalBox(CGRect(x: 0.75, y: 0, width: 0.25, height: 0.1), windowFrame: win)
    XCTAssertEqual(bottomRight.minX, 700, accuracy: 1e-9)
    XCTAssertEqual(bottomRight.maxY, 650, accuracy: 1e-9)
    XCTAssertEqual(bottomRight.height, 60, accuracy: 1e-9)
  }

  // MARK: which lines are published

  func testKeepsTextTheAccessibilityTreeLeavesOutInReadingOrder() {
    let lines = [line("Second row", x: 150, y: 300), line("First row right", x: 500, y: 200), line("First row left", x: 150, y: 203)]
    let kept = LiveTextMerge.select(lines, nodes: [LiveNode<Int>](), windowFrame: win, exempt: [], room: 400)
    XCTAssertEqual(kept.map(\.text), ["First row left", "First row right", "Second row"])
  }

  func testDropsWhatAnAccessibilityItemAlreadyShows() {
    let title = CGRect(x: 190, y: 190, width: 400, height: 40)
    let nodes = [node("AXLink", "Miles Davis - Kind of Blue (Full Album)", title)]
    let lines = [line("Miles Davis - Kind of Blue", x: 200, y: 200), line("(Full Album)", x: 420, y: 200, w: 100),
      line("Kind of Blue — 2 hours ago", x: 200, y: 400)]
    XCTAssertEqual(LiveTextMerge.select(lines, nodes: nodes, windowFrame: win, exempt: [], room: 400).map(\.text),
      ["Kind of Blue — 2 hours ago"], "covered only where the item's frame holds the line's centre")
    // A merged line ("File Edit View") whose centre sits on the "Edit" menu item is covered by it.
    let menu = [node("AXMenuBarItem", "File", CGRect(x: 100, y: 50, width: 40, height: 20)),
      node("AXButton", "Edit", CGRect(x: 140, y: 50, width: 40, height: 20))]
    XCTAssertTrue(LiveTextMerge.select([line("File Edit", x: 110, y: 52, w: 60, h: 16)], nodes: menu, windowFrame: win,
      exempt: [], room: 400).isEmpty)
    // A field's value covers its text too.
    let field = [node("AXTextField", "", CGRect(x: 190, y: 190, width: 300, height: 30), value: "lofi beats")]
    XCTAssertTrue(LiveTextMerge.select([line("lofi  Beats")], nodes: field, windowFrame: win, exempt: [], room: 400).isEmpty)
  }

  func testAContainersOwnLabelNeverHidesTheTextInsideIt() {
    let list = [node("AXList", "Videos", win), node("AXScrollArea", "a", win), node("AXButton", "x", win)]
    let kept = LiveTextMerge.select([line("Videos for you"), line("Watch later", y: 260)], nodes: list, windowFrame: win, exempt: [], room: 400)
    XCTAssertEqual(kept.map(\.text), ["Videos for you", "Watch later"], "container labels and one-letter labels don't cover lines")
  }

  func testNothingUnderTheIslandOutsideTheWindowOrOverASecureField() {
    let island = CGRect(x: 380, y: 190, width: 100, height: 30)
    let password = node("AXTextField", "Password", CGRect(x: 150, y: 400, width: 300, height: 30), subrole: "AXSecureTextField")
    let lines = [
      line("Under the Island", x: 300, y: 200, w: 120),  // overlaps the Island rect
      line("Half outside", x: 850, y: 300, w: 120),      // window ends at x = 900
      line("Show password", x: 420, y: 405, w: 120),     // overlaps the secure field without its centre in it
      line("Keep me", x: 150, y: 500),
    ]
    XCTAssertEqual(LiveTextMerge.select(lines, nodes: [password], windowFrame: win, exempt: [island], room: 400).map(\.text), ["Keep me"])
  }

  func testOCRSkipsUnreadableAndProtectedSubroles() {
    var field = node("AXTextField", "Field", CGRect(x: 190, y: 190, width: 300, height: 30))
    field.subroleReadable = false
    let protected = node("AXTextField", "Code", field.frame!, subrole: "password")
    for item in [field, protected] {
      XCTAssertTrue(LiveTextMerge.select([line("do not publish")], nodes: [item], windowFrame: win,
        exempt: [], room: 10).isEmpty)
    }
  }

  func testDropsNoiseAndRespectsTheRoomLeft() {
    let noise = [line("x"), line("—", y: 230), line("•••", y: 260), line("OK", y: 290), line("42", y: 320)]
    XCTAssertEqual(LiveTextMerge.select(noise, nodes: [LiveNode<Int>](), windowFrame: win, exempt: [], room: 400).map(\.text), ["OK", "42"])
    let many = (0..<200).map { line("Title \($0)", y: 60 + CGFloat($0) * 2.9, h: 2) }
    XCTAssertEqual(LiveTextMerge.select(many, nodes: [LiveNode<Int>](), windowFrame: win, exempt: [], room: 400).count, LiveTextMerge.maxLines)
    XCTAssertEqual(LiveTextMerge.select(many, nodes: [LiveNode<Int>](), windowFrame: win, exempt: [], room: 7).count, 7)
    XCTAssertTrue(LiveTextMerge.select(many, nodes: [LiveNode<Int>](), windowFrame: win, exempt: [], room: 0).isEmpty)
  }

  // MARK: same text again before a click

  /// Only case and spacing may differ (review of d4c0365a: "Jazz Session 2" passed for "Jazz Session 1",
  /// so a scroll could play the wrong video). Any other difference refuses the click.
  func testSameTextIsTheSameWordsExactly() {
    XCTAssertTrue(LiveTextMerge.sameText("Miles Davis - Kind of Blue", "miles davis -  Kind of Blue"))
    XCTAssertTrue(LiveTextMerge.sameText("東京 ナイト", "東京ナイト"))
    XCTAssertFalse(LiveTextMerge.sameText("Jazz Session 1", "Jazz Session 2"))
    XCTAssertFalse(LiveTextMerge.sameText("Jazz Session 1", "Jazz Session 10"))
    XCTAssertFalse(LiveTextMerge.sameText("Lofi hip hop radio - beats to relax/study to", "Lofi hip hop radio - beats to relax/study t0"))
    XCTAssertFalse(LiveTextMerge.sameText("Episode 12: The Long Road Home", "Episode 13: The Long Road Home"))
    XCTAssertFalse(LiveTextMerge.sameText("Miles Davis - Kind of Blue", "John Coltrane - Blue Train"))
    XCTAssertFalse(LiveTextMerge.sameText("OK", "No"))
    XCTAssertFalse(LiveTextMerge.sameText("Title 1", "Title 2"))
    XCTAssertFalse(LiveTextMerge.sameText("abc", ""))
    XCTAssertFalse(LiveTextMerge.sameText("", ""))
  }

  // MARK: projection

  func testARecognizedLineIsAPressableStaticTextBackedByItsElement() throws {
    let geo = try LiveGeometry(windowFrame: win, scale: 1, imageSize: IntSize(800, 600), generation: 1)
    let box = CGRect(x: 200, y: 200, width: 200, height: 20)
    let rec = LiveRecognized(point: CGPoint(x: box.midX, y: box.midY), box: box, text: "kind of blue",
      backingRole: "AXGroup", backingFrame: CGRect(x: 150, y: 150, width: 600, height: 400), backingSignature: "sig")
    var text = LiveNode(role: "AXStaticText", label: "Kind of Blue", frame: box, actions: ["AXPress"], handle: 9)
    text.recognized = rec
    let nodes = [LiveNode(role: "AXButton", label: "Play", frame: CGRect(x: 120, y: 60, width: 40, height: 20), actions: ["AXPress"], handle: 1), text]
    let (obs, table) = LiveObservationBuilder.build(view: 3, scene: 1, app: "Brave", windowTitle: "YouTube", geometry: geo, nodes: nodes, image: nil)
    let enc = JSONEncoder(); enc.outputFormatting = [.sortedKeys]
    let json = String(data: try enc.encode(obs.elements[1]), encoding: .utf8)!
    XCTAssertEqual(json, #"{"actions":["press"],"enabled":true,"frame":[100,150,200,20],"label":"Kind of Blue","ref":"e2","role":"AXStaticText","value":null}"#,
      "the wire shows the text, its box and press; nothing private")
    let entry = try XCTUnwrap(table["e2"])
    XCTAssertEqual(entry.handle, 9)
    XCTAssertEqual(entry.role, "AXGroup")
    XCTAssertEqual(entry.frame, rec.backingFrame)
    XCTAssertEqual(entry.signature, "sig")
    XCTAssertEqual(entry.recognized, rec)
    XCTAssertNil(table["e1"]?.recognized)
  }

  // MARK: revalidate

  let rec = LiveRecognized(point: CGPoint(x: 300, y: 210), box: CGRect(x: 200, y: 200, width: 200, height: 20), text: "kind of blue",
    backingRole: "AXGroup", backingFrame: CGRect(x: 150, y: 150, width: 600, height: 400), backingSignature: "sig")
  var recognizedEntry: LiveEntry<Int> { LiveEntry(handle: 9, role: "AXGroup", frame: rec.backingFrame, signature: "sig", recognized: rec) }
  func live(handle: Int? = 9, role: String = "AXGroup", frame: CGRect? = CGRect(x: 150, y: 150, width: 600, height: 400),
    signature: String = "sig", window: CGRect? = nil) -> LiveElementRead<Int> {
    LiveElementRead(handle: handle, role: role, enabled: true, frame: frame, windowFrame: window ?? win, signature: signature)
  }
  func code(_ r: Result<LiveResolved<Int>, Refusal>) -> String? { if case .failure(let e) = r { return e.code }; return nil }
  let eq: (Int, Int) -> Bool = { $0 == $1 }

  func testARecognizedRefClicksTheWordNotTheMiddleOfItsContainer() throws {
    let ok = try LiveVerifier.revalidate(recognizedEntry, live: live(), exempt: [], same: eq).get()
    XCTAssertEqual(ok.point, rec.point)
    XCTAssertEqual(ok.handle, 9)
    // A backing element that runs past the window edge is fine while the word itself is inside.
    let tall = CGRect(x: 150, y: 150, width: 600, height: 2000)
    let entry = LiveEntry(handle: 9, role: "AXGroup", frame: tall, signature: "sig", recognized: rec)
    XCTAssertEqual(try LiveVerifier.revalidate(entry, live: live(frame: tall), exempt: [], same: eq).get().point, rec.point)
  }

  func testARecognizedRefIsRefusedWhenAnythingAboutItChanged() {
    XCTAssertEqual(code(LiveVerifier.revalidate(recognizedEntry, live: live(handle: 8), exempt: [], same: eq)), "element_changed")
    XCTAssertEqual(code(LiveVerifier.revalidate(recognizedEntry, live: live(role: "AXList"), exempt: [], same: eq)), "role_changed")
    XCTAssertEqual(code(LiveVerifier.revalidate(recognizedEntry, live: live(signature: "other"), exempt: [], same: eq)), "content_changed")
    XCTAssertEqual(code(LiveVerifier.revalidate(recognizedEntry, live: live(frame: CGRect(x: 150, y: 100, width: 600, height: 400)),
      exempt: [], same: eq)), "moved")
    XCTAssertEqual(code(LiveVerifier.revalidate(recognizedEntry, live: live(handle: nil), exempt: [], same: eq)), "target_gone")
    // The Island now covers part of the word (not its centre, not the container's centre).
    XCTAssertEqual(code(LiveVerifier.revalidate(recognizedEntry, live: live(), exempt: [CGRect(x: 390, y: 195, width: 50, height: 10)],
      same: eq)), "island_area")
    // The window shrank so the word is no longer inside it.
    XCTAssertEqual(code(LiveVerifier.revalidate(recognizedEntry, live: live(window: CGRect(x: 100, y: 50, width: 250, height: 600)),
      exempt: [], same: eq)), "outside_window")
  }

  func testAPointThatLeftItsBackingElementIsMoved() {
    let small = CGRect(x: 150, y: 150, width: 100, height: 40)  // no longer holds (300, 210)
    let entry = LiveEntry(handle: 9, role: "AXGroup", frame: small, signature: "sig", recognized: rec)
    XCTAssertEqual(code(LiveVerifier.revalidate(entry, live: live(frame: small), exempt: [], same: eq)), "moved")
  }
}
