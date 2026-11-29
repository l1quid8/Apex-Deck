import XCTest
@testable import SpikeCore

final class ActionCheckTests: XCTestCase {
  let flat = [UInt8](repeating: 40, count: 96 * 60)
  func view(_ pixels: [UInt8]? = nil, title: String = "Doc", role: String = "AXTextArea", value: Int? = 1, front: Int32 = 7) -> ActionView {
    ActionView(frontPID: front, frontName: front == 7 ? "TextEdit" : "Open and Save Panel Service", windowID: 3,
      windowTitle: title, windowCount: 1, focusedElement: 11, focusedRole: role, focusedValue: value, pixels: pixels)
  }
  func note(_ action: String, _ before: ActionView, _ after: ActionView) -> String {
    ActionCheck.note(action: action, target: "TextEdit", targetPID: 7, before: before, after: after)
  }

  func testVisibleEffectAddsNothing() {
    var moved = flat; for i in 0..<200 { moved[i] = 200 }
    XCTAssertEqual(note("scroll", view(flat), view(moved)), "")
    XCTAssertEqual(note("typing", view(flat, value: 1), view(flat, value: 2)), "")
    XCTAssertEqual(note("key press", view(flat, title: "Pull requests"), view(flat, title: "New Tab")), "")
  }
  func testIdenticalWindowSaysNoVisibleChange() {
    let text = note("click", view(flat), view(flat))
    XCTAssertTrue(text.hasPrefix("\nno_visible_change: TextEdit's window"), text)
    XCTAssertFalse(text.contains("No text field"))
  }
  func testCaretBlinkIsNotAChange() {
    var blink = flat; for i in 0..<10 { blink[i * 96] = 255 }  // 10 of 5,760 pixels
    XCTAssertFalse(ActionCheck.pixelsDiffer(flat, blink))
    XCTAssertTrue(note("click", view(flat), view(blink)).contains("no_visible_change"))
  }
  func testTypingWithoutTextFieldSaysSo() {
    let text = note("typing", view(flat, role: "AXWebArea"), view(flat, role: "AXWebArea"))
    XCTAssertTrue(text.contains("no_visible_change") && text.contains("No text field had focus"), text)
  }
  func testAnotherAppInFrontIsReported() {
    var moved = flat; for i in 0..<200 { moved[i] = 200 }
    let text = note("click", view(flat), view(moved, front: 9))
    XCTAssertTrue(text.contains("front_app_changed: Open and Save Panel Service is now in front, not TextEdit"), text)
    XCTAssertFalse(text.contains("no_visible_change"))
  }
  func testNoThumbnailAndNoTextChangeIsUnchecked() {
    XCTAssertNil(ActionCheck.changed(view(), view()))
    XCTAssertTrue(note("click", view(), view()).contains("change_not_checked"))
    XCTAssertEqual(ActionCheck.changed(view(), view(title: "Other")), true)
  }
  func testMismatchedThumbnailsCountAsChange() {
    XCTAssertTrue(ActionCheck.pixelsDiffer(flat, [UInt8](repeating: 40, count: 96 * 61)))
  }
}
