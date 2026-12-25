#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
@testable import SpikeApp

final class LiveDesktopTests: XCTestCase {
  private let displays = [LiveDesktop.Display(id: 1, bounds: CGRect(x: 0, y: 0, width: 1000, height: 800)),
    LiveDesktop.Display(id: 2, bounds: CGRect(x: 1000, y: 0, width: 1000, height: 800))]
  private let finder = LiveDesktop.App(pid: 10, name: "Finder", bundle: "com.apple.finder", regular: true)
  private let mail = LiveDesktop.App(pid: 11, name: "Mail", bundle: "com.apple.mail", regular: true)

  private func row(_ pid: Int32, _ id: UInt32, x: CGFloat = 0, width: CGFloat = 500, layer: Int = 0, alpha: Double = 1) -> LiveTargetChoice.Row {
    .init(pid: pid, windowID: id, layer: layer, alpha: alpha, frame: CGRect(x: x, y: 0, width: width, height: 400))
  }

  private func build(_ rows: [LiveTargetChoice.Row], apps: [LiveDesktop.App]? = nil,
    details: [Int32: [LiveDesktop.Detail]] = [:], bound: (Int32, UInt32)? = nil) -> LiveDesktop.Desktop {
    LiveDesktop.build(rows: rows, apps: apps ?? [finder, mail], details: details, displays: displays, main: 1,
      ownPID: 99, boundPID: bound?.0, boundWindow: bound?.1)
  }

  func testRefusedAndOwnAppsAreLeftOutOfWindowsAndApps() {
    let apps = [finder,
      LiveDesktop.App(pid: 20, name: "Passwords", bundle: "com.apple.Passwords", regular: true),
      LiveDesktop.App(pid: 21, name: "ApexDriver", bundle: "dev.apexdeck.driver", regular: true),
      LiveDesktop.App(pid: 99, name: "Helper", bundle: "com.example.helper", regular: true),
      LiveDesktop.App(pid: 22, name: "Nameless", bundle: nil, regular: true),
      LiveDesktop.App(pid: 23, name: "Agent", bundle: "com.example.agent", regular: false)]
    let d = build([row(20, 1), row(21, 2), row(99, 3), row(22, 4), row(10, 5), row(50, 6)], apps: apps,
      details: [20: [.init(window: 7, title: "secret", minimized: true, frame: nil)]])
    XCTAssertEqual(d.windows.map(\.window), [5])
    XCTAssertEqual(d.apps, ["Finder"])
  }

  func testStripsOverlaysAndInvisibleWindowsAreLeftOut() {
    let d = build([row(10, 1, width: 40), row(10, 2, layer: 25), row(10, 3, alpha: 0), row(10, 4)])
    XCTAssertEqual(d.windows.map(\.window), [4])
    XCTAssertEqual(d.windows.first?.title, "")
  }

  func testOrderIsFrontToBackThenMinimizedWithNumberedIdsAndCleanTitles() {
    let d = build([row(11, 2), row(10, 1)], details: [
      10: [.init(window: 1, title: "Do\nwnloads" + String(repeating: "x", count: 200), minimized: false, frame: nil),
        .init(window: 3, title: "Old", minimized: true, frame: nil),
        .init(window: 4, title: "Other Space", minimized: false, frame: nil)]], bound: (10, 1))
    XCTAssertEqual(d.windows.map(\.id), ["w1", "w2", "w3"])
    XCTAssertEqual(d.windows.map(\.window), [2, 1, 3])
    XCTAssertEqual(d.windows.map(\.minimized), [false, false, true])
    XCTAssertEqual(d.windows.map(\.bound), [false, true, false])
    XCTAssertEqual(d.windows[1].title.count, 120)
    XCTAssertTrue(d.windows[1].title.hasPrefix("Downloads"))
  }

  func testOnlyTheBoundWindowsDisplayElseTheMainOne() {
    let rows = [row(10, 1), row(11, 2, x: 1200)]
    XCTAssertEqual(build(rows).windows.map(\.window), [1])
    let bound = build(rows, bound: (11, 2))
    XCTAssertEqual(bound.windows.map(\.window), [2])
    XCTAssertEqual(bound.display, 2)
  }

  func testLimitsKeepTheBoundWindow() {
    let rows = (1...50).map { row(10, UInt32($0)) }
    let apps = (0..<50).map { LiveDesktop.App(pid: Int32(100 + $0), name: "App \($0)", bundle: "com.example.a\($0)", regular: true) }
    let d = build(rows, apps: [finder] + apps, bound: (10, 45))
    XCTAssertEqual(d.windows.count, 40)
    XCTAssertEqual(d.windows.last?.window, 45)
    XCTAssertEqual(d.windows.last?.id, "w40")
    XCTAssertEqual(d.apps.count, 40)
  }

  func testJSONHasTheContractKeys() throws {
    let json = LiveDesktop.json(build([row(10, 5)], bound: (10, 5)))
    let window = try XCTUnwrap((json["windows"] as? [[String: Any]])?.first)
    XCTAssertEqual(Set(window.keys), ["id", "app", "bundle_id", "pid", "window", "title", "minimized", "bound"])
    XCTAssertEqual(json["apps"] as? [String], ["Finder", "Mail"])
    XCTAssertTrue(JSONSerialization.isValidJSONObject(json))
  }
}
#endif
