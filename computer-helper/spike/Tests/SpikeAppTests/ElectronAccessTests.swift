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

  /// An ApexDriver session is not a UCU turn: `isLive` says no, so without the pin `ensure` undid itself.
  func testADriverPinKeepsThePageOnUntilItIsReleased() {
    let fake = Fake(); fake.live = false
    fake.access.pin("driver:1")
    fake.access.ensure(app, token: "driver:1")
    XCTAssertEqual(fake.writes.map(\.1), [true], "a pinned holder counts as live")
    XCTAssertEqual(fake.access.switchedOn, [pid])
    fake.access.unpin("driver:1")
    fake.access.release("driver:1")
    XCTAssertEqual(fake.writes.map(\.1), [true, false])
    XCTAssertTrue(fake.access.switchedOn.isEmpty)
  }

  func testStopAlsoDropsDriverPins() {
    let fake = Fake(); fake.live = false
    fake.access.pin("driver:1")
    fake.access.ensure(app, token: "driver:1")
    fake.access.releaseAll()
    XCTAssertEqual(fake.writes.map(\.1), [true, false])
    // After Stop the old pin is gone: the same token no longer counts as live.
    fake.access.ensure(app, token: "driver:1")
    XCTAssertEqual(fake.writes.map(\.1), [true, false, true, false])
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

  func testDetectsElectronAndChromiumBrowsersByTheirBundles() throws {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent("chromium-detect-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: root) }
    func bundle(_ name: String, _ file: String?) throws -> URL {
      let app = root.appendingPathComponent("\(name).app")
      try FileManager.default.createDirectory(at: app.appendingPathComponent("Contents/Frameworks"), withIntermediateDirectories: true)
      if let file {
        let path = app.appendingPathComponent("Contents/Frameworks/\(file)")
        try FileManager.default.createDirectory(at: path.deletingLastPathComponent(), withIntermediateDirectories: true)
        FileManager.default.createFile(atPath: path.path, contents: Data())
      }
      return app
    }
    XCTAssertTrue(ElectronAccess.chromiumBundle(try bundle("Deck", "Electron Framework.framework/Info.plist")))
    XCTAssertTrue(ElectronAccess.chromiumBundle(try bundle("Brave", "Brave Browser Framework.framework/Versions/Current/Helpers/chrome_crashpad_handler")))
    XCTAssertFalse(ElectronAccess.chromiumBundle(try bundle("Notes", nil)))
    XCTAssertFalse(ElectronAccess.chromiumBundle(try bundle("Other", "Sparkle.framework/Versions/Current/Helpers/chrome_crashpad_handler")))
  }

  func testGrantRefusalTellsTheAgentWhatToDo() {
    let refusal = TurnRegistry.grantRequired("dev.apexdeck.assistant-browser")
    XCTAssertTrue(refusal.code.hasPrefix("app_grant_required; call request_app with app \"dev.apexdeck.assistant-browser\""))
    XCTAssertFalse(TurnRegistry.grantRequired("bad\nid").code.contains("bad"))
    XCTAssertTrue(Accessibility.noAppChosen.hasPrefix("app_grant_required; no app chosen"))
  }

  func testDualAccessibilityAttributesEnableAndReleaseEnhancedWhenOwnedByHelper() {
    var calls = [(String, Bool)]()
    var owned = false
    let enabled = ElectronAccess.applyAccessibilityAttributes(
      on: true,
      readEnhanced: { false },
      write: { attr, on in calls.append((attr, on)); return .success },
      weEnabledEnhanced: &owned
    )
    XCTAssertTrue(enabled)
    XCTAssertTrue(owned)
    XCTAssertEqual(calls.map(\.0), [ElectronAccess.attribute, ElectronAccess.enhancedAttribute])
    XCTAssertEqual(calls.map(\.1), [true, true])

    calls.removeAll()
    _ = ElectronAccess.applyAccessibilityAttributes(
      on: false,
      readEnhanced: { true },
      write: { attr, on in calls.append((attr, on)); return .success },
      weEnabledEnhanced: &owned
    )
    XCTAssertFalse(owned)
    XCTAssertEqual(calls.map(\.0), [ElectronAccess.attribute, ElectronAccess.enhancedAttribute])
    XCTAssertEqual(calls.map(\.1), [false, false])
  }

  func testDualAccessibilityAttributesNeverDisableExternallyEnabledEnhancedUI() {
    var calls = [(String, Bool)]()
    var owned = false
    let enabled = ElectronAccess.applyAccessibilityAttributes(
      on: true,
      readEnhanced: { true },
      write: { attr, on in calls.append((attr, on)); return .attributeUnsupported },
      weEnabledEnhanced: &owned
    )
    XCTAssertTrue(enabled)
    XCTAssertFalse(owned)
    XCTAssertEqual(calls.map(\.0), [ElectronAccess.attribute])

    calls.removeAll()
    _ = ElectronAccess.applyAccessibilityAttributes(
      on: false,
      readEnhanced: { true },
      write: { attr, on in calls.append((attr, on)); return .attributeUnsupported },
      weEnabledEnhanced: &owned
    )
    XCTAssertEqual(calls.map(\.0), [ElectronAccess.attribute])
  }
}
