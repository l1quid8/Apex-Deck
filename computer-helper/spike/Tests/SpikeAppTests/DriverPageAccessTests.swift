#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
@testable import SpikeApp

/// One ApexDriver session's hold on `ElectronAccess` (review of d135ef84, 2026-12-18).
final class DriverPageAccessTests: XCTestCase {
  private let app = NSRunningApplication.current

  private final class Rig {
    var writes = [(pid_t, Bool)]()
    var tree = false
    var duringSwitchOn: (() -> Void)?
    var later = [() -> Void]()
    lazy var electron = ElectronAccess(isElectron: { _ in true }, hasTree: { _ in self.tree },
      set: { pid, on in
        self.writes.append((pid, on)); self.tree = on
        if on { self.duringSwitchOn?() }
        return true
      }, settle: 0, isLive: { _ in false })
    lazy var access = DriverPageAccess(electron, later: { self.later.append($0) })
    func runLater() { let work = later; later = []; work.forEach { $0() } }
  }

  /// `close` landed while `ensure` was switching the app on: it found nothing recorded yet, so the page
  /// switch stayed on after the session ended.
  func testACloseDuringTheSwitchLeavesNothingOn() {
    let rig = Rig()
    rig.duringSwitchOn = { rig.access.close() }
    rig.access.hold(app)
    rig.runLater()
    XCTAssertEqual(rig.writes.map(\.1), [true, false])
    XCTAssertTrue(rig.electron.switchedOn.isEmpty)
  }

  /// `close` runs under the session registry's lock: it must not call into any app there.
  func testCloseLeavesTheSwitchOffToAnotherQueue() {
    let rig = Rig()
    rig.access.hold(app)
    XCTAssertEqual(rig.writes.map(\.1), [true])
    rig.access.close()
    XCTAssertEqual(rig.writes.map(\.1), [true], "no accessibility call inside close")
    rig.runLater()
    XCTAssertEqual(rig.writes.map(\.1), [true, false])
    XCTAssertTrue(rig.electron.switchedOn.isEmpty)
    rig.access.hold(app)
    rig.runLater()
    XCTAssertEqual(rig.writes.map(\.1), [true, false], "a closed session switches nothing on")
  }

  func testBindingTheSameAppAgainKeepsItOnAndMovingAwayLetsGo() throws {
    guard let other = NSWorkspace.shared.runningApplications.first(where: { $0.processIdentifier != app.processIdentifier })
    else { throw XCTSkip("no second app running") }
    let rig = Rig()
    rig.access.hold(app)
    rig.tree = false
    rig.access.hold(app)
    XCTAssertEqual(rig.writes.map(\.1), [true], "same app again: no off/on flicker")
    XCTAssertEqual(rig.electron.switchedOn, [app.processIdentifier])
    rig.access.hold(other)
    XCTAssertEqual(rig.writes.count, 3)
    XCTAssertTrue(rig.writes.contains { $0.0 == other.processIdentifier && $0.1 })
    XCTAssertTrue(rig.writes.contains { $0.0 == app.processIdentifier && !$0.1 })
    XCTAssertEqual(rig.electron.switchedOn, [other.processIdentifier])
    rig.access.close()
    rig.runLater()
    XCTAssertTrue(rig.electron.switchedOn.isEmpty)
  }

  /// Stop (`releaseAll`) while the session still holds the app, then the session's own close: off once.
  func testStopThenCloseSwitchesOffOnce() {
    let rig = Rig()
    rig.access.hold(app)
    rig.electron.releaseAll()
    rig.access.close()
    rig.runLater()
    XCTAssertEqual(rig.writes.map(\.1), [true, false])
  }
}
#endif
