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

  /// Thread-safe fake whose switch-off can be held mid-write, as a slow app holds an AX write.
  private final class SlowApp: @unchecked Sendable {
    private let lock = NSLock()
    private var on = false
    private var log = [Bool]()
    let offStarted = DispatchSemaphore(value: 0)
    let finishOff = DispatchSemaphore(value: 0)
    var holdOff = true
    var tree: Bool { lock.lock(); defer { lock.unlock() }; return on }
    var writes: [Bool] { lock.lock(); defer { lock.unlock() }; return log }
    lazy var access = ElectronAccess(isElectron: { _ in true }, hasTree: { [unowned self] _ in self.tree },
      set: { [unowned self] _, value in
        if !value, self.holdOff { self.offStarted.signal(); self.finishOff.wait() }
        self.lock.lock(); self.on = value; self.log.append(value); self.lock.unlock()
        return true
      }, settle: 0, isLive: { _ in true })
  }

  /// Review of d4c0365a: session A's switch-off was still on its way into the app when session B arrived. B saw
  /// A's tree, took it for another tool's and held nothing, then A's write landed and B's page went dark.
  /// Switch-on and switch-off of one app are serialized: B waits for A's write, then switches the app back on.
  func testASwitchOffStillOnItsWayNeverUndoesTheNextSessionsSwitchOn() {
    let slow = SlowApp()
    slow.access.ensure(app, token: "a")
    XCTAssertEqual(slow.writes, [true])
    let releasing = expectation(description: "a released")
    DispatchQueue.global().async { slow.access.release("a"); releasing.fulfill() }
    XCTAssertEqual(slow.offStarted.wait(timeout: .now() + 5), .success, "a's switch-off reached the app")
    let arriving = expectation(description: "b arrived")
    DispatchQueue.global().async { slow.access.ensure(self.app, token: "b"); arriving.fulfill() }
    // Let b run as far as it can while a's write is still in the app.
    Thread.sleep(forTimeInterval: 0.2)
    slow.finishOff.signal()
    wait(for: [releasing, arriving], timeout: 5)
    XCTAssertTrue(slow.tree, "b's page stays readable")
    XCTAssertEqual(slow.writes, [true, false, true])
    XCTAssertEqual(slow.access.switchedOn, [pid])
    slow.holdOff = false
    slow.access.release("b")
    XCTAssertEqual(slow.writes, [true, false, true, false])
    XCTAssertTrue(slow.access.switchedOn.isEmpty)
  }

  /// The books said "off" but the write had not started when the next session came: it takes the app over as it
  /// is (still on, still ours) and the late switch-off writes nothing.
  func testASessionArrivingBeforeTheSwitchOffIsWrittenKeepsTheAppOn() {
    let fake = Fake()
    fake.access.ensure(app, token: "a")
    let pending = fake.access.letGo("a")
    XCTAssertEqual(pending, [pid])
    XCTAssertTrue(fake.tree)
    fake.access.ensure(app, token: "b")
    pending.forEach(fake.access.switchOff)
    XCTAssertEqual(fake.writes.map(\.1), [true], "no off/on flicker, and never a late off")
    XCTAssertEqual(fake.access.switchedOn, [pid])
    fake.access.release("b")
    XCTAssertEqual(fake.writes.map(\.1), [true, false])
  }

  /// Right after this helper switched an app off, its tree can still be there for a moment: that is ours fading,
  /// not another tool's, so the next session switches it on and holds it.
  func testATreeStillFadingFromOurOwnSwitchOffIsNotAnotherTools() {
    var clock = 100.0
    var tree = false
    var writes = [Bool]()
    let access = ElectronAccess(isElectron: { _ in true }, hasTree: { _ in tree },
      set: { _, on in writes.append(on); if on { tree = true }; return true }, settle: 0, isLive: { _ in true },
      now: { clock })
    access.ensure(app, token: "a")
    access.release("a")
    XCTAssertTrue(tree, "the app has not torn its tree down yet")
    clock += 1
    access.ensure(app, token: "b")
    XCTAssertEqual(writes, [true, false, true])
    XCTAssertEqual(access.switchedOn, [pid])
    access.release("b")
    // Long after our switch-off, a tree that is still there belongs to someone else: left alone.
    clock += ElectronAccess.fade + 1
    access.ensure(app, token: "c")
    access.release("c")
    XCTAssertEqual(writes, [true, false, true, false])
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
