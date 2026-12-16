import CoreGraphics
import Foundation
import XCTest
@testable import SpikeApp

final class AXReaderTests: XCTestCase {
  private struct FakeNode {
    var pid: pid_t = 42
    var role: String = "AXGroup"
    var subrole: String = ""
    var frame: CGRect? = CGRect(x: 0, y: 0, width: 100, height: 20)
    var title: String = ""
    var description: String = ""
    var value: String? = ""
    var pressable: Bool = false
    var children: [Int] = []
  }

  private func makeReader(
    tree: [Int: FakeNode],
    maxNodes: Int = AXTreeReader<Int>.defaultMaxNodes,
    maxElements: Int = AXTreeReader<Int>.defaultMaxElements,
    maxBytes: Int = AXTreeReader<Int>.defaultMaxBytes,
    maxDepth: Int = AXTreeReader<Int>.defaultMaxDepth,
    deadline: Double = 100,
    now: @escaping () -> Double = { 0 },
    onValue: ((Int) -> Void)? = nil,
    onPressable: ((Int) -> Void)? = nil,
    onChildren: ((Int) -> Void)? = nil
  ) -> AXTreeReader<Int> {
    AXTreeReader<Int>(
      targetPID: 42,
      deadline: deadline,
      maxNodes: maxNodes,
      maxElements: maxElements,
      maxBytes: maxBytes,
      maxDepth: maxDepth,
      now: now
    ) { id in
      let n = tree[id] ?? FakeNode()
      return AXNodeInfo(
        pid: n.pid,
        role: n.role,
        subrole: n.subrole,
        frame: n.frame,
        title: n.title,
        description: n.description,
        value: { onValue?(id); return n.value },
        pressable: { onPressable?(id); return n.pressable },
        children: { onChildren?(id); return n.children }
      )
    }
  }

  func testMissingValueCannotAuthorizeReplacingAnEmptyField() throws {
    var reader = makeReader(tree: [
      0: FakeNode(children: [1, 2]),
      1: FakeNode(role: "AXTextField", value: nil),
      2: FakeNode(role: "AXTextField", value: ""),
    ])
    reader.walk(0, depth: 0)
    XCTAssertEqual(reader.elements.count, 2)
    XCTAssertNil(try XCTUnwrap(reader.elements.first).valueHash)
    XCTAssertNotNil(try XCTUnwrap(reader.elements.last).valueHash)
  }

  func testDepthLimitClipsOnlyOverDeepBranchAndStillReadsSiblings() {
    // Root (0) has a deep branch 1 -> 2 -> 3 -> 4 (exceeding maxDepth = 2)
    // followed by a sibling tweet (10) -> text (11).
    let tree: [Int: FakeNode] = [
      0: FakeNode(role: "AXWindow", title: "Home / X", children: [1, 10]),
      1: FakeNode(role: "AXGroup", children: [2]),
      2: FakeNode(role: "AXGroup", children: [3]),
      3: FakeNode(role: "AXStaticText", value: "Too deep", children: [4]),
      4: FakeNode(role: "AXStaticText", value: "Way too deep"),
      10: FakeNode(role: "AXGroup", description: "Timeline post", children: [11]),
      11: FakeNode(role: "AXStaticText", value: "Hello from the feed"),
    ]
    var reader = makeReader(tree: tree, maxDepth: 2)
    reader.walk(0, depth: 0)

    XCTAssertTrue(reader.truncated)
    XCTAssertEqual(reader.truncationReasons, [.depth])
    XCTAssertEqual(reader.truncationLine, "truncated (depth)")
    XCTAssertTrue(reader.lines.contains { $0.contains("Timeline post") }, "sibling after deep branch must still be read: \(reader.lines)")
    XCTAssertTrue(reader.lines.contains { $0.contains("Hello from the feed") }, "post text in sibling branch must be read: \(reader.lines)")
    XCTAssertFalse(reader.lines.contains { $0.contains("Too deep") })
  }

