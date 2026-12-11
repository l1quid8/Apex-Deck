import XCTest
@testable import SpikeCore

final class OwnedSurfacesTests: XCTestCase {
  private struct Node {
    let role: String
    let subrole: String
    let pid: Int
    let parent: Int?
  }
  private func safe(_ nodes: [Node], from start: Int = 0, root: Int? = nil) -> Bool {
    guard nodes.indices.contains(start) else { return false }
    return Policy.safeOwnedAncestry(start, process: { nodes[$0].pid }, root: root) { n in
      // A parent that isn't in the tree is a parent that couldn't be read.
      guard nodes.indices.contains(n) else { return nil }
      let node = nodes[n]
      return (node.role, node.subrole, node.parent)
    }
  }
  private func app(_ pid: Int) -> Node { Node(role: "AXApplication", subrole: "AXApplication", pid: pid, parent: nil) }
  private func hostWindow(_ pid: Int, parent: Int) -> Node {
    Node(role: "AXWindow", subrole: "AXStandardWindow", pid: pid, parent: parent)
  }

  // Catches listing a dropdown, sheet or system dialog as the wrong kind of surface.
  func testOwnedSurfacesCoverSheetsDialogsAndPopoversOnly() {
    for role in ["AXSheet", "AXDialog", "AXPopover"] { XCTAssertTrue(Policy.ownedSurface(role, ""), role) }
    for subrole in ["AXDialog", "AXSystemDialog", "AXSheet", "AXPopover", "AXSystemAlert"] {
      XCTAssertTrue(Policy.ownedSurface("AXGroup", subrole), subrole)
    }
    for (role, subrole) in [("AXWindow", "AXStandardWindow"), ("AXButton", ""), ("AXGroup", "AXTabGroup"),
      ("", ""), ("AXMenu", "AXMenuBarItem")] {
      XCTAssertFalse(Policy.ownedSurface(role, subrole), "\(role)/\(subrole)")
    }
  }

  // The old rule, kept: one process all the way up to the app root.
  func testSameProcessChainStaysSafe() {
    let tree = [Node(role: "AXButton", subrole: "", pid: 12, parent: 1), hostWindow(12, parent: 2), app(12)]
    XCTAssertTrue(safe(tree))
  }

  // Catches an in-window sheet whose controls live in an XPC service reading as a foreign app.
  func testControlsInsideAnOutOfProcessSheetAreSafe() {
    let tree = [
      Node(role: "AXTextField", subrole: "", pid: 77, parent: 1),
      Node(role: "AXSheet", subrole: "AXSheet", pid: 77, parent: 2),
      hostWindow(12, parent: 3),
      app(12),
    ]
    XCTAssertTrue(safe(tree))
  }

  // Catches a system dialog, which macOS reports by subrole rather than role.
  func testSystemDialogSubroleAlsoCrosses() {
    let tree = [
      Node(role: "AXButton", subrole: "", pid: 88, parent: 1),
      Node(role: "AXGroup", subrole: "AXSystemDialog", pid: 88, parent: 2),
      hostWindow(12, parent: 3),
      app(12),
    ]
    XCTAssertTrue(safe(tree))
  }

  // Catches reaching another app's control through the window's tree.
  func testForeignControlsOutsideAnOwnedSurfaceStayUnsafe() {
    let tree = [
      Node(role: "AXButton", subrole: "", pid: 77, parent: 1),
      Node(role: "AXGroup", subrole: "", pid: 77, parent: 2),
      hostWindow(12, parent: 3),
      app(12),
    ]
    XCTAssertFalse(safe(tree))
  }

  // Catches hopping processes twice, which would let a sheet relay into a third app.
  func testASecondProcessChangeIsRefused() {
    let tree = [
      Node(role: "AXButton", subrole: "", pid: 77, parent: 1),
      Node(role: "AXSheet", subrole: "AXSheet", pid: 77, parent: 2),
      Node(role: "AXPopover", subrole: "AXPopover", pid: 55, parent: 3),
      hostWindow(12, parent: 4),
      app(12),
    ]
    XCTAssertFalse(safe(tree))
  }

