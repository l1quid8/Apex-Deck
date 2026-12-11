import XCTest
@testable import SpikeCore

final class OwnedSurfacesTests: XCTestCase {
  private struct Node {
    let role: String
    let subrole: String
    let pid: Int
    let parent: Int?
  }
  private func safe(_ nodes: [Node], from start: Int = 0) -> Bool {
    guard nodes.indices.contains(start) else { return false }
    return Policy.safeOwnedAncestry(start, process: { nodes[$0].pid }) { n in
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