  func testDefaultDepthReadsDeepReactStyleWebTree() {
    // Build a 65-level nested wrapper chain (like Chromium/Brave on X.com) ending in post text.
    var tree = [Int: FakeNode]()
    for i in 0..<65 {
      tree[i] = FakeNode(role: i == 0 ? "AXWindow" : "AXGroup", title: i == 0 ? "Home / X" : "", children: [i + 1])
    }
    tree[65] = FakeNode(role: "AXStaticText", value: "Post body at depth 65")

    var reader = makeReader(tree: tree)
    reader.walk(0, depth: 0)

    XCTAssertFalse(reader.truncated, "65-deep web tree must not truncate with default maxDepth")
    XCTAssertNil(reader.truncationLine)
    XCTAssertTrue(reader.lines.contains { $0.contains("Post body at depth 65") })
  }

  func testGlobalBudgetsStopWalkAndNameTheirReason() {
    let tree: [Int: FakeNode] = [
      0: FakeNode(role: "AXWindow", title: "Win", children: [1, 2, 3]),
      1: FakeNode(role: "AXStaticText", value: "One"),
      2: FakeNode(role: "AXStaticText", value: "Two"),
      3: FakeNode(role: "AXStaticText", value: "Three"),
    ]

    var nodeLimited = makeReader(tree: tree, maxNodes: 2)
    nodeLimited.walk(0, depth: 0)
    XCTAssertEqual(nodeLimited.truncationReasons, [.nodes])
    XCTAssertEqual(nodeLimited.truncationLine, "truncated (nodes)")

    var elemLimited = makeReader(tree: tree, maxElements: 2)
    elemLimited.walk(0, depth: 0)
    XCTAssertEqual(elemLimited.truncationReasons, [.elements])
    XCTAssertEqual(elemLimited.truncationLine, "truncated (elements)")
    XCTAssertEqual(elemLimited.elements.count, 2)

    var byteLimited = makeReader(tree: tree, maxBytes: 50)
    byteLimited.walk(0, depth: 0)
    XCTAssertEqual(byteLimited.truncationReasons, [.bytes])
    XCTAssertEqual(byteLimited.truncationLine, "truncated (bytes)")

    var ticks = 0
    var timedOut = makeReader(tree: tree, deadline: 2, now: { ticks += 1; return Double(ticks) })
    timedOut.walk(0, depth: 0)
    XCTAssertEqual(timedOut.truncationReasons, [.timeout])
    XCTAssertEqual(timedOut.truncationLine, "truncated (timeout)")
  }

  func testProtectedRoleNeverReadsValueOrChildrenAndLabeledNodesSkipPressable() {
    var valueReads = [Int]()
    var pressChecks = [Int]()
    var childReads = [Int]()
    let tree: [Int: FakeNode] = [
      0: FakeNode(role: "AXWindow", title: "Login", children: [1, 2, 3]),
      1: FakeNode(role: "AXTextField", subrole: "AXSecureTextField", value: "s3cr3t", children: [4]),
      2: FakeNode(role: "AXButton", title: "Sign in", pressable: true),
      3: FakeNode(role: "AXGroup", pressable: true),
      4: FakeNode(role: "AXStaticText", value: "nested secret"),
    ]
    var reader = makeReader(
      tree: tree,
      onValue: { valueReads.append($0) },
      onPressable: { pressChecks.append($0) },
      onChildren: { childReads.append($0) }
    )
    reader.walk(0, depth: 0)

    XCTAssertFalse(valueReads.contains(1), "protected field value must never be read")
    XCTAssertFalse(childReads.contains(1), "protected field children must never be traversed")
    XCTAssertFalse(pressChecks.contains(2), "labeled button should not pay for an actions IPC")
    XCTAssertTrue(pressChecks.contains(3), "unlabeled node still checks pressable")
    XCTAssertTrue(reader.lines.contains { $0.hasPrefix("protected field frame=") })
    XCTAssertFalse(reader.lines.joined(separator: "\n").contains("s3cr3t"))
  }

  func testCyclesAndForeignProcessesAreHandledSafely() {
    let tree: [Int: FakeNode] = [
      0: FakeNode(role: "AXWindow", title: "Main", children: [1, 2]),
      1: FakeNode(role: "AXGroup", children: [0]),
      2: FakeNode(pid: 999, role: "AXStaticText", value: "Other app", children: [3]),
      3: FakeNode(pid: 42, role: "AXStaticText", value: "Hidden under foreign"),
    ]
    var reader = makeReader(tree: tree)
    reader.walk(0, depth: 0)

    XCTAssertFalse(reader.truncated)
    XCTAssertEqual(reader.elements.count, 1)
    XCTAssertEqual(reader.elements[0].label, "Main")
  }
}