  // Catches the AppKit shape where the window owns the sheet element and the XPC service owns
  // its controls: the crossing step is a sheet on the window's side of the change.
  func testHostOwnedSheetWithServiceControlsIsSafe() {
    let tree = [
      Node(role: "AXTextField", subrole: "", pid: 77, parent: 1),
      Node(role: "AXGroup", subrole: "", pid: 77, parent: 2),
      Node(role: "AXSheet", subrole: "AXSheet", pid: 12, parent: 3),
      hostWindow(12, parent: 4),
      app(12),
    ]
    XCTAssertTrue(safe(tree), "the service controls belong to the sheet the window shows")
    XCTAssertTrue(safe(tree, root: 12), "the chain ends at the granted app")
  }

  // Catches a chain that looks safe but terminates in some other app's root.
  func testChainMustEndAtTheNamedApplication() {
    let tree = [Node(role: "AXButton", subrole: "", pid: 12, parent: 1), hostWindow(12, parent: 2), app(12)]
    XCTAssertTrue(safe(tree, root: 12))
    XCTAssertFalse(safe(tree, root: 99), "another app's root never stands in for the granted one")
  }

  // Catches a reader descending into a third process nested under a sheet.
  func testOwnedReadingAllowsOneForeignProcessInsideASurface() {
    var reading = OwnedReading()
    XCTAssertTrue(reading.enter(12, target: 12, role: "AXWindow", subrole: "AXStandardWindow"))
    XCTAssertFalse(reading.surface)
    // The foreign controls of a window with no surface above them stay out.
    XCTAssertFalse(reading.enter(77, target: 12, role: "AXGroup", subrole: ""))

    var sheet = OwnedReading()
    XCTAssertTrue(sheet.enter(12, target: 12, role: "AXSheet", subrole: "AXSheet"), "the window owns the sheet")
    XCTAssertTrue(sheet.surface)
    XCTAssertTrue(sheet.enter(77, target: 12, role: "AXGroup", subrole: ""), "the service owns its controls")
    XCTAssertEqual(sheet.pid, 77)
    XCTAssertTrue(sheet.enter(77, target: 12, role: "AXTextField", subrole: ""))
    XCTAssertFalse(sheet.enter(55, target: 12, role: "AXButton", subrole: ""), "a third process stays out")

    var foreign = OwnedReading()
    XCTAssertTrue(foreign.enter(12, target: 12, role: "AXWindow", subrole: "AXStandardWindow"))
    XCTAssertTrue(foreign.enter(77, target: 12, role: "AXSheet", subrole: "AXSheet"), "a service-owned surface")
    XCTAssertTrue(foreign.enter(77, target: 12, role: "AXButton", subrole: ""))
    XCTAssertEqual(foreign.pid, 77)
  }

  // Each surface gets its own allowance, so the next sheet isn't refused by the last one.
  func testANewSurfaceStartsAFreshAllowance() {
    var reading = OwnedReading()
    XCTAssertTrue(reading.enter(12, target: 12, role: "AXSheet", subrole: "AXSheet"))
    XCTAssertTrue(reading.enter(77, target: 12, role: "AXGroup", subrole: ""))
    XCTAssertEqual(reading.pid, 77)
    XCTAssertTrue(reading.enter(12, target: 12, role: "AXSheet", subrole: "AXSheet"))
    XCTAssertNil(reading.pid)
    XCTAssertTrue(reading.enter(88, target: 12, role: "AXGroup", subrole: ""))
    XCTAssertEqual(reading.pid, 88)
  }

  // Catches typing into a password box that sits inside a sheet.
  func testProtectedFieldAnywhereInTheChainIsRefused() {
    let tree = [
      Node(role: "AXTextField", subrole: "AXSecureTextField", pid: 77, parent: 1),
      Node(role: "AXSheet", subrole: "AXSheet", pid: 77, parent: 2),
      hostWindow(12, parent: 3),
      app(12),
    ]
    XCTAssertFalse(safe(tree))
  }

  // Catches treating an unfinished or rootless ancestry as safe.
  func testUnfinishedOrRootlessAncestryIsUnsafe() {
    XCTAssertFalse(safe([Node(role: "AXButton", subrole: "", pid: 12, parent: nil)]))
    XCTAssertFalse(safe([Node(role: "AXButton", subrole: "", pid: 12, parent: 9)]))
    XCTAssertFalse(safe([Node(role: "", subrole: "", pid: 12, parent: 1), hostWindow(12, parent: 2), app(12)]))
  }
}
