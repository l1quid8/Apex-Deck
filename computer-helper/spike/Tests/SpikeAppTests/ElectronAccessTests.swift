import AppKit
import XCTest
@testable import SpikeApp

final class ElectronAccessTests: XCTestCase {
  private final class Fake {
    var electron = true
    var tree = false
    var writes = [(pid_t, Bool)]()
    var live = true
    lazy var access = ElectronAccess(isElectron: { _ in self.electron }, hasTree: { _ in self.tree },
      set: { pid, on in self.writes.append((pid, on)); self.tree = on; return true }, settle: 0, isLive: { _ in self.live })
  }
  private let app = NSRunningApplication.current
  private var pid: pid_t { app.processIdentifier }

  func testSwitchesOnOnceAndOffWhenTheLastTurnEnds() {
    let fake = Fake()
    fake.access.ensure(app, token: "a")
    fake.access.ensure(app, token: "b")
    XCTAssertEqual(fake.writes.map(\.1), [true])
    fake.access.release("a")
    XCTAssertEqual(fake.writes.map(\.1), [true], "another turn still works in the app")
    fake.access.release("b")
    XCTAssertEqual(fake.writes.map(\.1), [true, false])
    XCTAssertEqual(fake.writes.last?.0, pid)
    XCTAssertTrue(fake.access.switchedOn.isEmpty)
  }

  func testLeavesAnAppWhoseTreeWasAlreadyOn() {
    let fake = Fake(); fake.tree = true
    fake.access.ensure(app, token: "a")
    fake.access.release("a")
    fake.access.releaseAll()
    XCTAssertTrue(fake.writes.isEmpty)
  }

  func testNextTurnLooksAgainAfterATreeWasAlreadyOn() {
    let fake = Fake(); fake.tree = true
    fake.access.ensure(app, token: "a")
    fake.access.release("a")
    fake.tree = false
    fake.access.ensure(app, token: "b")
    XCTAssertEqual(fake.writes.map(\.1), [true])
  }

  func testATurnThatEndedMidSwitchLeavesNothingOn() {
    let fake = Fake(); fake.live = false
    fake.access.ensure(app, token: "a")
    XCTAssertEqual(fake.writes.map(\.1), [true, false])
    XCTAssertTrue(fake.access.switchedOn.isEmpty)
  }

  func testIgnoresNonElectronApps() {
    let fake = Fake(); fake.electron = false
    fake.access.ensure(app, token: "a")
    XCTAssertTrue(fake.writes.isEmpty)
  }

  func testStopSwitchesEverythingOff() {
    let fake = Fake()
    fake.access.ensure(app, token: "a")
    fake.access.releaseAll()
    XCTAssertEqual(fake.writes.map(\.1), [true, false])
    fake.access.release("a")
    XCTAssertEqual(fake.writes.count, 2)
  }

  func testDetectsElectronByItsFramework() {
    XCTAssertFalse(ElectronAccess.bundled(NSRunningApplication.current))
  }

  func testGrantRefusalTellsTheAgentWhatToDo() {
    let refusal = TurnRegistry.grantRequired("dev.apexdeck.assistant-browser")
    XCTAssertTrue(refusal.code.hasPrefix("app_grant_required; call request_app with app \"dev.apexdeck.assistant-browser\""))
    XCTAssertFalse(TurnRegistry.grantRequired("bad\nid").code.contains("bad"))
    XCTAssertTrue(Accessibility.noAppChosen.hasPrefix("app_grant_required; no app chosen"))
  }
}
