#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
import SpikeCore
@testable import SpikeApp

/// What the fixture draws without accessibility (LiveFixture's `DrawnWords.text`).
private enum DrawnWordsText { static let text = "Jazz Session 1" }

/// Opt-in component test. Only the throwaway child receives AX writes. No key events,
/// pointer input, live session, provider, microphone, or installed app is involved.
final class LiveFixtureTests: XCTestCase {
  private func eventually<T>(_ read: () -> T?) throws -> T {
    let deadline = ProcessInfo.processInfo.systemUptime + 5
    repeat {
      if let result = read() { return result }
      RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.02))
    } while ProcessInfo.processInfo.systemUptime < deadline
    throw Refusal("fixture_timeout")
  }

  func testNoteField() throws { try withFixture(noteOnly: true) }

  /// Words drawn with nothing in the accessibility tree become a pressable item, pass the fresh re-check
  /// right before a click, and are refused under the Island and as a dial. No pointer or key input.
  func testDrawnWordsBecomeItems() throws {
    guard let path = ProcessInfo.processInfo.environment["APEX_DRIVER_TEST_FIXTURE"] else {
      throw XCTSkip("LiveFixture/scripts/run.sh --check only")
    }
    guard Server.sessionAvailable() else { throw Refusal("fixture_requires_unlocked_session") }
    let url = URL(fileURLWithPath: path).resolvingSymlinksInPath()
    let bundle = try XCTUnwrap(Bundle(url: url)?.bundleIdentifier)
    guard bundle.hasPrefix("test.apexdriver.livefixture."), AXIsProcessTrusted(), CGPreflightScreenCaptureAccess()
    else { throw Refusal("fixture_preflight_failed") }
    let child = Process()
    child.executableURL = url.appendingPathComponent("Contents/MacOS/LiveFixture")
    let trigger = FileManager.default.temporaryDirectory.appendingPathComponent("swap-words-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: trigger) }
    child.arguments = ["--background", "--front", "--seed", "7", "--swap-words-when", trigger.path]
    child.standardOutput = FileHandle.nullDevice
    try child.run()
    defer { if child.isRunning { child.terminate() }; child.waitUntilExit() }
    let id = child.processIdentifier
    let root = AXUIElementCreateApplication(id)
    let (window, number): (AXUIElement, CGWindowID) = try eventually {
      let windows = BackgroundSupport.allWindows(root: root)
      guard child.isRunning, windows.count == 1, let window = windows.first, string(window, kAXTitleAttribute) == "Live Fixture",
        let number = windowNumber(window), LiveHelperBackend.windowRows().contains(where: { $0.pid == id && $0.windowID == number })
      else { return nil }
      return (window, number)
    }
    let frame = try XCTUnwrap(rect(window))
    // Nothing in the accessibility tree says these words.
    XCTAssertFalse(LiveProjector().read(window: window, windowID: number, frame: frame).nodes.contains {
      $0.label.contains(DrawnWordsText.text) || ($0.value ?? "").contains(DrawnWordsText.text)
    })

    let backend = LiveHelperBackend(activity: nil)
    defer { backend.close() }
    let info = try backend.bindTarget(hint: LiveTargetHint(pid: id, bundle: bundle, windowID: number))
    XCTAssertEqual(info.pid, id)
    var view: UInt64 = 0
    let found: (view: UInt64, item: [String: Any]) = try eventually {
      view += 1
      guard let projection = try? backend.observe(view: view, detail: "ax", crop: nil, exempt: []) else { return nil }
      if projection["withheld"] as? String == "occluded" { return nil }
      let items = projection["elements"] as? [[String: Any]] ?? []
      return items.first { $0["label"] as? String == DrawnWordsText.text }.map { (view, $0) }
    }
    XCTAssertEqual(found.item["role"] as? String, "AXStaticText")
    XCTAssertEqual(found.item["actions"] as? [String], ["press"])
    XCTAssertTrue(found.item["value"] is NSNull)
    let ref = try XCTUnwrap(found.item["ref"] as? String)
    // A capture taken now still shows the same words there.
    XCTAssertNoThrow(try backend.revalidate(view: found.view, ref: ref, exempt: []))
    // Under the Island it is refused, and a word is never a dial.
    XCTAssertThrowsError(try backend.revalidate(view: found.view, ref: ref, exempt: [frame])) {
      XCTAssertEqual(($0 as? Refusal)?.code, "island_area")
    }
    XCTAssertThrowsError(try backend.dial(view: found.view, ref: ref, op: "probe", value: nil)) {
      XCTAssertEqual(($0 as? Refusal)?.code, "not_allowed")
    }
    // "Jazz Session 2" now sits in the same place, over the same (unchanged) element: one character is enough
    // for the re-check to refuse it (review of d4c0365a).
    try Data().write(to: trigger)
    let refusal: String = try eventually {
      do { try backend.revalidate(view: found.view, ref: ref, exempt: []); return nil }
      catch { return (error as? Refusal)?.code }
    }
    XCTAssertEqual(refusal, "content_changed")
  }

  /// A target drawn only as pixels (no words, no accessibility element) is reachable by its screenshot pixel: the
  /// pixel maps onto the window, the element under it is the bound window's, a capture taken now still matches the
  /// screenshot, and the bound window owns the point by z-order. Refused under the Island, outside the window, and
  /// once the pixels change under an unchanged window. No pointer or key input is posted.
  func testDrawnPixelsAreReachableByAt() throws {
    guard let path = ProcessInfo.processInfo.environment["APEX_DRIVER_TEST_FIXTURE"] else {
      throw XCTSkip("LiveFixture/scripts/run.sh --check only")
    }
    guard Server.sessionAvailable() else { throw Refusal("fixture_requires_unlocked_session") }
    let url = URL(fileURLWithPath: path).resolvingSymlinksInPath()
    let bundle = try XCTUnwrap(Bundle(url: url)?.bundleIdentifier)
    guard bundle.hasPrefix("test.apexdriver.livefixture."), AXIsProcessTrusted(), CGPreflightScreenCaptureAccess()
    else { throw Refusal("fixture_preflight_failed") }
    let child = Process()
    child.executableURL = url.appendingPathComponent("Contents/MacOS/LiveFixture")
    let trigger = FileManager.default.temporaryDirectory.appendingPathComponent("swap-pixels-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: trigger) }
    child.arguments = ["--background", "--front", "--seed", "7", "--swap-pixels-when", trigger.path]
    child.standardOutput = FileHandle.nullDevice
    try child.run()
    defer { if child.isRunning { child.terminate() }; child.waitUntilExit() }
    let id = child.processIdentifier
    let root = AXUIElementCreateApplication(id)
    let (window, number): (AXUIElement, CGWindowID) = try eventually {
      let windows = BackgroundSupport.allWindows(root: root)
      guard child.isRunning, windows.count == 1, let window = windows.first, string(window, kAXTitleAttribute) == "Live Fixture",
        let number = windowNumber(window), LiveHelperBackend.windowRows().contains(where: { $0.pid == id && $0.windowID == number })
      else { return nil }
      return (window, number)
    }
    let frame = try XCTUnwrap(rect(window))
    let backend = LiveHelperBackend(activity: nil)
    defer { backend.close() }
    _ = try backend.bindTarget(hint: LiveTargetHint(pid: id, bundle: bundle, windowID: number))

    var view: UInt64 = 0
    // The screenshot: the target (an orange disc, 48 pt square at x 180, 322 from the content's bottom-left) in it.
    let shot: (view: UInt64, at: [Int], global: CGPoint) = try eventually {
      view += 1
      guard let projection = try? backend.observe(view: view, detail: "ax+safe-image-v1", crop: nil, exempt: []),
        let size = projection["image_size"] as? [Int], size.count == 2,
        let image = projection["image"] as? [String: Any], let b64 = image["base64"] as? String,
        let data = Data(base64Encoded: b64), let rep = NSBitmapImageRep(data: data) else { return nil }
      let s = Double(size[0]) / Double(frame.width)
      let titlebar = Double(frame.height) - 720
      let ptX = 180.0 + 24, ptY = titlebar + (720 - (322.0 + 24))
      let at = [Int(ptX * s), Int(ptY * s)]
      guard let colour = rep.colorAt(x: at[0] * rep.pixelsWide / size[0], y: at[1] * rep.pixelsHigh / size[1])?.usingColorSpace(.deviceRGB),
        colour.redComponent > 0.8, colour.blueComponent < 0.3 else { return nil }   // it really is the orange disc
      return (view, at, CGPoint(x: Double(frame.minX) + ptX, y: Double(frame.minY) + ptY))
    }
    // The screenshot can still be checked for freshness, but this disc
    // has no named recipient and cannot authorize a pixel action.
    XCTAssertNoThrow(try backend.checkPixel(view: shot.view, at: shot.at, exempt: []))
    XCTAssertThrowsError(try backend.revalidateAt(view:shot.view,at:shot.at,ref:"e9999",exempt:[]))
    XCTAssertNoThrow(try Input.requireTopWindow(at: shot.global, windowID: number))
    XCTAssertThrowsError(try Input.requireTopWindow(at: CGPoint(x: frame.minX - 4, y: frame.minY - 4), windowID: number)) {
      XCTAssertEqual(($0 as? Refusal)?.code, "window_covered")
    }
    XCTAssertThrowsError(try backend.checkPixel(view: shot.view, at: shot.at, exempt: [frame])) {
      XCTAssertEqual(($0 as? Refusal)?.code, "island_area")
    }
    XCTAssertThrowsError(try backend.checkPixel(view: shot.view, at: [100_000, 0], exempt: []))
    XCTAssertThrowsError(try backend.checkPixel(view: shot.view + 1, at: shot.at, exempt: [])) {
      XCTAssertEqual(($0 as? Refusal)?.code, "stale")
    }
    // The disc turns blue under an unchanged window: the screenshot no longer describes the spot.
    guard FileManager.default.createFile(atPath: trigger.path, contents: Data()) else { throw Refusal("trigger_not_written") }
    let refusal: String = try eventually {
      do { _ = try backend.checkPixel(view: shot.view, at: shot.at, exempt: []); return nil }
      catch { return (error as? Refusal)?.code }
    }
    XCTAssertEqual(refusal, "content_changed")
  }
  func testLiveWindow() throws { try withFixture(noteOnly: false) }

  private func withFixture(noteOnly: Bool) throws {
    guard let path = ProcessInfo.processInfo.environment["APEX_DRIVER_TEST_FIXTURE"] else {
      throw XCTSkip("LiveFixture/scripts/run.sh --check only")
    }
    guard Server.sessionAvailable() else { throw Refusal("fixture_requires_unlocked_session") }
    let url = URL(fileURLWithPath: path).resolvingSymlinksInPath()
    let bundle = try XCTUnwrap(Bundle(url: url)?.bundleIdentifier)
    let prefix = "test.apexdriver.livefixture."
    guard bundle.hasPrefix(prefix), UUID(uuidString: String(bundle.dropFirst(prefix.count))) != nil,
      AXIsProcessTrusted(), noteOnly || CGPreflightScreenCaptureAccess() else { throw Refusal("fixture_preflight_failed") }
    let child = Process()
    child.executableURL = url.appendingPathComponent("Contents/MacOS/LiveFixture")
    child.arguments = ["--background", "--seed", "7"]
    let log = url.deletingLastPathComponent().appendingPathComponent("events-\(UUID()).jsonl")
    try Data().write(to: log, options: .withoutOverwriting)
    let output = try FileHandle(forWritingTo: log)
    defer { try? output.close() }
    child.standardOutput = output
    try child.run()
    defer { if child.isRunning { child.terminate() }; child.waitUntilExit() }
    let id = child.processIdentifier
    let root = AXUIElementCreateApplication(id)
    // AX can publish the title before the window has an on-screen CG number.
    let (window, number): (AXUIElement, CGWindowID) = try eventually {
      let windows = BackgroundSupport.allWindows(root: root)
      guard child.isRunning, windows.count == 1, let window = windows.first,
        string(window, kAXTitleAttribute) == "Live Fixture", pid(window) == id,
        let number = windowNumber(window),
        LiveHelperBackend.windowRows().contains(where: { $0.pid == id && $0.windowID == number })
      else { return nil }
      return (window, number)
    }
    let app = try XCTUnwrap(NSRunningApplication(processIdentifier: id))
    guard child.isRunning, app.bundleIdentifier == bundle,
      app.executableURL?.resolvingSymlinksInPath() == child.executableURL
    else { throw Refusal("wrong_fixture") }

    let frame = try XCTUnwrap(rect(window))
    let read = LiveProjector().read(window: window, windowID: number, frame: frame)
    func control(_ role: String, _ label: String) throws -> AXUIElement {
      let matches = read.nodes.filter { $0.role == role && $0.label == label }
      guard matches.count == 1, let match = matches.first, pid(match.handle) == id, child.isRunning,
        let bounds = match.frame, frame.contains(bounds) else { throw Refusal("missing_control_\(label)") }
      return match.handle
    }
    // The scroll view shows fewer than ten rows. Offscreen rows can still
    // intersect the window frame and consume the deadline before Note.
    let practice = LiveProjector(practiceTables: true)
    for _ in 0..<3 {
      let sample = practice.read(window: window, windowID: number, frame: frame)
      XCTAssertFalse(sample.nodes.contains { $0.label == "Item 20" })
      for (role, label) in [("AXStaticText", "Blue cable"), ("AXCell", "Item 1"),
                            ("AXTextField", "Note"), ("AXSlider", "Warmth"), ("AXTextField", "Size")] {
        XCTAssertEqual(sample.nodes.filter { $0.role == role && $0.label == label }.count, 1, label)
      }
    }
    let note = try control("AXTextField", "Note")
    XCTAssertEqual(attr(note, kAXEnabledAttribute) as? Bool, false)
    if noteOnly {
      // Check the real fixture's prerequisite and copy a disposable value via
      // AX only. This never posts keystrokes or approves a driver action.
      let table = try control("AXTable", "Inventory")
      let rows = try XCTUnwrap(attr(table, kAXRowsAttribute) as? [AXUIElement])
      let row = try XCTUnwrap(rows.first)
      guard child.isRunning, pid(row) == id, pid(table) == id else { throw Refusal("wrong_fixture") }
      XCTAssertEqual(AXUIElementSetAttributeValue(table, kAXSelectedRowsAttribute as CFString, [row] as CFArray), .success)
      let enabled: Bool = try eventually {
        guard attr(note, kAXEnabledAttribute) as? Bool == true else { return nil }
        return true
      }
      XCTAssertTrue(enabled)
      // The real driver focuses the empty field before replacing it. A bare
      // AXValue write skips AppKit's field editor and can hide a focus crash.
      guard child.isRunning, pid(note) == id, same(element(note, kAXWindowAttribute), window)
      else { throw Refusal("wrong_fixture") }
      XCTAssertEqual(AXUIElementSetAttributeValue(note, kAXFocusedAttribute as CFString, kCFBooleanTrue), .success)
      XCTAssertEqual(string(note, kAXValueAttribute), "")
      XCTAssertEqual(attr(note, kAXFocusedAttribute) as? Bool, true)
      XCTAssertEqual(try recorded().compactMap { $0["event"] as? String }, ["start", "select"])
      var previous = ""
      for sample in ["test", "test", ""] {
        guard child.isRunning, pid(note) == id, same(element(note, kAXWindowAttribute), window),
              attr(note, kAXEnabledAttribute) as? Bool == true,
              string(note, kAXValueAttribute) == previous else { throw Refusal("wrong_fixture") }
        XCTAssertEqual(AXUIElementSetAttributeValue(note, kAXValueAttribute as CFString, sample as CFString), .success)
        XCTAssertEqual(string(note, kAXValueAttribute), sample)
        XCTAssertEqual(try recorded().last?["note"] as? String, sample)
        previous = sample
      }
      let entries = try recorded()
      XCTAssertEqual(entries.compactMap { $0["event"] as? String }, ["start", "select", "note", "note"])
      XCTAssertEqual(entries.compactMap { $0["note"] as? String }, ["", "", "test", ""])
      XCTAssertTrue(entries.dropFirst().allSatisfy { $0["selected_row"] as? String == "Blue adapter" })
      XCTAssertTrue(entries.allSatisfy { $0["delayed_count"] as? Int == 0 })
      return
    }
    let slider = AXDialElement(ax: try control("AXSlider", "Warmth"))
    let size = AXDialElement(ax: try control("AXTextField", "Size"))
    XCTAssertEqual(try AXDial.probe(slider), .init(value: 0.5, min: 0, max: 1))
    XCTAssertEqual(try AXDial.probe(size), .init(value: 24, min: 8, max: 72))
    XCTAssertEqual(attr(try control("AXButton", "Archive"), kAXEnabledAttribute) as? Bool, false)
    let items = try control("AXScrollArea", "Items")
    XCTAssertTrue(try XCTUnwrap(rect(items)).contains(try XCTUnwrap(rect(control("AXCell", "Item 1")))))

    let (numeric, _) = try AXDial.begin(size)
    let requested = 43.199999999999996  // Third Size nudge from 24, serialized as "43.2" on macOS.
    let displayed = try XCTUnwrap(Double(NSNumber(value: requested).stringValue))
    _ = try numeric.set(requested, live: size)
    XCTAssertEqual(size.readNumber(), 24)
    XCTAssertEqual(try numeric.end(live: size).value, displayed)
    XCTAssertEqual(size.readNumber(), displayed)
    let (dial, _) = try AXDial.begin(slider)
    _ = try dial.set(0.75, live: slider)
    XCTAssertEqual(slider.readNumber(), 0.75)
    _ = try dial.revert(live: slider)
    XCTAssertEqual(slider.readNumber(), 0.5)
    func recorded() throws -> [[String: Any]] {
      try Data(contentsOf: log).split(separator: 10).map {
        try XCTUnwrap(JSONSerialization.jsonObject(with: Data($0)) as? [String: Any])
      }
    }
    let events = try recorded()
    XCTAssertEqual(events.compactMap { $0["event"] as? String }, ["start", "size", "warmth", "warmth"])
    XCTAssertEqual(events.compactMap { $0["seq"] as? Int }, [1, 2, 3, 4])
    XCTAssertEqual(events.compactMap { $0["size"] as? Double }, [24, displayed, displayed, displayed])
    XCTAssertEqual(events.compactMap { $0["warmth"] as? Double }, [0.5, 0.5, 0.75, 0.5])
    XCTAssertTrue(events.allSatisfy { $0["delayed_count"] as? Int == 0 && $0["selected_row"] is NSNull })
    let times = events.compactMap { $0["uptime_ms"] as? Int }
    XCTAssertEqual(times.count, events.count)
    XCTAssertEqual(times, times.sorted())
    for key in ["inner", "outer"] {
      XCTAssertEqual(events.first?[key + "_y"] as? Double, 0)
      XCTAssertGreaterThan(try XCTUnwrap(events.first?[key + "_max"] as? Double), 0)
    }

    try checkCapture(app, number, slider)
    let after = try recorded()
    XCTAssertEqual(after.dropFirst(events.count).compactMap { $0["warmth"] as? Double }, [1, 0])
    // Scroll only the child viewport. Verify the container did not move with it.
    let bar = try XCTUnwrap(element(items, kAXVerticalScrollBarAttribute))
    guard pid(bar) == id, child.isRunning else { throw Refusal("wrong_fixture") }
    for position in [0.5, 1.0] {
      let expected = try XCTUnwrap(events.first?["inner_max"] as? Double) * position
      let result = AXUIElementSetAttributeValue(bar, kAXValueAttribute as CFString, NSNumber(value: position))
      XCTAssertEqual(result, .success)
      let last: [String: Any] = try eventually {
        guard let row = try? recorded().last, let y = row["inner_y"] as? Double, abs(y - expected) < 1 else { return nil }
        return row
      }
      XCTAssertEqual(last["event"] as? String, "inner_scroll")
      XCTAssertEqual(last["outer_y"] as? Double, 0)
    }
  }

  private func checkCapture(_ app: NSRunningApplication, _ number: CGWindowID, _ slider: AXDialElement) throws {
    let capture = LiveCapture(windowID: number)
    defer { capture.stop() }
    let started = expectation(description: "one-window stream started")
    capture.start { result in
      if case .failure(let error) = result { XCTFail(error.code) }
      started.fulfill()
    }
    wait(for: [started], timeout: 5)
    let clock = { ProcessInfo.processInfo.systemUptime }
    let ax = Accessibility()
    func trial(_ effect: () throws -> Void) throws -> Bool {
      // A frozen stream, a missing comparison, or a motionless window cannot pass.
      let baseline: ChangeEvidence.Envelope = try eventually {
        guard let frames = capture.envelopeSnapshot(), frames.movingShare() > 0.003,
          frames.movingShare() < ChangeEvidence.Envelope.maxMovingShare else { return nil }
        return frames
      }
      var fresh = false
      let result = try ActionCheck.run(targetPID: app.processIdentifier, background: true,
        validate: {}, focus: {}, prepare: {}, observe: { ax.view(app) }, act: effect,
        wait: { Thread.sleep(forTimeInterval: $0) }, now: clock, envelope: { baseline },
        streamAfter: { t in
          let frame = capture.latestFrame(after: t)
          if frame != nil { fresh = true }
          return frame
        })
      XCTAssertTrue(fresh)
      XCTAssertFalse(ActionCheck.axChanged(result.before, result.after))
      return try XCTUnwrap(ActionCheck.changed(result.before, result.after))
    }
    for index in 1...20 {
      Thread.sleep(forTimeInterval: Double(index * 37 % 250) / 1000)
      XCTAssertFalse(try trial {}, "blink only, trial \(index)")
    }
    // Change the fixture's actual slider and colour swatch, outside the blink patch.
    for value in [1.0, 0.0] {
      Thread.sleep(forTimeInterval: ChangeEvidence.Envelope.window + 0.1)
      XCTAssertTrue(try trial {
        let (dial, _) = try AXDial.begin(slider)
        _ = try dial.set(value, live: slider)
        _ = try dial.end(live: slider)
      })
      XCTAssertEqual(slider.readNumber(), value)
    }
  }
}
#endif
