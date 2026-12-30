#if APEXDRIVER_PREVIEW && !APEX_NIGHTLY
import AppKit
import XCTest
@testable import SpikeCore
@testable import SpikeApp

final class FakeBackend: LiveBackend, @unchecked Sendable {
  var captureContinuity: UInt64? = 9
  var captureFrame: LiveCapture.ReadStamp? = .init(stream:UUID(),generation:1,revision:1,continuity:9)
  var repaint: (@Sendable (UInt64, UInt64) -> Void)?
  var duringRevalidation: (() -> Void)?
  var beforeEffect: (() -> Void)?
  var afterEffect: (() -> Void)?
  func onFrameChange(_ handler: @escaping @Sendable (UInt64, UInt64) -> Void) { repaint = handler }
  var delivered = [LiveAct]()
  var navigated = [String]()
  var navigationOutcome = BrowserNavigation.Outcome.accepted(frontmost: true)
  var beforeNavigation: (() -> Void)?
  func navigate(_ request: BrowserNavigation, guardOpen: () -> Bool) -> BrowserNavigation.Outcome {
    beforeNavigation?()
    guard guardOpen() else { return .refused }
    navigated.append(request.bundle + " " + (request.url?.absoluteString ?? "launch"))
    return navigationOutcome
  }
  var resolved: Result<AppDirectory.App, Refusal> = .failure(Refusal("app_not_found"))
  func resolveApp(_ name: String) -> Result<AppDirectory.App, Refusal> { resolved }
  var shownPage = LivePage(host: "www.youtube.com", loaded: true)
  func page() throws -> LivePage { shownPage }
  var result: Bool? = true
  var playerNeedsReveal = false
  var deliverError: Error?
  var revalidateError: Error?
  var bindError: Error?
  var dialCalls = 0
  var dialOps = [String]()
  var hints = [LiveTargetHint?]()
  var preserved = 0
  func preserveTarget() throws -> LiveTargetInfo {
    preserved += 1
    if let bindError { throw bindError }
    return LiveTargetInfo(app:"Calculator",windowTitle:"Calculator")
  }
  func bindTarget() throws -> LiveTargetInfo { try bindTarget(hint: nil) }
  func bindTarget(hint: LiveTargetHint?) throws -> LiveTargetInfo {
    hints.append(hint)
    if let bindError { throw bindError }
    return LiveTargetInfo(app: "Calculator", windowTitle: "Calculator")
  }
  /// When set, `observe` returns the real §3.2 projection (built and encoded like `LiveHelperBackend` does).
  var projection: ((UInt64) -> [String: Any])?
  var timing: [String: Any]?
  func observationTiming(for view: UInt64) -> [String: Any]? { timing }
  var imageSkip: String?
  func imageSkipReason(for view: UInt64) -> String? { imageSkip }
  var exactField: String?
  var duringNativeRead: (() -> Void)?
  var documentFront: Bool?
  var focusStream = true
  var promotedContinuity: UInt64 = 0
  func locateDocument(_ operation: LiveDocumentOperation, view: UInt64, from: UInt64?, exempt: [CGRect]) -> Bool? {
    documentFront
  }
  func observeTab(_ title: LiveTabTitle, view: UInt64, from: UInt64?, exempt: [CGRect]) -> String? { exactField }
  func observeItem(_ item: LiveItemRequest, view: UInt64, from: UInt64?, exempt: [CGRect]) -> String? { exactField }
  func documentReady(_ operation: LiveDocumentOperation, view: UInt64, from: UInt64?) -> Bool { exactField != nil }
  func observeResult(view: UInt64, position: UInt64, submittedFrom: UInt64?, from: UInt64?, exempt: [CGRect]) throws -> (String,[String:Any])? {
    try observeNative(view:view,kind:submittedFrom == nil ? "result_link" : "search_video",from:from,exempt:exempt)
  }
  func observeNative(view: UInt64, kind: String, from: UInt64?, exempt: [CGRect]) throws -> (String, [String: Any])? {
    guard let exactField else { return nil }
    duringNativeRead?()
    return (exactField, ["view": view, "image": NSNull(), "withheld": NSNull()])
  }
  func observe(view: UInt64, detail: String, crop: [Int]?, exempt: [CGRect]) throws -> [String: Any] {
    projection?(view) ?? ["view": view, "withheld": NSNull()]
  }
  var exempt = [CGRect]()
  var aborts = 0, closes = 0
  var windowChecks = 0, refChecks = 0
  var documentChecks = 0
  func revalidateDocumentReturn(view: UInt64, exempt: [CGRect]) throws {
    documentChecks += 1
    guard exactField != nil else { throw Refusal("stale") }
    try revalidateWindow(view:view,exempt:exempt)
  }
  func revalidateWindow(view: UInt64, exempt: [CGRect]) throws {
    windowChecks += 1
    duringRevalidation?()
    if let revalidateError { throw revalidateError }
  }
  func revalidate(view: UInt64, ref: String, exempt: [CGRect]) throws {
    refChecks += 1; self.exempt = exempt
    duringRevalidation?()
    if let revalidateError { throw revalidateError }
  }
  var beforeClickCheck: (() throws -> Void)?
  var queryChecks = 0
  var rejectQuery = false
  func revalidateQuery(view: UInt64, ref: String, exempt: [CGRect], check: () throws -> Void) throws {
    queryChecks += 1
    try check()
    if rejectQuery { throw Refusal("content_changed") }
    try revalidate(view:view,ref:ref,exempt:exempt)
  }
  var resultChecks = [UInt64]()
  var rejectResult = false
  func revalidateResult(view: UInt64, ref: String, position: UInt64, exempt: [CGRect]) throws {
    resultChecks.append(position)
    guard !rejectResult else { throw Refusal("content_changed") }
    try revalidateClick(view:view,ref:ref,exempt:exempt)
  }
  var searchChecks = 0
  func revalidateSearch(view: UInt64, ref: String, exempt: [CGRect]) throws {
    searchChecks += 1
    try revalidateClick(view:view,ref:ref,exempt:exempt)
  }
  func revalidateClick(view: UInt64, ref: String, exempt: [CGRect]) throws {
    try beforeClickCheck?()
    try revalidate(view: view, ref: ref, exempt: exempt)
  }
  var reads = true
  var reread = [String]()
  func stillReads(view: UInt64, ref: String) -> Bool { reread.append(ref); return reads }
  var atChecks = [[Int]]()
  var atRefs = [String]()
  func revalidateAt(view: UInt64, at: [Int], ref: String, exempt: [CGRect]) throws {
    atChecks.append(at)
    atRefs.append(ref)
    if let revalidateError { throw revalidateError }
  }
  func abortDial() { aborts += 1 }
  func close() { closes += 1 }
  var titleEvidence: (String,UInt64)?
  func takeMatchingTitle(id:String,view:UInt64) -> Bool {
    defer { titleEvidence = nil }
    return titleEvidence?.0 == id && titleEvidence?.1 == view
  }
  func deliver(_ act: LiveAct, view: UInt64, id: String, checkDelivery: (_ sent: Bool) throws -> Void) throws -> Bool? {
    try checkDelivery(false)
    if let deliverError { throw deliverError }
    beforeEffect?()
    try checkDelivery(false)
    delivered.append(act)
    if let afterEffect { afterEffect(); try checkDelivery(true) }
    if case .document(let operation) = act, operation.kind.rawValue == "focus", focusStream {
      captureContinuity = promotedContinuity
      repaint?(2,1)
    }
    return result
  }
  func dial(view: UInt64, ref: String, op: String, value: Double?) throws -> (value: Double, min: Double, max: Double) {
    dialCalls += 1
    dialOps.append(op)
    return (0.5, 0, 1)
  }
}

final class FakeCapture: LiveCueCapturing, @unchecked Sendable {
  var handler: (@Sendable (LiveCueKey) -> Bool)?
  var beforeInstall: (() -> Void)?
  var afterInstall: (() -> Void)?
  var starts = 0, stops = 0
  var canStart = true
  func start(serial: Int, _ handler: @escaping @Sendable (LiveCueKey) -> Bool) -> Bool {
    starts += 1
    guard canStart else { return false }
    beforeInstall?()
    self.handler = handler
    afterInstall?()
    return true
  }
  func stop(through serial: Int) { stops += 1; handler = nil }
}

final class LiveSessionTests: XCTestCase {
  let session = String(repeating: "a", count: 64)
  let action1 = String(repeating: "1", count: 32)
  let action2 = String(repeating: "2", count: 32)
  var backend = FakeBackend()
  var capture = FakeCapture()
  var sent = [[String: Any]]()
  var ended = 0, escapes = 0
  var keysUp = true
  let sink = NSLock()
  var live: LiveSession!
  var nextID = 2

  override func setUp() { resetSession(nil) }

  private func resetSession(_ clock: PaintClock?, gap: TimeInterval = 0) {
    backend = FakeBackend(); capture = FakeCapture(); sent = []; ended = 0; escapes = 0; keysUp = true; nextID = 2; autoApprove = true
    var config = LiveSession.Config()
    config.releaseTimeout = 0.05; config.releasePoll = 0.005; config.questionGap = gap
    if let clock {
      config.uptime = { clock.time }
      config.sleep = { clock.advance($0) }
    }
    config.keysUp = { [unowned self] in keysUp }
    live = LiveSession(session: session, backend: backend, capture: capture, config: config,
      send: { [unowned self] in sink.lock(); sent.append($0); sink.unlock() },
      onEscape: { [unowned self] in sink.lock(); escapes += 1; sink.unlock() },
      onEnd: { [unowned self] in sink.lock(); ended += 1; sink.unlock() })
  }

  private func drain() { live.actionQueue.sync {}; live.notifyQueue.sync {} }
  private func line(_ method: String, _ extra: [String: Any] = [:], id: Int? = nil, session: String? = nil) -> Data {
    var params = extra; params["session"] = session ?? self.session
    let object: [String: Any] = ["jsonrpc": "2.0", "id": id ?? nextID, "method": method, "params": params]
    if id == nil { nextID += 1 }
    return try! JSONSerialization.data(withJSONObject: object)
  }
  @discardableResult private func call(_ method: String, _ extra: [String: Any] = [:]) -> [String: Any]? {
    sink.lock(); let before = sent.count; sink.unlock()
    let request = nextID
    live.receive(line(method, extra))
    drain()
    sink.lock(); defer { sink.unlock() }
    // A frame notice from the new window can race the action reply.
    return sent.dropFirst(before).last { $0["id"] as? Int == request }
  }
  private func result(_ r: [String: Any]?) -> [String: Any] { (r?["result"] as? [String: Any]) ?? [:] }
  private func error(_ r: [String: Any]?) -> String? { (r?["error"] as? [String: Any])?["message"] as? String }

  private func binding(gen: Int = 1, intent: Int = 1, view: Int = 1, id: String? = nil) -> [String: Any] {
    ["owner": ["kind": "driver_session", "session": session], "planning_generation": gen, "intent_revision": intent,
     "view": view, "action_id": id ?? action1]
  }
  /// What the person's ⌘↵ does: cue pending, approve key, keys already up.
  private func approve(_ id: String) {
    call("driver/cue", ["action_id": id, "pending": true])
    _ = capture.handler?(.approve)
    drain()
  }
  var autoApprove = true
  private func act(_ proposal: [String: Any], value: String? = nil, gen: Int = 1, intent: Int = 1, view: Int = 1, id: String? = nil,
    into: String? = nil, arm: Bool = false) -> [String: Any] {
    if autoApprove, ["click", "scroll", "replace_field", "type_text", "press_key"].contains(proposal["verb"] as? String) { approve(id ?? action1) }
    var p: [String: Any] = ["binding": binding(gen: gen, intent: intent, view: view, id: id), "proposal": proposal]
    if let value { p["value"] = value }
    if let into { p["into"] = into }
    if arm { p["arm"] = true }
    return result(call("driver/act", p))
  }
  private let click: [String: Any] = ["verb": "click", "view": 1, "ref": "e1"]
  /// bound + observed view 1 + fence open at generation 1
  private func ready() {
    XCTAssertEqual(result(call("driver/target"))["bound"] as? Bool, true)
    XCTAssertNotNil(call("driver/observe", ["view": 1, "detail": "ax"])?["result"])
    XCTAssertEqual(result(call("driver/fence", ["open": true, "planning_generation": 1]))["open"] as? Bool, true)
  }

  private func expectFrameStale(_ receipt: [String: Any]) {
    XCTAssertEqual(receipt["status"] as? String, "stale")
    XCTAssertEqual(receipt["detail"] as? String, "frame_changed")
    XCTAssertEqual(receipt["effects"] as? Int, 0)
    XCTAssertFalse(live.isFenceOpen)
  }

  func testVisualTimingOnlyOnRequestedUnwithheldOrdinaryObservations() {
    ready()
    backend.timing = ["source":"stream_ocr", "view":3, "display_age_ms":37, "reused":false]
    let ordinary = result(call("driver/observe", ["view":2, "detail":"ax"]))
    XCTAssertNil(ordinary["visual_timing"])
    func read(_ view: Int, _ options: [String: Any] = [:]) -> [String: Any] {
      var p: [String: Any] = ["view":view, "detail":"ax", "visual_timing":true, "planning_generation":1]
      p.merge(options) { _, new in new }
      return result(call("driver/observe", p))
    }
    let measured = read(3)["visual_timing"] as? [String: Any]
    XCTAssertEqual(measured?["display_age_ms"] as? Int, 37)
    XCTAssertNil(read(4)["visual_timing"])
    backend.projection = { ["view":$0, "withheld":"occluded"] }
    backend.timing?["view"] = 5
    XCTAssertNil(read(5)["visual_timing"])
    backend.timing?["view"] = 6
    backend.exactField = "e1"
    let native = read(6, ["native_action":"insert"])
    XCTAssertEqual(native["native_kind"] as? String, "insert")
    XCTAssertNil(native["visual_timing"])
    backend.exactField = nil
    backend.projection = nil
    backend.timing?["view"] = 7
    XCTAssertNil(read(7, ["visual_timing":1])["visual_timing"])
  }

  func testImageSkipReasonRequiresTimingAndAnUnwithheldMissingImageOnThisView() {
    ready()
    backend.imageSkip = "timeout"
    backend.projection = { ["view":$0, "withheld":NSNull(), "image":NSNull()] }
    func read(_ view: Int, _ detail: String = "ax+safe-image-v1", timing: Bool = true) -> [String: Any] {
      result(call("driver/observe", ["view":view, "detail":detail, "visual_timing":timing, "planning_generation":1]))
    }
    let skipped = read(2)
    XCTAssertNil(skipped["visual_timing"])
    XCTAssertEqual(skipped["image_skip_reason"] as? String, "timeout")
    XCTAssertNil(read(3, timing:false)["image_skip_reason"])
    XCTAssertNil(read(4, "ax")["image_skip_reason"])
    backend.projection = { ["view":$0, "withheld":"occluded", "image":NSNull()] }
    XCTAssertNil(read(5)["image_skip_reason"])
    backend.projection = { ["view":$0, "withheld":NSNull(), "image":["format":"jpeg"]] }
    XCTAssertNil(read(6)["image_skip_reason"])
    backend.projection = { ["view":$0 - 1, "withheld":NSNull(), "image":NSNull()] }
    XCTAssertNil(read(7)["image_skip_reason"])
    backend.imageSkip = "unexpected message"
    backend.projection = { ["view":$0, "withheld":NSNull(), "image":NSNull()] }
    XCTAssertNil(read(8)["image_skip_reason"])
  }

  func testFrameGuardPrecedesNoticeDeliveryAndRecoversOnlyOnFreshObservation() {
    ready()
    approve(action1)
    live.notifyQueue.suspend()
    do {
      defer { live.notifyQueue.resume(); drain() }
      backend.repaint?(1, 1)
      live.receive(line("driver/act", ["binding": binding(), "proposal": click]))
      live.actionQueue.sync {}
      XCTAssertFalse(sent.contains { $0["method"] as? String == "driver/frame" })
      expectFrameStale(result(sent.last))
      XCTAssertEqual(backend.refChecks, 0)
      XCTAssertTrue(backend.delivered.isEmpty)
    }
    XCTAssertEqual(sent.last?["method"] as? String, "driver/frame")
    call("driver/fence", ["open": true, "planning_generation": 1])
    autoApprove = false
    XCTAssertEqual(act(click)["detail"] as? String, "action_replayed")
    XCTAssertEqual(act(click, id: action2)["detail"] as? String, "not_approved")
    autoApprove = true
    expectFrameStale(act(click, id: action2))
    call("driver/observe", ["view": 2, "detail": "ax"])
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(["verb": "click", "view": 2, "ref": "e1"], view: 2, id: action3)["status"] as? String, "verified")
    XCTAssertEqual(backend.delivered, [.click(ref: "e1")])
  }

  func testFrameGuardStartsBeforeReadingTheWindow() {
    call("driver/target")
    backend.projection = { [weak backend] view in
      backend?.repaint?(1, 1)
      return ["view": view, "withheld": NSNull()]
    }
    call("driver/observe", ["view": 1, "detail": "ax"])
    call("driver/fence", ["open": true, "planning_generation": 1, "autopilot": true])
    autoApprove = false
    expectFrameStale(act(["verb": "press_key", "view": 1, "keys": "tab"]))
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testFrameGuardChecksAgainAfterRevalidation() {
    backend.repaint?(1, 77)
    drain()
    ready()
    approve(action1)
    backend.duringRevalidation = { [weak backend] in backend?.repaint?(2, 1) }
    let id = nextID
    live.receive(line("driver/act", ["binding": binding(), "proposal": click]))
    drain()
    expectFrameStale(result(sent.first { $0["id"] as? Int == id }))
    XCTAssertEqual(backend.refChecks, 1)
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testClickRejectsProducerChangeBeforeRepaintNotification() {
    ready()
    backend.beforeEffect = { [weak backend] in
      guard let stamp = backend?.captureFrame else { return }
      backend?.captureFrame = .init(stream:stamp.stream,generation:stamp.generation,
        revision:stamp.revision+1,continuity:stamp.continuity)
    }
    expectFrameStale(act(click))
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testFrameGuardCatchesARepaintDuringDeliveryBeforeTheFirstPost() {
    ready()
    approve(action1)
    backend.beforeEffect = { [weak backend] in backend?.repaint?(1, 1) }
    let id = nextID
    let key = ["verb": "press_key", "view": 1, "keys": "tab"] as [String: Any]
    live.receive(line("driver/act", ["binding": binding(), "proposal": key]))
    drain()
    expectFrameStale(result(sent.first { $0["id"] as? Int == id }))
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testFrameGuardIgnoresDuplicatesAndEarlierGenerations() {
    backend.repaint?(2, 7)
    drain()
    ready()
    backend.repaint?(2, 7)
    backend.repaint?(2, 6)
    backend.repaint?(1, 99)
    drain()
    XCTAssertEqual(sent.filter { $0["method"] as? String == "driver/frame" }.count, 1)
    XCTAssertEqual(act(click)["status"] as? String, "verified")
    XCTAssertEqual(backend.delivered, [.click(ref: "e1")])
  }

  func testFrameGuardDoesNotTreatAnEditsOwnRepaintAsUndelivered() {
    ready()
    approve(action1)
    backend.afterEffect = { [weak backend] in backend?.repaint?(1, 1) }
    let id = nextID
    live.receive(line("driver/act", ["binding": binding(), "proposal": typing, "arm": true, "value": "hello"]))
    drain()
    let receipt = result(sent.first { $0["id"] as? Int == id })
    XCTAssertEqual(receipt["status"] as? String, "verified")
    XCTAssertEqual(receipt["effects"] as? Int, 1)
    backend.afterEffect = nil
    call("driver/observe", ["view": 2, "detail": "ax"])
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(["verb": "press_key", "view": 2, "keys": "return"], view: 2, id: action2)["status"] as? String, "verified")
    XCTAssertEqual(backend.delivered.count, 2)
  }

  private var navBinding: [String: Any] {
    ["planning_generation": 1, "intent_revision": 1, "action_id": action1]
  }

  private func browserCue() {
    call("driver/fence", ["open": false, "planning_generation": 1, "intent_revision": 1])
    let nav: [String: Any] = ["browser": "Brave", "url": "https://youtube.com/", "planning_generation": 1, "intent_revision": 1]
    XCTAssertEqual(result(call("driver/cue", ["pending": true, "action_id": action1, "navigation": nav]))["pending"] as? Bool, true)
  }

  func testBrowserAutopilotAuthorizesOnlyThePreparedRequestWithoutInputOrTap() {
    call("driver/fence", ["open": false, "planning_generation": 1, "intent_revision": 1])
    let nav: [String: Any] = ["browser": "Brave", "url": "https://youtube.com/", "planning_generation": 1, "intent_revision": 1]
    XCTAssertEqual(result(call("driver/cue", ["pending": true, "autopilot": true, "action_id": action1, "navigation": nav]))["prepared"] as? Bool, true)
    XCTAssertEqual(capture.starts, 0)
    XCTAssertFalse(live.isFenceOpen)
    XCTAssertEqual(result(call("driver/navigate", navBinding))["accepted"] as? Bool, true)
    XCTAssertEqual(error(call("driver/navigate", navBinding)), "not_allowed")
    XCTAssertEqual(backend.navigated, ["com.brave.Browser https://youtube.com/"])
  }

  func testAppLaunchAutopilotOpensOnlyThatAppOnceWithoutInput() {
    call("driver/fence", ["open": false, "planning_generation": 1, "intent_revision": 1])
    let open: [String: Any] = ["app_bundle": "com.apple.TextEdit", "planning_generation": 1, "intent_revision": 1]
    XCTAssertEqual(result(call("driver/cue", ["pending": true, "autopilot": true, "action_id": action1, "navigation": open]))["prepared"] as? Bool, true)
    XCTAssertEqual(capture.starts, 0)
    XCTAssertFalse(live.isFenceOpen)
    XCTAssertEqual(result(call("driver/navigate", navBinding))["accepted"] as? Bool, true)
    XCTAssertEqual(error(call("driver/navigate", navBinding)), "not_allowed")
    XCTAssertEqual(backend.navigated, ["com.apple.TextEdit launch"])
  }

  /// "Switch to Apex Deck" brings Deck forward like any other app (it was refused until 2026-12-18).
  func testAppLaunchCanOpenApexDeck() {
    call("driver/fence", ["open": false, "planning_generation": 1, "intent_revision": 1])
    let open: [String: Any] = ["app_bundle": "dev.apexdeck.app", "planning_generation": 1, "intent_revision": 1]
    XCTAssertEqual(result(call("driver/cue", ["pending": true, "autopilot": true, "action_id": action1, "navigation": open]))["prepared"] as? Bool, true)
    XCTAssertEqual(result(call("driver/navigate", navBinding))["accepted"] as? Bool, true)
    XCTAssertEqual(backend.navigated, ["dev.apexdeck.app launch"])
  }

  func testAppLaunchRefusesTheDriverSecuritySurfacesAndMixedFields() {
    call("driver/fence", ["open": false, "planning_generation": 1, "intent_revision": 1])
    for fields: [String: Any] in [
      ["app_bundle": "dev.apexdeck.driver"], ["app_bundle": "dev.apexdeck.driver.dev"],
      ["app_bundle": "dev.apexdeck.unified-computer-use"], ["app_bundle": "com.apple.keychainaccess"], ["app_bundle": "com.apple.Passwords"],
      ["app_bundle": "com.apple.TextEdit", "url": "https://youtube.com/"], ["app_bundle": ""],
    ] {
      var f = fields; f["planning_generation"] = 1; f["intent_revision"] = 1
      XCTAssertEqual(error(call("driver/cue", ["pending": true, "autopilot": true, "action_id": action1, "navigation": f])), "not_allowed", "\(fields)")
    }
    XCTAssertTrue(backend.navigated.isEmpty)
  }

  private func refusal(_ r: Result<AppDirectory.App, Refusal>) -> String? {
    if case .failure(let e) = r { return e.code }
    return nil
  }

  func testAppDirectoryMatchesSpokenNames() {
    let apps = [
      AppDirectory.App(name: "Brave Browser", bundle: "com.brave.Browser"),
      AppDirectory.App(name: "System Settings", bundle: "com.apple.systempreferences"),
      AppDirectory.App(name: "TextEdit", bundle: "com.apple.TextEdit"),
      AppDirectory.App(name: "Google Chrome", bundle: "com.google.Chrome"),
      AppDirectory.App(name: "Microsoft Word", bundle: "com.microsoft.Word"),
      AppDirectory.App(name: "Microsoft Excel", bundle: "com.microsoft.Excel"),
    ]
    XCTAssertEqual(AppDirectory.choose("brave", apps: apps)?.bundle, "com.brave.Browser")
    XCTAssertEqual(AppDirectory.choose("brave browser", apps: apps)?.bundle, "com.brave.Browser")
    XCTAssertEqual(AppDirectory.choose("settings", apps: apps)?.bundle, "com.apple.systempreferences")
    XCTAssertEqual(AppDirectory.choose("textedit", apps: apps)?.bundle, "com.apple.TextEdit")
    XCTAssertEqual(AppDirectory.choose("chrome", apps: apps)?.bundle, "com.google.Chrome")
    XCTAssertEqual(AppDirectory.choose("word", apps: apps)?.bundle, "com.microsoft.Word")
    XCTAssertNil(AppDirectory.choose("microsoft", apps: apps)) // two apps: ambiguous
    XCTAssertNil(AppDirectory.choose("the file menu", apps: apps))
    // Same name, two different apps: refuse rather than pick by list order. Same app twice is fine.
    let twins = apps + [AppDirectory.App(name: "TextEdit", bundle: "com.example.FakeTextEdit"),
      AppDirectory.App(name: "Brave Browser", bundle: "com.brave.Browser")]
    XCTAssertNil(AppDirectory.choose("textedit", apps: twins))
    XCTAssertEqual(refusal(AppDirectory.pick("textedit", apps: twins)), "app_ambiguous")
    XCTAssertEqual(refusal(AppDirectory.pick("microsoft", apps: apps)), "app_ambiguous")
    XCTAssertEqual(refusal(AppDirectory.pick("the file menu", apps: apps)), "app_not_found")
    XCTAssertEqual(AppDirectory.choose("brave", apps: twins)?.bundle, "com.brave.Browser")
  }

  func testAnAppIsFoundWithANumberInItsName() {
    let apps = [
      AppDirectory.App(name: "1Password", bundle: "com.1password.1password"),
      AppDirectory.App(name: "Things3", bundle: "com.culturedcode.ThingsMac"),
      AppDirectory.App(name: "Adobe Photoshop 2026", bundle: "com.adobe.Photoshop"),
      AppDirectory.App(name: "Blender 4.2", bundle: "org.blenderfoundation.blender"),
      AppDirectory.App(name: "Affinity Photo 2", bundle: "com.seriflabs.affinityphoto2"),
      AppDirectory.App(name: "Affinity Designer 2", bundle: "com.seriflabs.affinitydesigner2"),
    ]
    for (said, bundle) in [("1Password", "com.1password.1password"), ("one password", "com.1password.1password"), ("1 password", "com.1password.1password"),
      ("things", "com.culturedcode.ThingsMac"), ("things 3", "com.culturedcode.ThingsMac"), ("photoshop", "com.adobe.Photoshop"),
      ("adobe photoshop", "com.adobe.Photoshop"), ("blender", "org.blenderfoundation.blender"), ("affinity photo", "com.seriflabs.affinityphoto2")] {
      XCTAssertEqual(AppDirectory.choose(said, apps: apps)?.bundle, bundle, said)
    }
    XCTAssertEqual(refusal(AppDirectory.pick("affinity", apps: apps)), "app_ambiguous")
    XCTAssertEqual(refusal(AppDirectory.pick("thing", apps: apps)), "app_not_found")
    XCTAssertEqual(refusal(AppDirectory.pick("2026", apps: apps)), "app_not_found")
  }

  func testAppsOneFolderDownAreFoundAndUninstallersAreNot() throws {
    let fm = FileManager.default
    let root = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
    defer { try? fm.removeItem(at: root) }
    for path in ["Notes.app", "Adobe Photoshop 2026/Adobe Photoshop 2026.app", "Adobe Photoshop 2026/Uninstall Adobe Photoshop 2026.app",
      "Suite/Deep/Hidden Tool.app", "Notes.app/Contents/Helper.app"] {
      try fm.createDirectory(at: root.appendingPathComponent(path), withIntermediateDirectories: true)
    }
    try fm.createSymbolicLink(at: root.appendingPathComponent("Elsewhere"), withDestinationURL: root.appendingPathComponent("Suite/Deep"))
    XCTAssertEqual(Set(AppDirectory.apps(in: root).map(\.lastPathComponent)), ["Notes.app", "Adobe Photoshop 2026.app"])
  }

  func testResolveAppIsAllowedOnTheWire() {
    backend.resolved = .success(AppDirectory.App(name: "Brave Browser", bundle: "com.brave.Browser"))
    let reply = result(call("driver/resolve_app", ["name": "brave"]))
    XCTAssertEqual(reply["bundle_id"] as? String, "com.brave.Browser")
    XCTAssertEqual(ended, 0)
    backend.resolved = .failure(Refusal("app_not_found"))
    XCTAssertEqual(error(call("driver/resolve_app", ["name": "nothing"])), "app_not_found")
    XCTAssertEqual(ended, 0)
  }

  /// The Host's check after a browser handoff (review of d4c0365a): read-only, a bound window only, and only ever
  /// a plain host name, never the rest of the address.
  func testPageIsReadOnlyAndNeedsABoundWindow() {
    XCTAssertEqual(error(call("driver/page")), "not_allowed", "nothing bound yet")
    XCTAssertEqual(ended, 0)
    _ = call("driver/target")
    let reply = result(call("driver/page"))
    XCTAssertEqual(reply["host"] as? String, "www.youtube.com")
    XCTAssertEqual(reply["loaded"] as? Bool, true)
    XCTAssertTrue(reply["revision"] is NSNull)
    backend.shownPage = LivePage(host: "example.org", loaded: true, revision: 2)
    let updated = result(call("driver/page"))
    XCTAssertEqual(Set(updated.keys), ["host", "loaded", "revision"])
    let wire = try? JSONSerialization.data(withJSONObject: updated)
    let decoded = wire.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
    XCTAssertEqual(decoded?["revision"] as? Int, 2)
    backend.shownPage = LivePage(host: "example.org", loaded: true, revision: 0)
    XCTAssertTrue(result(call("driver/page"))["revision"] is NSNull)
    backend.shownPage = LivePage(host: "WWW.Example.ORG", loaded: nil)
    let unsure = result(call("driver/page"))
    XCTAssertEqual(unsure["host"] as? String, "www.example.org")
    XCTAssertTrue(unsure["loaded"] is NSNull)
    backend.shownPage = LivePage(host: nil, loaded: false)
    XCTAssertTrue(result(call("driver/page"))["host"] is NSNull)
    backend.shownPage = LivePage(host: "evil.example/path?q=secret", loaded: true, revision: 3)
    let invalid = result(call("driver/page"))
    XCTAssertTrue(invalid["host"] is NSNull, "anything but a host name is dropped")
    XCTAssertTrue(invalid["revision"] is NSNull)
    XCTAssertTrue(backend.delivered.isEmpty)
    XCTAssertEqual(ended, 0)
  }

  func testPageRevisionIgnoresFragmentsAndInvalidReadsAndResetsOnRebind() {
    let tracker = LivePageTracker()
    let first = URL(string: "https://example.org/path?q=first")
    XCTAssertEqual(tracker.revision(first), 1)
    XCTAssertEqual(tracker.revision(URL(string: "https://example.org/path?q=first#section")), 1)
    XCTAssertNil(tracker.revision(nil))
    for url in ["file:///tmp/example", "brave://settings", "about:blank", "data:text/plain,example",
                "javascript:void(0)", "https://user@example.org/", "https://:word@example.org/", "https:///a"] {
      XCTAssertNil(tracker.revision(URL(string: url)), url)
    }
    XCTAssertEqual(tracker.revision(first), 1)
    XCTAssertEqual(tracker.revision(URL(string: "https://example.org/path?q=second")), 2)
    XCTAssertEqual(tracker.revision(URL(string: "https://example.org/another")), 3)
    XCTAssertEqual(tracker.revision(first), 4)
    tracker.reset()
    XCTAssertEqual(tracker.revision(first), 1)
    tracker.reset(closing: true)
    XCTAssertNil(tracker.revision(first))
  }

  func testPageRevisionRequiresOneTopLevelWebAreaAndIgnoresEmbeddedFrames() {
    let web: Set = [2, 3, 4]
    let page = LivePageTracker.document(0, isWebArea: web.contains) { node in
      XCTAssertNotEqual(node, 2, "a page's own frames are never traversed")
      return [0: [1], 1: [0, 2], 2: [3]][node] ?? []
    }
    XCTAssertEqual(page.first, 2)
    XCTAssertTrue(page.unique)
    XCTAssertFalse(LivePageTracker.document(0, isWebArea: web.contains) { _ in [2, 4] }.unique)
    XCTAssertFalse(LivePageTracker.document(0, isWebArea: web.contains) { _ in [] }.unique)
    XCTAssertFalse(LivePageTracker.document(0, isWebArea: web.contains) { $0 == 0 ? [2, 5] : [$0 + 1] }.unique)
    XCTAssertFalse(LivePageTracker.document(0, isWebArea: web.contains) { $0 == 0 ? [2, 5] : nil }.unique)
    XCTAssertFalse(LivePageTracker.document(0, isWebArea: { $0 == 5 ? nil : web.contains($0) }) { _ in [2, 5] }.unique)
  }

  func testBrowserHandoffRequiresOneMatchingApprovalWithoutAWindow() {
    backend.bindError = Refusal("target_unavailable")
    XCTAssertEqual(error(call("driver/target")), "target_unavailable")
    browserCue()
    XCTAssertFalse(live.isFenceOpen)
    XCTAssertTrue(backend.navigated.isEmpty)
    _ = capture.handler?(.approve); drain()
    let reply = result(call("driver/navigate", navBinding))
    XCTAssertEqual(reply["accepted"] as? Bool, true)
    XCTAssertEqual(reply["frontmost"] as? Bool, true)
    XCTAssertEqual(error(call("driver/navigate", navBinding)), "not_allowed")
    XCTAssertEqual(backend.navigated, ["com.brave.Browser https://youtube.com/"])
    XCTAssertTrue(backend.delivered.isEmpty)
    XCTAssertFalse(live.isFenceOpen)
  }

  func testBackgroundHandoffIsReportedAndConsumesApproval() {
    backend.navigationOutcome = .accepted(frontmost: false)
    browserCue()
    _ = capture.handler?(.approve); drain()
    let reply = result(call("driver/navigate", navBinding))
    XCTAssertEqual(reply["accepted"] as? Bool, true)
    XCTAssertEqual(reply["frontmost"] as? Bool, false)
    XCTAssertEqual(error(call("driver/navigate", navBinding)), "not_allowed")
    XCTAssertFalse(live.isFenceOpen)
  }

  func testBrowserFocusRequiresLiveApprovalAndObservedForeground() {
    var attempts = 0
    var allowed = false
    func focus() -> BrowserNavigation.Outcome {
      BrowserNavigation.focus(guardOpen: { allowed }, isFront: { false }, requestFocus: {
        attempts += 1
        allowed = false
      })
    }
    XCTAssertEqual(focus(), .uncertain)
    XCTAssertEqual(attempts, 0)
    allowed = true
    XCTAssertEqual(focus(), .uncertain)
    XCTAssertEqual(attempts, 1)
    var front = false
    XCTAssertEqual(BrowserNavigation.focus(guardOpen: { true }, isFront: { front }, requestFocus: {
      front = true
    }), .accepted(frontmost: true))
    XCTAssertEqual(BrowserNavigation.focus(guardOpen: { true }, isFront: { true }, requestFocus: {
      XCTFail("Already in front")
    }), .accepted(frontmost: true))
  }

  func testBrowserHandoffCannotSpendAnotherApprovalOrSurviveInterruption() {
    for fault in ["id", "revision", "generation", "takeover", "pause", "decline", "not_approved", "stop", "late_takeover"] {
      setUp()
      browserCue()
      if fault != "not_approved" { _ = capture.handler?(fault == "decline" ? .decline : .approve); drain() }
      var binding = navBinding
      switch fault {
      case "id": binding["action_id"] = action2
      case "revision": binding["intent_revision"] = 2
      case "generation": binding["planning_generation"] = 2
      case "takeover": live.human(LiveHumanEvent(kind: .pointerMove))
      case "late_takeover": backend.beforeNavigation = { [weak self] in self?.live.human(LiveHumanEvent(kind: .pointerMove)) }
      case "pause": call("driver/fence", ["open": false, "planning_generation": 2])
      case "stop": live.shutdown()
      default: break
      }
      call("driver/navigate", binding)
      XCTAssertTrue(backend.navigated.isEmpty, fault)
    }
  }

  func testInvalidatedBrowserCueNeverApprovesOrdinaryInput() {
    ready(); autoApprove = false
    browserCue()
    call("driver/fence", ["open": false, "planning_generation": 2, "intent_revision": 1])
    _ = capture.handler?(.approve); drain()
    call("driver/fence", ["open": true, "planning_generation": 2, "intent_revision": 1])
    XCTAssertNotEqual(act(click, gen: 2)["status"] as? String, "verified")
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testBrowserDestinationsAreValidatedAgainByHelper() {
    for address in ["file:///tmp/test", "javascript:alert(1)", "https://user@site.com/", "https://a.com:99/",
                    "https://a.com\\@b.com/", "https://127.0.0.1/", "https://site.com/\n", "https://user:pass@site.com/"] {
      XCTAssertNil(BrowserNavigation(browser: "Brave", address: address), address)
    }
    XCTAssertNil(BrowserNavigation(browser: "Terminal", address: "https://example.org/"))
  }

  // MARK: channel rules
  func testBadSessionIdSequenceOrMethodEndsTheReservation() {
    live.receive(line("driver/target", session: other())); XCTAssertEqual(ended, 1)
    live.receive(line("driver/target", id: 7)); XCTAssertEqual(ended, 2)
    live.receive(line("driver/nope")); XCTAssertEqual(ended, 3)
    live.receive(Data("not json".utf8)); XCTAssertEqual(ended, 4)
    live.receive(Data(repeating: 32, count: LiveSession.maxRequestLine + 1)); XCTAssertEqual(ended, 5)
  }
  private func other() -> String { String(repeating: "b", count: 64) }

  func testIdsMustStartAtTwoAndNeverRepeat() {
    live.receive(line("driver/target", id: 1)); XCTAssertEqual(ended, 1)
    setUp()
    XCTAssertEqual(result(call("driver/target"))["bound"] as? Bool, true)
    live.receive(line("driver/target", id: 2)); XCTAssertEqual(ended, 1)
  }

  func testTargetRefusalIsAnErrorAndAGoalMayAskAgain() {
    backend.bindError = Refusal("target_unavailable")
    XCTAssertEqual(error(call("driver/target")), "target_unavailable")
    backend.bindError = nil
    XCTAssertEqual(result(call("driver/target"))["bound"] as? Bool, true)
    XCTAssertEqual(ended, 0)
  }

  /// Each goal binds the app the person was in: the hint reaches the backend, and a re-bind drops
  /// the old fence so nothing opened for the previous window can reach the new one.
  func testRetargetPassesTheHintAndClosesTheOldFence() {
    ready()
    XCTAssertTrue(live.isFenceOpen)
    let reply = result(call("driver/target", ["pid": 77, "bundle_id": "com.apple.systempreferences", "window": 5]))
    XCTAssertEqual(reply["bound"] as? Bool, true)
    XCTAssertEqual(backend.hints, [nil, LiveTargetHint(pid: 77, bundle: "com.apple.systempreferences", windowID: 5)])
    XCTAssertFalse(live.isFenceOpen)
    // A refused re-bind leaves the session unbound.
    backend.bindError = Refusal("target_refused")
    XCTAssertEqual(error(call("driver/target", ["pid": 1, "bundle_id": "dev.apexdeck.driver"])), "target_refused")
    XCTAssertEqual(error(call("driver/observe", ["view": 9, "detail": "ax"])), "target_unavailable")
    XCTAssertEqual(ended, 0)
  }

  func testMalformedHintEndsTheReservation() {
    XCTAssertNil(call("driver/target", ["pid": 0, "bundle_id": "com.apple.Safari"])); XCTAssertEqual(ended, 1)
    setUp()
    XCTAssertNil(call("driver/target", ["pid": 5])); XCTAssertEqual(ended, 1)
  }

  func testPreservingAnUnhintedTargetNeverPicksANewWindow() {
    XCTAssertEqual(error(call("driver/target",["preserve_window":true])),"target_unavailable")
    XCTAssertTrue(backend.hints.isEmpty)
    ready()
    XCTAssertTrue(live.isFenceOpen)
    let reply = result(call("driver/target",["preserve_window":true]))
    XCTAssertEqual(reply["preserved"] as? Bool,true)
    XCTAssertFalse(live.isFenceOpen)
    XCTAssertEqual(backend.hints,[nil])
    XCTAssertEqual(backend.preserved,1)
    backend.bindError = Refusal("target_gone")
    XCTAssertEqual(error(call("driver/target",["preserve_window":true])),"target_gone")
    XCTAssertEqual(error(call("driver/observe",["view":9,"detail":"ax"])),"target_unavailable")
    XCTAssertEqual(backend.preserved,2)
    XCTAssertEqual(backend.hints,[nil])
  }

  func testCannotMixPreservationAndExplicitRetargeting() {
    ready()
    XCTAssertNil(call("driver/target",["preserve_window":true,"pid":10,"bundle_id":"com.apple.TextEdit"]))
    XCTAssertEqual(ended,1)
    XCTAssertEqual(backend.hints,[nil])
  }

  /// Review finding (Negron #4): a refused bind must leave the session unbound, so a later
  /// fence cannot open and a cue cannot arm the ⌘↵ tap with no target.
  func testRefusedTargetLeavesNothingBound() {
    backend.bindError = Refusal("target_unavailable")
    XCTAssertEqual(error(call("driver/target")), "target_unavailable")
    XCTAssertEqual(error(call("driver/observe", ["view": 1, "detail": "ax"])), "target_unavailable")
    XCTAssertEqual(error(call("driver/cue", ["action_id": String(repeating: "c", count: 32), "pending": true])), "not_allowed")
    XCTAssertEqual(error(call("driver/dial", ["view": 1, "ref": "e1", "op": "begin"])), "not_allowed")
    XCTAssertEqual(ended, 0)
  }

  func testScreenshotRequestRequiresGuardedProtocol() {
    call("driver/target")
    XCTAssertNotNil(call("driver/observe", ["view": 1, "detail": "ax+safe-image-v1"])?["result"])
    XCTAssertNil(call("driver/observe", ["view": 2, "detail": "ax+image"]))
    XCTAssertEqual(ended, 1)
  }

  func testObserveNeedsTargetAndStrictlyIncreasingViews() {
    XCTAssertEqual(error(call("driver/observe", ["view": 1, "detail": "ax"])), "target_unavailable")
    call("driver/target")
    XCTAssertNotNil(call("driver/observe", ["view": 5, "detail": "ax"])?["result"])
    XCTAssertEqual(error(call("driver/observe", ["view": 5, "detail": "ax"])), "stale")
    XCTAssertEqual(error(call("driver/observe", ["view": 4, "detail": "ax"])), "stale")
    XCTAssertNil(call("driver/observe", ["view": 6, "detail": "bogus"])); XCTAssertEqual(ended, 1)
  }

  func testSecondRequestWhileOneIsInFlightEndsButFenceAndStopStillRun() {
    let gate = DispatchSemaphore(value: 0)
    live.actionQueue.async { gate.wait() }
    live.receive(line("driver/target"))          // queued behind the blocker, in flight
    live.receive(line("driver/observe", ["view": 1, "detail": "ax"]))
    XCTAssertEqual(ended, 1)
    gate.signal(); drain()
  }

  func testFenceAndStopAreProcessedWhileActionRuns() {
    let gate = DispatchSemaphore(value: 0)
    live.actionQueue.async { gate.wait() }
    live.receive(line("driver/target"))
    live.receive(line("driver/fence", ["open": false, "planning_generation": 2]))
    sink.lock(); XCTAssertEqual(sent.count, 1); sink.unlock() // fence replied without waiting for the queue
    live.receive(line("driver/stop")); XCTAssertEqual(ended, 1)
    gate.signal(); drain()
  }

  // MARK: fence
  func testFenceStartsClosedAndOpensOnlyForCurrentGeneration() {
    call("driver/target")
    XCTAssertFalse(live.isFenceOpen)
    XCTAssertEqual(result(call("driver/fence", ["open": true, "planning_generation": 3]))["open"] as? Bool, true)
    XCTAssertEqual(result(call("driver/fence", ["open": true, "planning_generation": 2]))["open"] as? Bool, false)
    XCTAssertEqual(result(call("driver/fence", ["open": true, "planning_generation": 3]))["open"] as? Bool, true)
    XCTAssertEqual(result(call("driver/fence", ["open": false, "planning_generation": 4]))["planning_generation"] as? Int, 4)
    XCTAssertFalse(live.isFenceOpen)
  }

  func testFenceRefusesOpenBeforeTargetAndRejectsBadRects() {
    XCTAssertEqual(result(call("driver/fence", ["open": true, "planning_generation": 1]))["open"] as? Bool, false)
    XCTAssertNil(call("driver/fence", ["open": false, "planning_generation": 1, "island_rects": [[0, 0, 1]]]))
    XCTAssertEqual(ended, 1)
  }

  // MARK: act
  func testLinkReadPrecedesFullRevalidationAndNeverPostsOnItsOwn() {
    ready()
    backend.revalidateError = Refusal("occluded")
    backend.beforeClickCheck = { [unowned self] in
      XCTAssertTrue(self.backend.delivered.isEmpty)
      self.backend.revalidateError = nil
    }
    let r = act(click)
    XCTAssertEqual(r["status"] as? String, "verified")
    XCTAssertEqual(backend.refChecks, 1)
    XCTAssertEqual(backend.delivered.count, 1)
  }

  func testLinkChangingAfterPreflightStillRefusesBeforeAnyInput() {
    ready()
    backend.beforeClickCheck = { [unowned self] in self.backend.revalidateError = Refusal("moved") }
    let r = act(click)
    XCTAssertEqual(r["status"] as? String, "stale")
    XCTAssertEqual(r["effects"] as? Int, 0)
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testLinkRepaintDuringPreflightClosesTheGateBeforeDispatch() {
    ready()
    approve(action1)
    backend.beforeClickCheck = { [weak backend] in backend?.repaint?(1, 1) }
    let id = nextID
    live.receive(line("driver/act", ["binding": binding(), "proposal": click]))
    drain()
    expectFrameStale(result(sent.first { $0["id"] as? Int == id }))
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testApprovedClickDeliversOnceAndClosesTheFence() {
    ready()
    let r = act(click)
    XCTAssertEqual(r["status"] as? String, "verified"); XCTAssertEqual(r["effects"] as? Int, 1)
    XCTAssertEqual(backend.delivered, [.click(ref: "e1")])
    XCTAssertFalse(live.isFenceOpen)
  }

  func testReceiptMapping() {
    ready(); backend.result = false
    XCTAssertEqual(act(click)["status"] as? String, "no_visible_change")
    call("driver/fence", ["open": true, "planning_generation": 1]); backend.result = nil
    XCTAssertEqual(act(click, id: action2)["status"] as? String, "not_checked")
  }

  func testTitleEvidenceIsAnUncheckedOneShotReportForThisActionOnly() {
    ready()
    backend.result = nil
    backend.titleEvidence = (action1,1)
    let first = act(click)
    XCTAssertEqual(first["status"] as? String,"not_checked")
    XCTAssertEqual(first["effects"] as? Int,1)
    XCTAssertEqual(first["detail"] as? String,"title_matched")
    XCTAssertNil(backend.titleEvidence)
    call("driver/fence",["open":true,"planning_generation":1])
    backend.titleEvidence = (action1,1)
    let other = act(click,id:action2)
    XCTAssertEqual(other["detail"] as? String,"not_checked")
    XCTAssertEqual(backend.delivered.count,2)
  }

  func testThrowAfterDeliveryStartedIsUncertainNotRetried() {
    ready(); backend.deliverError = Refusal("boom")
    let r = act(click)
    XCTAssertEqual(r["status"] as? String, "uncertain"); XCTAssertEqual(r["effects"] as? Int, 1)
    XCTAssertFalse(live.isFenceOpen)
  }

  func testRefusalBeforeAnyInputIsZeroEffects() {
    ready(); backend.deliverError = LiveNotDelivered(code: "target_gone")
    let r = act(click)
    XCTAssertEqual(r["status"] as? String, "refused"); XCTAssertEqual(r["effects"] as? Int, 0)
  }

  func testRevalidateFailureIsStaleWithZeroEffects() {
    ready(); backend.revalidateError = Refusal("stale")
    let r = act(click)
    XCTAssertEqual(r["status"] as? String, "stale"); XCTAssertEqual(r["effects"] as? Int, 0)
    XCTAssertTrue(backend.delivered.isEmpty); XCTAssertFalse(live.isFenceOpen)
  }

  /// A box that can't be proven isn't a window that changed: "stale" had the same step tried twelve times (2026-12-21).
  func testABoxThatCantBeReadIsRefusedOnce() {
    ready(); backend.revalidateError = Refusal("field_not_readable")
    let r = act(["verb": "replace_field", "view": 1, "ref": "e2", "value": "v1"], value: "hello")
    XCTAssertEqual(r["status"] as? String, "refused"); XCTAssertEqual(r["detail"] as? String, "field_not_readable")
    XCTAssertEqual(r["effects"] as? Int, 0); XCTAssertTrue(backend.delivered.isEmpty)
  }

  // MARK: screenshot pixels bound to a projected recipient
  func testPixelWithoutHostRefCannotDispatch() {
    ready()
    let r = act(["verb":"click","view":1,"at":[40,50]])
    XCTAssertEqual(r["status"] as? String,"refused")
    XCTAssertTrue(backend.atChecks.isEmpty && backend.delivered.isEmpty)
  }

  func testPixelRefCannotBeUsedForARefClick() {
    ready()
    let r = act(["verb":"click","view":1,"ref":"e1","at_ref":"e1"])
    XCTAssertEqual(r["status"] as? String,"refused")
    XCTAssertTrue(backend.atChecks.isEmpty && backend.delivered.isEmpty)
  }

  func testPixelWithInvalidHostRefCannotDispatch() {
    ready()
    let r = act(["verb":"type_text","view":1,"at":[7,9],"at_ref":"v1","value":"v1"], value:"Text")
    XCTAssertEqual(r["status"] as? String,"refused")
    XCTAssertTrue(backend.atChecks.isEmpty && backend.delivered.isEmpty)
  }

  func testPixelRecipientIsUnknownToUnextendedModelParser() throws {
    let data = try JSONSerialization.data(withJSONObject:["verb":"click","view":1,"at":[40,50],"at_ref":"e1"])
    XCTAssertThrowsError(try LiveProposal.decode(data)) {
      XCTAssertEqual($0 as? LiveProposalError,LiveProposalError("unknown_key"))
    }
  }

  func testPixelActsAreRevalidatedByPixelAndDeliveredWithIt() {
    ready()
    let r = act(["verb": "click", "view": 1, "at": [40, 50], "at_ref":"e1"])
    XCTAssertEqual(r["status"] as? String, "verified")
    XCTAssertEqual(backend.atChecks, [[40, 50]]); XCTAssertEqual(backend.refChecks, 0); XCTAssertEqual(backend.windowChecks, 0)
    XCTAssertEqual(backend.atRefs,["e1"])
    XCTAssertEqual(backend.delivered, [.clickAt(at: [40, 50])])
  }

  func testPixelScrollAndTypeTextCarryTheirPixel() {
    ready()
    XCTAssertEqual(act(["verb": "scroll", "view": 1, "at": [3, 4], "at_ref":"e1", "direction": "down", "steps": 2])["status"] as? String, "verified")
    XCTAssertEqual(backend.delivered, [.scrollAt(at: [3, 4], direction: "down", steps: 2)])
    XCTAssertEqual(backend.atRefs,["e1"])
  }

  func testPixelTypingRequiresTheHostBoundField() {
    ready()
    let r = act(["verb":"type_text","view":1,"at":[3,4],"at_ref":"e2","value":"v1"],value:"Hello")
    XCTAssertEqual(r["status"] as? String,"verified")
    XCTAssertEqual(backend.atRefs,["e2"])
    XCTAssertEqual(backend.delivered,[.typeTextAt(at:[3,4],text:"Hello")])
  }

  func testChangedPixelsAreStaleWithTheReasonAndZeroEffects() {
    ready(); backend.revalidateError = Refusal("content_changed")
    let r = act(["verb": "click", "view": 1, "at": [40, 50], "at_ref":"e1"])
    XCTAssertEqual(r["status"] as? String, "stale"); XCTAssertEqual(r["detail"] as? String, "content_changed")
    XCTAssertEqual(r["effects"] as? Int, 0); XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testAnyOtherPixelRefusalIsRefusedWithItsCode() {
    ready(); backend.revalidateError = Refusal("window_covered")
    let r = act(["verb": "click", "view": 1, "at": [40, 50], "at_ref":"e1"])
    XCTAssertEqual(r["status"] as? String, "refused"); XCTAssertEqual(r["detail"] as? String, "window_covered")
    XCTAssertEqual(r["effects"] as? Int, 0); XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testRefRevalidationReportsOnlyFixedReasonsWithZeroEffects() {
    ready()
    let known = ["target_gone", "element_changed", "role_changed", "disabled", "content_changed", "moved",
      "outside_window", "island_area", "occluded", "protected_field", "capture_unavailable", "unknown_ref", "stale"]
    var cases: [(Error, String)] = known.map { (Refusal($0), "ax_" + $0) }
    cases += [(Refusal("unlisted"), "revalidate_failed"), (Refusal("moved; private label"), "revalidate_failed"),
              (Refusal("private_value"), "revalidate_failed"), (NSError(domain: "private", code: 1), "revalidate_failed")]
    for (index, pair) in cases.enumerated() {
      if index > 0 { call("driver/fence", ["open": true, "planning_generation": 1]) }
      backend.revalidateError = pair.0
      let r = act(click, id: String(format: "%032x", index + 1))
      XCTAssertEqual(r["status"] as? String, "stale")
      XCTAssertEqual(r["detail"] as? String, pair.1)
      XCTAssertEqual(r["effects"] as? Int, 0)
      XCTAssertFalse(live.isFenceOpen)
    }
    XCTAssertEqual(backend.refChecks, cases.count)
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testWindowRevalidationIsNotARefusalOfAnAXElement() {
    ready(); backend.revalidateError = Refusal("moved")
    let r = act(["verb": "press_key", "view": 1, "keys": "return"])
    XCTAssertEqual(r["status"] as? String, "stale")
    XCTAssertEqual(r["detail"] as? String, "revalidate_failed")
    XCTAssertEqual(backend.windowChecks, 1)
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testEveryBindingFieldIsRechecked() {
    ready()
    XCTAssertEqual(act(click, gen: 2)["status"] as? String, "stale")
    XCTAssertEqual(act(["verb": "click", "view": 2, "ref": "e1"], view: 2)["status"] as? String, "stale")
    XCTAssertEqual(act(click, intent: 3)["status"] as? String, "verified") // raises the high-water mark
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(click, intent: 2, id: action2)["status"] as? String, "stale")
    XCTAssertEqual(backend.delivered.count, 1)
  }

  func testWrongOwnerKindOrSessionEnds() {
    ready()
    var b = binding(); b["owner"] = ["kind": "thread_turn", "turn_token": "x"]
    XCTAssertNil(call("driver/act", ["binding": b, "proposal": click])); XCTAssertEqual(ended, 1)
  }

  // MARK: approval is minted only by the key capture, for one action
  func testEffectWithoutApprovalIsRefusedWithZeroEffects() {
    ready(); autoApprove = false
    let r = act(click)
    XCTAssertEqual(r["status"] as? String, "refused"); XCTAssertEqual(r["detail"] as? String, "not_approved")
    XCTAssertEqual(r["effects"] as? Int, 0); XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testApprovalForAnotherActionDoesNotCount() {
    ready(); autoApprove = false
    approve(action2)
    XCTAssertEqual(act(click)["detail"] as? String, "not_approved")
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testDeclinedOrUnreleasedApprovalDoesNotCount() {
    ready(); autoApprove = false
    call("driver/cue", ["action_id": action1, "pending": true])
    _ = capture.handler?(.decline); drain()
    XCTAssertEqual(act(click)["detail"] as? String, "not_approved")
    keysUp = false
    call("driver/cue", ["action_id": action1, "pending": true])
    _ = capture.handler?(.approve); drain()   // keys never released within the timeout ⇒ approved:false
    XCTAssertEqual(act(click, id: action1)["detail"] as? String, "not_approved")
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testOneApprovalSpendsOnOneActEvenWhenItIsRefused() {
    ready(); autoApprove = false
    approve(action1)
    XCTAssertEqual(act(click, gen: 9)["status"] as? String, "stale")   // spent by the attempt
    XCTAssertEqual(act(click)["detail"] as? String, "not_approved")
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testClosingTheFenceVoidsAnApprovalAndAbortsDials() {
    ready(); autoApprove = false
    approve(action1)
    call("driver/fence", ["open": false, "planning_generation": 1])   // onset closes it first
    XCTAssertGreaterThanOrEqual(backend.aborts, 1)
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(click)["detail"] as? String, "not_approved")
  }

  /// The Island resizing between ⌘↵ and the act (a rects-only update) must not void the approval or the fence.
  func testRectsOnlyFenceUpdateKeepsTheApprovalAndTheFence() {
    ready(); autoApprove = false
    approve(action1)
    let r = result(call("driver/fence", ["island_rects": [[0, 0, 10, 10]]]))
    XCTAssertEqual(r["open"] as? Bool, true); XCTAssertEqual(r["planning_generation"] as? Int, 1)
    XCTAssertTrue(live.isFenceOpen)
    XCTAssertEqual(act(click)["status"] as? String, "verified")
    XCTAssertNil(call("driver/fence", ["island_rects": [[0, 0, 1]]]))   // malformed rects still end the reservation
    XCTAssertEqual(ended, 1)
  }

  func testTakeoverVoidsAnApprovalAndStopClosesTheBackend() {
    ready(); autoApprove = false
    approve(action1)
    live.human(LiveHumanEvent(kind: .pointerButton, location: CGPoint(x: 900, y: 900)))
    XCTAssertGreaterThanOrEqual(backend.aborts, 1)
    live.shutdown()
    XCTAssertEqual(backend.closes, 1)
  }

  // MARK: Autopilot (owner-enabled): a flagged fence stands in for the key capture, nothing else
  func testAutopilotFenceAdmitsAnActWithoutApproval() {
    ready(); autoApprove = false
    call("driver/fence", ["open": true, "planning_generation": 1, "intent_revision": 1, "autopilot": true])
    XCTAssertEqual(act(click)["status"] as? String, "verified")
    XCTAssertEqual(backend.delivered.count, 1)
    // The act spent it: no second act without a fresh flagged open.
    XCTAssertEqual(act(click, id: action2)["detail"] as? String, "fence_closed")
  }

  /// Live on 2026-12-22: a repaint elsewhere in the window (a blinking cursor, a video) voided every step.
  func testARepaintDoesNotVoidARoutineStepOnAListedControl() {
    func go(_ proposal: [String: Any], approved: Bool = false, flag: Any = [String](), reads: Bool = true, to frame: (UInt64, UInt64) = (1, 9)) -> [String: Any] {
      setUp(); backend.reads = reads; backend.repaint?(1, 1); drain(); ready(); autoApprove = false
      if approved { approve(action1) }
      else { call("driver/fence", ["open": true, "planning_generation": 1, "autopilot": true]) }
      backend.repaint?(frame.0, frame.1); drain()
      return result(call("driver/act", ["binding": binding(), "proposal": proposal, "repaints": flag]))
    }
    let scroll: [String: Any] = ["verb": "scroll", "view": 1, "ref": "e1", "direction": "down", "steps": 2]
    for step in [click, scroll] { XCTAssertEqual(go(step)["status"] as? String, "verified") }
    expectFrameStale(go(click, to: (2, 1)))      // another window's pictures
    expectFrameStale(go(click, approved: true))  // the person approved the picture they saw
    for step: [String: Any] in [["verb": "press_key", "view": 1, "keys": "tab"], ["verb": "click", "view": 1, "at": [5, 5]]] {
      XCTAssertEqual(go(step)["detail"] as? String, "bad_proposal")
    }
    for flag in [1, true, ["x"], ["e1", 2], (0..<13).map { "e\($0)" }] as [Any] {
      XCTAssertEqual(go(click, flag: flag)["detail"] as? String, "bad_proposal")
    }
    // What the control acts on is read again right before the input.
    XCTAssertEqual(go(click, flag: ["e2"])["status"] as? String, "verified"); XCTAssertEqual(Set(backend.reread), ["e2"])
    let sent = go(click, flag: ["e2"], reads: false)
    XCTAssertEqual(sent["detail"] as? String, "target_changed"); XCTAssertEqual(sent["effects"] as? Int, 0)
    // With no pictures arriving, before or since, nothing says it was only a repaint.
    for (then, now) in [(nil, nil), (9, nil), (9, 10)] as [(UInt64?, UInt64?)] {
      setUp(); backend.captureContinuity = then; backend.repaint?(1, 1); drain(); ready(); autoApprove = false
      call("driver/fence", ["open": true, "planning_generation": 1, "autopilot": true])
      backend.captureContinuity = now; backend.repaint?(1, 9); drain()
      expectFrameStale(result(call("driver/act", ["binding": binding(), "proposal": click, "repaints": [String]()])))
    }
  }

  /// The capture's picture can be ahead of its notice. For such a step that is one more repaint, so the words beside the
  /// control are read again. Another stream's picture still stops it.
  func testAPictureAheadOfItsNoticeIsOneMoreRepaintForARoutineStep() {
    func go(reads: Bool = true, sameStream: Bool = true) -> [String: Any] {
      setUp(); backend.reads = reads; ready(); autoApprove = false
      call("driver/fence", ["open": true, "planning_generation": 1, "autopilot": true])
      backend.beforeEffect = { [weak backend] in
        guard let stamp = backend?.captureFrame else { return XCTFail("no picture") }
        backend?.captureFrame = .init(stream: sameStream ? stamp.stream : UUID(), generation: stamp.generation,
          revision: stamp.revision + 1, continuity: stamp.continuity)
      }
      return result(call("driver/act", ["binding": binding(), "proposal": click, "repaints": ["e2"]]))
    }
    XCTAssertEqual(go()["status"] as? String, "verified"); XCTAssertEqual(Set(backend.reread), ["e2"])
    XCTAssertEqual(go(reads: false)["detail"] as? String, "target_changed")
    expectFrameStale(go(sameStream: false))
  }

  func testAutopilotIsClearedByTakeover() {
    ready(); autoApprove = false
    call("driver/fence", ["open": true, "planning_generation": 1, "autopilot": true])
    live.human(LiveHumanEvent(kind: .pointerButton, location: CGPoint(x: 900, y: 900)))
    XCTAssertNotEqual(act(click)["status"] as? String, "verified")
    // Even after a fresh observation and an unflagged reopen, the takeover must not leave autopilot standing.
    call("driver/observe", ["view": 2, "detail": "ax"])
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(["verb": "click", "view": 2, "ref": "e1"], view: 2)["detail"] as? String, "not_approved")
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testAutopilotIsClearedByFenceCloseAndCue() {
    ready(); autoApprove = false
    call("driver/fence", ["open": true, "planning_generation": 1, "autopilot": true])
    call("driver/fence", ["open": false, "planning_generation": 1])
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(click)["detail"] as? String, "not_approved")
    call("driver/fence", ["open": true, "planning_generation": 1, "autopilot": true])
    call("driver/cue", ["action_id": action1, "pending": true])
    call("driver/cue", ["action_id": action1, "pending": false])
    XCTAssertEqual(act(click, id: action2)["detail"] as? String, "not_approved")
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testWithoutAutopilotStillRefusedWithoutApproval() {
    ready(); autoApprove = false
    call("driver/fence", ["open": true, "planning_generation": 1, "autopilot": false])
    XCTAssertEqual(act(click)["detail"] as? String, "not_approved")
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testIslandRectsReachRevalidate() {
    ready()
    call("driver/fence", ["open": true, "planning_generation": 1, "island_rects": [[0, 0, 300, 80]]])
    XCTAssertEqual(act(click)["status"] as? String, "verified")
    XCTAssertEqual(backend.exempt, [CGRect(x: 0, y: 0, width: 300, height: 80)])
  }

  func testExactIntentFromTheFenceIsEnforcedBothWays() {
    ready()
    call("driver/fence", ["open": true, "planning_generation": 1, "intent_revision": 4])
    XCTAssertEqual(act(click, intent: 5)["status"] as? String, "stale")   // newer than the host says
    call("driver/fence", ["open": true, "planning_generation": 1, "intent_revision": 4])
    XCTAssertEqual(act(click, intent: 3, id: action2)["status"] as? String, "stale")
    call("driver/fence", ["open": true, "planning_generation": 1, "intent_revision": 4])
    XCTAssertEqual(act(click, intent: 4, id: String(repeating: "3", count: 32))["status"] as? String, "verified")
    XCTAssertNil(call("driver/fence", ["open": true, "planning_generation": 1, "intent_revision": -1])); XCTAssertEqual(ended, 1)
  }

  func testStrictProposalDecoderRejectsWhatTheHostWouldReject() {
    ready()
    XCTAssertEqual(act(["verb": "click", "view": 1, "ref": "e1", "extra": 1])["detail"] as? String, "bad_proposal")
    XCTAssertEqual(act(["verb": "click", "view": 1, "ref": "x1"], id: action2)["detail"] as? String, "bad_proposal")
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testClosedFenceRefuses() {
    call("driver/target"); call("driver/observe", ["view": 1, "detail": "ax"])
    call("driver/fence", ["open": false, "planning_generation": 1])
    let r = act(click)
    XCTAssertEqual(r["status"] as? String, "refused"); XCTAssertEqual(r["detail"] as? String, "fence_closed")
  }

  func testActionIdCanNeverDispatchTwice() {
    ready()
    XCTAssertEqual(act(click)["status"] as? String, "verified")
    call("driver/fence", ["open": true, "planning_generation": 1])
    let r = act(click)
    XCTAssertEqual(r["detail"] as? String, "action_replayed"); XCTAssertEqual(backend.delivered.count, 1)
  }

  func testValueOnlyWithReplaceFieldAndRulesAreEnforced() {
    ready()
    XCTAssertEqual(act(click, value: "x")["detail"] as? String, "bad_proposal")
    let replace: [String: Any] = ["verb": "replace_field", "view": 1, "ref": "e2", "value": "v1"]
    XCTAssertEqual(act(replace, value: "line\nbreak", id: action2)["detail"] as? String, "bad_value")
    XCTAssertEqual(act(replace, value: String(repeating: "a", count: 513), id: action2)["detail"] as? String, "bad_value")
    XCTAssertEqual(act(replace, value: "hello", id: action2)["status"] as? String, "verified")
    XCTAssertEqual(backend.delivered, [.replace(ref: "e2", text: "hello")])
  }

  func testTypeTextTakesNoControlKeysWithOrWithoutATarget() {
    ready()
    let type: [String: Any] = ["verb": "type_text", "view": 1, "value": "v1"]
    // Missing or unsafe text is refused before anything is delivered.
    XCTAssertEqual(act(type, id: action2)["detail"] as? String, "bad_proposal")
    XCTAssertEqual(act(type, value: "bad\u{1b}text", id: action2)["detail"] as? String, "bad_value")
    XCTAssertEqual(act(type, value: String(repeating: "a", count: 4001), id: action2)["detail"] as? String, "bad_value")
    XCTAssertTrue(backend.delivered.isEmpty)
    // A newline or tab would post Return or Tab inside one approved text step: refused whole, nothing typed
    // (primitive review of c83f2a78).
    for hidden in ["one\ntwo", "hello\n", "hello\n\n", "hello\t", "a\r\nb"] {
      XCTAssertEqual(act(type, value: hidden, id: action2)["detail"] as? String, "bad_value", hidden)
    }
    XCTAssertTrue(backend.delivered.isEmpty)
    // No ref: the window is checked, not an element.
    XCTAssertEqual(act(type, value: "one two", id: action2)["status"] as? String, "verified")
    XCTAssertEqual(backend.delivered, [.typeText(ref: nil, text: "one two")])
    XCTAssertEqual(backend.windowChecks, 1); XCTAssertEqual(backend.refChecks, 0)
    // With a ref, the element is revalidated.
    call("driver/fence", ["open": true, "planning_generation": 1])
    let named: [String: Any] = ["verb": "type_text", "view": 1, "ref": "e2", "value": "v1"]
    XCTAssertEqual(act(named, value: String(repeating: "a", count: 4000), id: String(repeating: "3", count: 32))["status"] as? String, "verified")
    XCTAssertEqual(backend.refChecks, 1)
    // The same newline stays refused for replace_field.
    call("driver/fence", ["open": true, "planning_generation": 1])
    let replace: [String: Any] = ["verb": "replace_field", "view": 1, "ref": "e2", "value": "v1"]
    XCTAssertEqual(act(replace, value: "one\ntwo", id: String(repeating: "4", count: 32))["detail"] as? String, "bad_value")
  }

  /// Primitive review of c83f2a78: real input between ⌘↵ and the act it approved takes over and spends the approval;
  /// letting go of ⌘↵ does not. A cue raised under one generation never delivers under the next.
  func testInputBetweenApprovalAndActTakesOverAndApprovalsNeverCrossAGeneration() {
    let scroll: [String: Any] = ["verb": "scroll", "ref": "e3", "view": 1, "direction": "down", "steps": 2]
    let events: [(String, LiveHumanEvent)] = [
      ("button", LiveHumanEvent(kind: .pointerButton, location: CGPoint(x: 900, y: 900))),
      ("key", LiveHumanEvent(kind: .key, keyCode: 0)),
      ("wheel", LiveHumanEvent(kind: .scroll, location: CGPoint(x: 900, y: 900))),
    ]
    for (name, proposal) in [("return", enter), ("click", click), ("scroll", scroll)] {
      for (kind, event) in events {
        live.shutdown(); setUp(); autoApprove = false
        XCTAssertEqual(result(call("driver/target"))["bound"] as? Bool, true)
        call("driver/fence", ["open": false, "planning_generation": 1, "intent_revision": 1])
        call("driver/observe", ["view": 1, "detail": "ax"])
        approve(action1)
        live.human(event); drain()
        let opened = result(call("driver/fence", ["open": true, "planning_generation": 1, "intent_revision": 1]))["open"] as? Bool
        let r = act(proposal)
        let takeovers = sent.filter { ($0["method"] as? String) == "driver/takeover" }.count
        XCTAssertNotEqual(opened, true, "\(name) \(kind)")
        XCTAssertNotEqual(r["status"] as? String, "verified", "\(name) \(kind)")
        XCTAssertTrue(backend.delivered.isEmpty, "\(name) \(kind)")
        XCTAssertEqual(takeovers, 1, "\(name) \(kind)")
      }
      // A cue pending when the Host moved to a new generation is dropped; approving it later approves nothing.
      live.shutdown(); setUp(); autoApprove = false
      XCTAssertEqual(result(call("driver/target"))["bound"] as? Bool, true)
      call("driver/fence", ["open": false, "planning_generation": 1, "intent_revision": 1])
      call("driver/observe", ["view": 1, "detail": "ax"])
      XCTAssertEqual(result(call("driver/cue", ["action_id": action1, "pending": true]))["pending"] as? Bool, true)
      call("driver/fence", ["open": false, "planning_generation": 2, "intent_revision": 2])
      XCTAssertFalse(live.isCuePending)
      _ = capture.handler?(.approve); drain()
      call("driver/fence", ["open": true, "planning_generation": 2, "intent_revision": 2])
      XCTAssertEqual(act(proposal, gen: 2, intent: 2)["detail"] as? String, "not_approved", name)
      XCTAssertTrue(backend.delivered.isEmpty, name)
    }
    // Letting go of ⌘↵ after approval is not input: the approved act still goes once.
    live.shutdown(); setUp(); autoApprove = false
    ready()
    approve(action1)
    live.human(LiveHumanEvent(kind: .flags))
    live.human(LiveHumanEvent(kind: .key, keyCode: 36, isKeyUp: true)); drain()
    XCTAssertEqual(act(click)["status"] as? String, "verified")
    XCTAssertEqual(backend.delivered.count, 1)
  }

  func testPressKeyNeedsNoElementAndRefusesJunk() {
    ready()
    let key: (String) -> [String: Any] = { ["verb": "press_key", "view": 1, "keys": $0] }
    XCTAssertEqual(act(key("cmd+rm -rf"), id: action2)["detail"] as? String, "bad_proposal")
    XCTAssertEqual(act(key("cmd+q"), id: action2)["detail"] as? String, "bad_proposal")
    XCTAssertEqual(act(key("return"), value: "x", id: action2)["detail"] as? String, "bad_proposal")
    XCTAssertTrue(backend.delivered.isEmpty)
    XCTAssertEqual(act(key("cmd+t"), id: action2)["status"] as? String, "verified")
    XCTAssertEqual(backend.delivered, [.pressKey(keys: "cmd+t")])
    XCTAssertEqual(backend.windowChecks, 1); XCTAssertEqual(backend.refChecks, 0)
  }

  func testABoundReturnNamesItsFieldAndIsReturnOnly() {
    ready()
    // The Host's own Return after a verified edit: revalidated like a ref, sent only into that field.
    let key: (String) -> [String: Any] = { ["verb": "press_key", "view": 1, "keys": $0] }
    XCTAssertEqual(act(key("tab"), id: action2, into: "e2")["detail"] as? String, "bad_proposal")
    XCTAssertEqual(act(key("return"), id: action2, into: "not a ref")["detail"] as? String, "bad_proposal")
    XCTAssertEqual(act(["verb": "click", "view": 1, "ref": "e1"], id: action2, into: "e2")["detail"] as? String, "bad_proposal")
    XCTAssertTrue(backend.delivered.isEmpty)
    // Only after a verified replacement in this session.
    XCTAssertEqual(act(key("return"), id: action2, into: "e2")["detail"] as? String, "submit_unarmed")
    XCTAssertTrue(backend.delivered.isEmpty)
    call("driver/fence", ["open": true, "planning_generation": 1])
    edit(id: action3)
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(key("return"), id: action4, into: "e2")["status"] as? String, "verified")
    XCTAssertEqual(backend.delivered.last, .pressKeyIn(ref: "e2", keys: "return"))
    XCTAssertEqual(backend.refChecks, 2); XCTAssertEqual(backend.windowChecks, 0)
  }

  let action3 = String(repeating: "3", count: 32)
  let action4 = String(repeating: "4", count: 32)
  let action5 = String(repeating: "5", count: 32)
  private let enter: [String: Any] = ["verb": "press_key", "view": 1, "keys": "return"]
  /// A verified replace_field of e2 at view 1 the Host asked to arm (the request goes on after it): one Return.
  private func edit(id: String, arm: Bool = true) {
    let replace: [String: Any] = ["verb": "replace_field", "view": 1, "ref": "e2", "value": "v1"]
    XCTAssertEqual(act(replace, value: "hello", id: id, arm: arm)["status"] as? String, "verified")
  }

  // Review of e3d9064b (Asstra): an edit that ended its request still armed a Return, so moving the mouse afterwards
  // put the idle session on hold; a modified Return could only go as a plain one.

  func testAnEditTheHostDidNotArmLeavesNoReturnAndNoTakeover() {
    ready(); edit(id: action2, arm: false)
    live.human(LiveHumanEvent(kind: .pointerMove, location: CGPoint(x: 900, y: 900)))
    drain()
    sink.lock(); let tookOver = sent.contains { ($0["method"] as? String) == "driver/takeover" }; sink.unlock()
    XCTAssertFalse(tookOver)
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(enter, id: action3, into: "e2")["detail"] as? String, "submit_unarmed")
  }

  func testTheHostsDisarmAtTheEndOfARequestEndsTheListening() {
    ready(); edit(id: action2)
    call("driver/fence", ["open": false, "planning_generation": 1, "intent_revision": 1])
    live.human(LiveHumanEvent(kind: .pointerMove, location: CGPoint(x: 900, y: 900)))
    drain()
    sink.lock(); let tookOver = sent.contains { ($0["method"] as? String) == "driver/takeover" }; sink.unlock()
    XCTAssertFalse(tookOver)
  }

  // Primitive review of 9b2760b5: a Return after a cursor typing step followed whatever field held focus next, and
  // real input between them was never a takeover.

  private let typing: [String: Any] = ["verb": "type_text", "view": 1, "value": "v1"]

  func testALineBreakByItselfGoesOnlyWhereTheCursorIs() {
    ready()
    XCTAssertEqual(act(["verb": "type_text", "view": 1, "ref": "e2", "value": "v1"], value: "\n", id: action2)["detail"] as? String, "bad_value")
    for hidden in ["a\n", "\n\n", "\r", "\t"] {
      XCTAssertEqual(act(typing, value: hidden, id: action2)["detail"] as? String, "bad_value", hidden.debugDescription)
    }
    XCTAssertTrue(backend.delivered.isEmpty)
    XCTAssertEqual(act(typing, value: "\n", id: action2)["status"] as? String, "verified")
    XCTAssertEqual(backend.delivered, [.typeText(ref: nil, text: "\n")])
  }

  func testATypingStepTheHostArmsBindsItsReturnAndListensForInput() {
    ready()
    XCTAssertEqual(act(typing, value: "hello", id: action2, arm: true)["status"] as? String, "verified")
    live.human(LiveHumanEvent(kind: .pointerButton, location: CGPoint(x: 900, y: 900)))
    drain()
    sink.lock(); let tookOver = sent.contains { ($0["method"] as? String) == "driver/takeover" }; sink.unlock()
    XCTAssertTrue(tookOver)
    // Its Return (no `into`: it names no field) now refuses, even on a fresh view and an Autopilot fence.
    call("driver/observe", ["view": 2, "detail": "ax"])
    call("driver/fence", ["open": true, "planning_generation": 1, "autopilot": true])
    autoApprove = false
    XCTAssertEqual(act(["verb": "press_key", "view": 2, "keys": "return"], view: 2, id: action3)["detail"] as? String, "submit_unarmed")
    XCTAssertEqual(backend.delivered, [.typeText(ref: nil, text: "hello")])
  }

  func testAnArmedTypingStepsReturnGoesOnceWhenNothingCameBetween() {
    ready()
    XCTAssertEqual(act(typing, value: "hello", id: action2, arm: true)["status"] as? String, "verified")
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(enter, id: action3)["status"] as? String, "verified")
    XCTAssertEqual(backend.delivered, [.typeText(ref: nil, text: "hello"), .pressKey(keys: "return")])
  }

  func testAnUnverifiedArmedStepLetsNoReturnFollow() {
    for result: Bool? in [false, nil] {
      setUp(); ready(); backend.result = result
      _ = act(typing, value: "hello", id: action2, arm: true)
      backend.result = true
      call("driver/fence", ["open": true, "planning_generation": 1])
      XCTAssertEqual(act(enter, id: action3)["detail"] as? String, "submit_unarmed", "\(String(describing: result))")
      XCTAssertEqual(backend.delivered, [.typeText(ref: nil, text: "hello")])
    }
    // A key step the Host armed works the same way; a Return itself can't be armed.
    setUp(); ready()
    XCTAssertEqual(act(["verb": "press_key", "view": 1, "keys": "minus"], id: action2, arm: true)["status"] as? String, "verified")
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(enter, id: action3)["status"] as? String, "verified")
    setUp(); ready()
    XCTAssertEqual(act(enter, id: action2, arm: true)["detail"] as? String, "bad_proposal")
    XCTAssertEqual(act(["verb": "type_text", "view": 1, "ref": "e2", "value": "v1"], value: "hi", id: action3, arm: true)["detail"] as? String,
      "bad_proposal")
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testArmIsABoolOnAnEditOrANamedClickOnly() {
    ready()
    var p: [String: Any] = ["binding": binding(id: action2), "proposal": ["verb": "scroll", "view": 1, "ref": "e1",
      "direction": "down", "steps": 1], "arm": true]
    approve(action2)
    XCTAssertEqual(result(call("driver/act", p))["detail"] as? String, "bad_proposal")
    p = ["binding": binding(id: action2), "proposal": ["verb": "replace_field", "view": 1, "ref": "e2", "value": "v1"],
      "value": "hello", "arm": 1]
    XCTAssertEqual(result(call("driver/act", p))["detail"] as? String, "bad_proposal")
    p = ["binding": binding(id: action2), "proposal": click, "arm": 1]
    XCTAssertEqual(result(call("driver/act", p))["detail"] as? String, "bad_proposal")
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  /// Primitive review of 9c8bb0f3: a click's proof is a change in the clicked control itself, so a verified click is
  /// never known to have left the approved field to submit into. The Host can't arm a Return after a click (the
  /// backend's own record refuses one after it: `LiveHelperBackendTests`).
  func testNoClickArmsAReturn() {
    ready()
    XCTAssertEqual(act(click, id: action2, arm: true)["detail"] as? String, "bad_proposal")
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testAModifiedReturnGoesIntoTheFieldExactlyAsApproved() {
    for keys in ["shift+return", "cmd+return", "option+return", "ctrl+return"] {
      setUp()
      ready(); edit(id: action2)
      call("driver/fence", ["open": true, "planning_generation": 1])
      XCTAssertEqual(act(["verb": "press_key", "view": 1, "keys": keys], id: action3, into: "e2")["status"] as? String, "verified", keys)
      XCTAssertEqual(backend.delivered.last, .pressKeyIn(ref: "e2", keys: keys), keys)
    }
    setUp(); ready(); edit(id: action2)
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(["verb": "press_key", "view": 1, "keys": "shift+tab"], id: action3, into: "e2")["detail"] as? String, "bad_proposal")
  }

  func testTheEditsReturnGoesOnceEvenWhenItFailsOrIsUncertain() {
    ready(); edit(id: action2)
    call("driver/fence", ["open": true, "planning_generation": 1])
    backend.deliverError = NSError(domain: "x", code: 1)
    XCTAssertEqual(act(enter, id: action3, into: "e2")["status"] as? String, "uncertain")
    backend.deliverError = nil
    // Continue: a new fence, a new action id; the arming is spent.
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(enter, id: action4, into: "e2")["detail"] as? String, "submit_unarmed")
    XCTAssertEqual(backend.delivered, [.replace(ref: "e2", text: "hello")])
  }

  func testAnyOtherActVoidsTheEditsReturn() {
    ready(); edit(id: action2)
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(click, id: action3)["status"] as? String, "verified")
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(enter, id: action4, into: "e2")["detail"] as? String, "submit_unarmed")
  }

  func testAnUnverifiedEditArmsNoReturn() {
    ready(); backend.result = false
    let replace: [String: Any] = ["verb": "replace_field", "view": 1, "ref": "e2", "value": "v1"]
    XCTAssertEqual(act(replace, value: "hello", id: action2)["status"] as? String, "no_visible_change")
    backend.result = true
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(enter, id: action3, into: "e2")["detail"] as? String, "submit_unarmed")
  }

  func testMovingTheMouseBetweenTheEditAndItsReturnVoidsIt() {
    // Review of 69b7809d: the edit closes its fence; a move during the next observe used to go unnoticed.
    ready(); edit(id: action2)
    live.human(LiveHumanEvent(kind: .pointerMove, location: CGPoint(x: 900, y: 900)))
    drain()
    sink.lock(); let tookOver = sent.contains { ($0["method"] as? String) == "driver/takeover" }; sink.unlock()
    XCTAssertTrue(tookOver)
    // Even after a fresh observation and an Autopilot fence in the same generation.
    call("driver/observe", ["view": 2, "detail": "ax"])
    call("driver/fence", ["open": true, "planning_generation": 1, "autopilot": true])
    autoApprove = false
    XCTAssertEqual(act(["verb": "press_key", "view": 2, "keys": "return"], view: 2, id: action3, into: "e2")["detail"] as? String,
      "submit_unarmed")
    XCTAssertEqual(backend.delivered, [.replace(ref: "e2", text: "hello")])
  }

  func testLettingGoOfTheEditsApprovalKeysKeepsItsReturn() {
    ready()
    call("driver/fence", ["island_rects": [[0, 0, 10, 10]]])
    edit(id: action2)
    live.human(LiveHumanEvent(kind: .flags))
    live.human(LiveHumanEvent(kind: .key, keyCode: 36, isKeyUp: true))
    // Over the Island is not the person taking over either.
    live.human(LiveHumanEvent(kind: .pointerMove, location: CGPoint(x: 5, y: 5)))
    drain()
    sink.lock(); let tookOver = sent.contains { ($0["method"] as? String) == "driver/takeover" }; sink.unlock()
    XCTAssertFalse(tookOver)
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(enter, id: action3, into: "e2")["status"] as? String, "verified")
  }

  func testTypingOrAClosingFenceVoidsTheEditsReturn() {
    ready(); edit(id: action2)
    live.human(LiveHumanEvent(kind: .key, keyCode: 0))
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(enter, id: action3, into: "e2")["detail"] as? String, "submit_unarmed")
    call("driver/observe", ["view": 2, "detail": "ax"])
    call("driver/fence", ["open": true, "planning_generation": 1])
    do {
      let replace: [String: Any] = ["verb": "replace_field", "view": 2, "ref": "e2", "value": "v1"]
      XCTAssertEqual(act(replace, value: "hi", view: 2, id: action4, arm: true)["status"] as? String, "verified")
    }
    call("driver/fence", ["open": false, "planning_generation": 1])
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(["verb": "press_key", "view": 2, "keys": "return"], view: 2, id: action5, into: "e2")["detail"] as? String,
      "submit_unarmed")
  }

  func testKeyActsNeedTheSameApprovalAsAnyEffect() {
    ready()
    autoApprove = false
    let r = act(["verb": "press_key", "view": 1, "keys": "tab"])
    XCTAssertEqual(r["detail"] as? String, "not_approved")
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testPointAndInspectNeverPostAndOtherVerbsAreRefused() {
    ready()
    let r = act(["verb": "point", "view": 1, "ref": "e1"])
    XCTAssertEqual(r["effects"] as? Int, 0); XCTAssertEqual(r["status"] as? String, "verified")
    XCTAssertTrue(backend.delivered.isEmpty)
    call("driver/fence", ["open": true, "planning_generation": 1])
    XCTAssertEqual(act(["verb": "finish", "view": 1, "refs": []], id: action2)["detail"] as? String, "verb_not_allowed")
  }

  func testLedgerIsBounded() {
    ready()
    for i in 0..<(LiveSession.ledgerLimit + 5) {
      call("driver/fence", ["open": true, "planning_generation": 1])
      let id = String(format: "%032x", i + 1)
      XCTAssertEqual(act(click, id: id)["status"] as? String, "verified")
    }
    XCTAssertEqual(backend.delivered.count, LiveSession.ledgerLimit + 5)
  }

  // MARK: takeover
  func testPointerEventWithOpenFenceTakesOver() {
    ready()
    live.human(LiveHumanEvent(kind: .pointerButton, location: CGPoint(x: 500, y: 500)))
    XCTAssertFalse(live.isFenceOpen); drain()
    sink.lock(); let note = sent.last; sink.unlock()
    XCTAssertEqual(note?["method"] as? String, "driver/takeover")
    XCTAssertEqual((note?["params"] as? [String: Any])?["reason"] as? String, "pointer")
    XCTAssertEqual(result(call("driver/fence", ["open": true, "planning_generation": 1]))["open"] as? Bool, false)
  }

  private func watching(_ view: Int, _ generation: Int) -> [String: Any]? {
    call("driver/observe", ["view":view, "detail":"ax", "planning_generation":generation])
  }

  private func readEdit(_ view: Int, _ kind: String = "replace", from: Int? = nil) -> [String: Any]? {
    var params: [String:Any] = ["view":view, "detail":"ax", "planning_generation":1, "native_action":kind]
    if let from { params["native_from"] = from }
    return call("driver/observe", params)
  }

  private func beginEdit(_ kind: String = "replace") {
    call("driver/fence", ["open":false, "planning_generation":1])
    call("driver/target")
    backend.exactField = "e2"
    XCTAssertEqual(result(readEdit(1, kind))["native_ref"] as? String, "e2")
  }

  func testOrdinalReadCannotChangePositionOrRefAndNeverFallsBack() {
    for fault in ["missing","zero","bool","large","image","wrongFrom","wrongRef","capture","wrongVerb","listChanged","ok"] {
      setUp()
      call("driver/fence",["open":false,"planning_generation":1])
      call("driver/target")
      if fault != "missing" { backend.exactField = "e2" }
      var fallback = false
      backend.projection = { _ in fallback = true; return [:] }
      var p: [String:Any] = ["view":1,"detail":"ax","planning_generation":1,
        "native_action":"result_link","result_position":2]
      if fault == "zero" { p["result_position"] = 0 }
      if fault == "bool" { p["result_position"] = true }
      if fault == "large" { p["result_position"] = 6 }
      if fault == "image" { p["detail"] = "ax+safe-image-v1" }
      let draft = call("driver/observe",p)
      XCTAssertFalse(fallback)
      if ["missing","zero","bool","large","image"].contains(fault) {
        XCTAssertNil(draft?["result"],fault)
        continue
      }
      XCTAssertEqual(result(draft)["confirmed_position"] as? UInt64,2)
      p["view"] = 2
      p["native_from"] = 1
      if fault == "wrongFrom" { p["result_position"] = 1 }
      if fault == "capture" { backend.captureContinuity = 4 }
      let fresh = call("driver/observe",p)
      if ["wrongFrom","capture"].contains(fault) {
        XCTAssertNil(fresh?["result"])
        continue
      }
      XCTAssertEqual(result(fresh)["confirmed_position"] as? UInt64,2)
      call("driver/fence",["open":true,"planning_generation":1])
      var proposal:[String:Any] = ["view":2,"verb":"click","ref":fault=="wrongRef" ? "e1" : "e2"]
      if fault == "wrongVerb" { proposal = ["view":2,"verb":"press_key","keys":"return"] }
      backend.rejectResult = fault == "listChanged"
      let receipt = act(proposal,view:2)
      XCTAssertEqual(receipt["detail"] as? String == "playback_advanced",fault == "ok",fault)
      XCTAssertEqual(backend.resultChecks,["ok","listChanged"].contains(fault) ? [2] : [],fault)
      XCTAssertEqual(backend.delivered.count,fault=="ok" ? 1 : 0,fault)
    }
  }

  func testExactEditFirstProjectionCannotAct() {
    beginEdit()
    call("driver/fence", ["open":true, "planning_generation":1])
    let p: [String:Any] = ["verb":"replace_field","value":"v1","view":1,"ref":"e2"]
    XCTAssertNotEqual(act(p, value:"x")["status"] as? String, "verified")
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testExactEditOnlyFreshBoundNonSubmittingVerbCanAct() {
    for fault in ["verb", "ref", "arm", "value", "line", "frame", "good", "insert"] {
      setUp()
      let kind = fault == "insert" ? "insert" : "replace"
      backend.repaint?(1,0)
      beginEdit(kind)
      backend.repaint?(1,1)
      XCTAssertEqual(result(readEdit(2, kind, from:1))["native_ref"] as? String, "e2")
      call("driver/fence", ["open":true,"planning_generation":1])
      var p: [String:Any] = ["verb":"replace_field","value":"v1","view":2,"ref":"e2"]
      switch fault {
      case "verb", "insert": p = ["verb":"type_text","value":"v1","view":2]
      case "ref": p["ref"] = "e1"
      case "value": p["value"] = "v2"
      case "frame": backend.repaint?(2,2)
      default: break
      }
      let receipt = act(p, value:fault == "line" ? "x\n" : "x", view:2, arm:fault == "arm")
      let expected = fault == "good" || fault == "insert"
      XCTAssertEqual(backend.delivered.count, expected ? 1 : 0, fault)
      if fault == "frame" { expectFrameStale(receipt) }
    }
  }

  func testConditionalEditNeverFallsBackToImageOrPermitsArm() {
    for kind in ["replace_empty","replace_draft","replace_with_search"] {
      for fault in ["absent","downgrade","armed","wrongRef","insert","valid"] {
        setUp()
        if fault == "absent" {
          call("driver/fence", ["open":false, "planning_generation":1])
          call("driver/target")
          var ordinary = false
          backend.projection = { _ in ordinary = true; return [:] }
          XCTAssertNil(readEdit(1,kind)?["result"])
          XCTAssertFalse(ordinary)
          continue
        }
        beginEdit(kind)
        if fault == "downgrade" {
          XCTAssertNil(readEdit(2,"replace",from:1)?["result"])
          continue
        }
        XCTAssertEqual(result(readEdit(2,kind,from:1))["native_kind"] as? String,kind)
        call("driver/fence", ["open":true,"planning_generation":1])
        var p: [String:Any] = ["verb":"replace_field","value":"v1","view":2,"ref":fault == "wrongRef" ? "e1" : "e2"]
        if fault == "insert" { p = ["verb":"type_text","value":"v1","view":2] }
        _ = act(p,value:"one line",view:2,arm:fault == "armed")
        XCTAssertEqual(backend.delivered.count,fault == "valid" ? 1 : 0,fault)
      }
    }
  }

  func testNativeEditNeedsOneUnbrokenStreamThroughLastGate() {
    for kind in ["insert", "replace", "replace_empty", "replace_draft", "replace_with_search", "newline"] {
      for fault in ["paint", "beforeRefresh", "duringCheck", "duringDelivery", "gone", "takeover"] {
        setUp()
        // The callback and the locally accepted frame describe the same capture.
        backend.captureFrame = .init(stream:UUID(),generation:3,revision:1,continuity:9)
        backend.repaint?(3, 1)
        beginEdit(kind)
        if fault == "beforeRefresh" { backend.captureContinuity = 10 }
        let refreshed = readEdit(2, kind, from: 1)
        if fault == "beforeRefresh" {
          XCTAssertNil(refreshed?["result"])
          continue
        }
        XCTAssertNotNil(refreshed?["result"])
        call("driver/fence", ["open":true,"planning_generation":1])
        backend.repaint?(3, 2)
        backend.duringRevalidation = { [unowned self] in
          if fault == "duringCheck" { self.backend.captureContinuity = 10 }
          if fault == "takeover" { self.live.human(LiveHumanEvent(kind:.pointerButton,location:CGPoint(x:500,y:500))) }
          self.backend.repaint?(3, 3)
        }
        backend.beforeEffect = { [unowned self] in
          if fault == "duringDelivery" { self.backend.captureContinuity = 10 }
          if fault == "gone" { self.backend.captureContinuity = nil }
          self.backend.repaint?(3, 4)
        }
        var p: [String:Any] = ["verb":"type_text","value":"v1","view":2]
        if ["replace","replace_empty","replace_draft","replace_with_search"].contains(kind) { p["verb"] = "replace_field"; p["ref"] = "e2" }
        if kind == "newline" { p = ["verb":"press_key","keys":"return","view":2] }
        _ = act(p, value:kind == "newline" ? nil : "A", view:2)
        XCTAssertEqual(backend.delivered.count, fault == "paint" ? 1 : 0, kind + " " + fault)
      }
    }
  }

  func testExactEditCannotFallBackAfterInference() {
    beginEdit()
    backend.exactField = nil
    XCTAssertNil(readEdit(2, from:1)?["result"])
    XCTAssertNil(readEdit(3, from:1)?["result"])
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testOnlyOneUntargetedTypingActionCanReplaceASelection() {
    for mode in ["absent","empty","draft","ref","arm","return","ok"] {
      setUp()
      call("driver/fence",["open":false,"planning_generation":1])
      call("driver/target")
      if mode != "absent" { backend.exactField="e2" }
      let first = readEdit(1,"selection")
      if mode == "absent" { XCTAssertNil(first?["result"]); continue }
      guard first?["result"] != nil else { XCTFail("Missing selection binding"); return }
      let view = mode == "draft" ? 1 : 2
      if view == 2 { XCTAssertNotNil(readEdit(2,"selection",from:1)?["result"]) }
      call("driver/fence",["open":true,"planning_generation":1])
      var p:[String:Any] = ["verb":"type_text","view":view,"value":"v1"]
      if mode=="ref" { p["ref"]="e2" }
      if mode=="return" { p=["verb":"press_key","view":view,"keys":"return"] }
      _ = act(p,value:mode=="return" ? nil : (mode=="empty" ? "" : "new"),view:view,arm:mode=="arm")
      XCTAssertEqual(backend.delivered.count,mode=="ok" ? 1 : 0,mode)
    }
  }

  func testNamedAppendNeedsItsOwnWindowProofAndApproval() {
    for mode in ["already","behind","unbound","declined","stale","uncertain","noStream","takeover","recovered",
      "wrongName","generation","noSecondApproval","closed","rebound","replay",
      "counted","droppedCount","changedCount","addedCount"] {
      setUp()
      call("driver/fence",["open":false,"planning_generation":1,"intent_revision":1])
      call("driver/target")
      backend.exactField = "e2"
      backend.documentFront = mode == "already"
      backend.focusStream = mode != "noStream"
      if mode == "recovered" { backend.promotedContinuity = 1 }
      var focus: [String:Any] = ["kind":"focus","name":"Plans.txt"]
      var append: [String:Any] = ["kind":"append","name":mode == "wrongName" ? "Different.txt":"Plans.txt","text":"OK"]
      if ["counted","droppedCount","changedCount"].contains(mode) { focus["window_count"] = 2 }
      if ["counted","addedCount"].contains(mode) { append["window_count"] = 2 }
      if mode == "changedCount" { append["window_count"] = 3 }
      func read(_ op:[String:Any],_ view:Int,_ from:Int? = nil) -> [String:Any] {
        var p: [String:Any] = ["native_action":"document","document":op,"view":view,"detail":"ax",
          "planning_generation":mode == "generation" && view >= 3 ? 2:1]
        if let from { p["native_from"] = from }
        return result(call("driver/observe",p))
      }
      if mode == "unbound" {
        XCTAssertTrue(read(append,1).isEmpty,"No previous matching window")
        continue
      }
      let first = read(focus,1)
      var expected: Set<String> = ["native_kind","native_ref","view","focused"]
      if focus["window_count"] != nil { expected.insert("confirmed_count") }
      XCTAssertEqual(Set(first.keys),expected,mode)
      XCTAssertEqual(first["confirmed_count"] as? Int,focus["window_count"] as? Int)
      XCTAssertEqual(first["focused"] as? Bool,mode=="already")
      if mode != "already" {
        XCTAssertEqual(read(focus,2,1)["focused"] as? Bool,false)
        if mode != "declined" {
          call("driver/fence",["open":true,"planning_generation":1,"intent_revision":1])
          approve(action1)
          if mode == "uncertain" { backend.result = nil }
          let receipt = act(["view":2,"verb":"document","operation":focus],view:2)
          if mode == "recovered" { XCTAssertEqual(receipt["status"] as? String,"uncertain") }
          XCTAssertEqual(backend.delivered.count,1,mode)
          backend.result = true
        }
      }
      if mode == "generation" { call("driver/fence",["open":false,"planning_generation":2]) }
      if mode == "closed" { call("driver/fence",["open":false,"planning_generation":1]) }
      if mode == "rebound" { call("driver/target") }
      if mode == "stale" { backend.captureContinuity = 12 }
      if mode == "takeover" { live.human(LiveHumanEvent(kind:.pointerButton,location:CGPoint(x:300,y:300))) }
      let draft = read(append,3)
      guard ["already","behind","noSecondApproval","replay","counted"].contains(mode) else {
        XCTAssertTrue(draft.isEmpty,mode)
        continue
      }
      XCTAssertEqual(draft["native_ref"] as? String,"e2",mode)
      XCTAssertEqual(draft["confirmed_count"] as? Int,append["window_count"] as? Int)
      let refreshed = read(append,4,3)
      XCTAssertEqual(refreshed["native_ref"] as? String,"e2",mode)
      XCTAssertEqual(refreshed["confirmed_count"] as? Int,append["window_count"] as? Int)
      call("driver/fence",["open":true,"planning_generation":1,"intent_revision":1])
      if mode != "noSecondApproval" { approve(action2) }
      _ = act(["view":4,"verb":"document","operation":append],view:4,id:action2)
      XCTAssertEqual(backend.delivered.count,["already","noSecondApproval"].contains(mode) ? 1:2,mode)
      if mode == "replay" { XCTAssertTrue(read(append,5).isEmpty) }
    }
  }

  func testHeadingMustMatchAcrossApprovalAndCannotBeRemoved() {
    let edit = ["kind":"replace_words","scope":"named","heading":"tasks","find":"A","text":"B"]
    checkDocumentAct(edit,other:["kind":"replace_words","scope":"heading","heading":"tasks","find":"A","text":"B"])
    checkDocumentAct(edit,other:["kind":"replace_words","scope":"named","heading":"notes","find":"A","text":"B"])
    checkDocumentAct(edit,other:["kind":"replace","find":"A","text":"B"])
    checkDocumentAct(edit,other:["kind":"replace_words","scope":"named","heading":"tasks","find":"A","text":"C"])
  }

  func testGuardedSelectionBindsItsUnitAndValueToBothReads() {
    let op = ["kind":"replace_selection","unit":"sentence","text":"Done."]
    checkDocumentAct(op,other:["kind":"replace_selection","unit":"text","text":"Done."])
    checkDocumentAct(op,other:["kind":"replace_selection","unit":"sentence","text":"Finished."])
    checkDocumentAct(op,other:["kind":"fill_blank","text":"Done."])
  }

  func testGuardedEditsBindConditionAndWriteAcrossBothReadsAndDispatch() {
    let line = ["kind":"line_after","expected":"Café","text":"Notes"]
    let insert = ["kind":"insert_after","expected":"Café","text":"Notes"]
    checkDocumentAct(line,other:["kind":"line_after","expected":"Cafe\u{301}","text":"Notes"])
    checkDocumentAct(line,other:["kind":"new_line","text":"Notes"])
    let focused = insert.merging(["scope":"focused_editor"]) { $1 }
    checkDocumentAct(focused,other:insert)
    checkDocumentAct(insert,other:focused)
    checkDocumentAct(insert,other:line)
    checkDocumentAct(insert,other:["kind":"insert_after","expected":"Café","text":"Other"])
    checkDocumentAct(["kind":"fill_blank","text":"Notes"],other:insert)
  }

  func testDocumentActRequiresTheSameOperationFromDraftThroughApproval() {
    checkDocumentAct(["kind":"replace","find":"Lunch","text":"Café"],other:["kind":"replace","find":"Lunch","text":"Cafe\u{301}"])
    checkDocumentAct(["kind":"save"],other:["kind":"undo"])
    checkDocumentAct(["kind":"undo"],other:["kind":"save"])
  }

  func testFileListConditionsMustMatchAcrossBothObservationsAndAct() {
    let item = ["action":"select","name":"Lake Map.pdf"]
    let siblings = item.merging(["source":"similar_files"]) { _,v in v }
    let current = item.merging(["source":"folder","parent":"Town"]) { _,v in v }
    let renamed = item.merging(["source":"folder","parent":"town"]) { _,v in v }
    checkDocumentAct(siblings,other:item,kind:"item")
    checkDocumentAct(item,other:current,kind:"item")
    checkDocumentAct(current,other:renamed,kind:"item")
    checkDocumentAct(siblings,other:current,kind:"item")
  }

  func testNewDirectoryProofDoesNotAuthorizeAChangedNameOrOpen() {
    let create = ["action":"create_folder","source":"folder","parent":"Work","name":"North"]
    for (key,value) in [("parent","work"),("name","north"),("action","open_folder")] {
      var other = create
      other[key] = value
      checkDocumentAct(create,other:other,kind:"item")
      checkDocumentAct(other,other:create,kind:"item")
    }
  }

  func testListItemProofSeparatesSelectionAndFolderNavigation() {
    let pick = ["action":"select","name":"Folder"]
    let open = ["action":"open_folder","name":"Folder"]
    checkDocumentAct(pick,other:open,kind:"item")
    checkDocumentAct(open,other:pick,kind:"item")
    let document = ["action":"open_document","name":"Cabin.txt","application":"Writer"]
    checkDocumentAct(document,other:["action":"open_document","name":"Cabin.txt","application":"Other"],kind:"item")
    checkDocumentAct(document,other:["action":"open_document","name":"Other.txt","application":"Writer"],kind:"item")
    checkDocumentAct(document,other:pick,kind:"item")
    checkDocumentAct(["action":"select","name":"Café.pdf"],
      other:["action":"select","name":"Cafe\u{301}.pdf"],kind:"item")
  }

  func testBlankAddressRequiresSeparateVerifiedStageThenTheSameDestination() {
    let stage = ["phase":"stage","address":"https://example.org/","browser":"Brave","source":"blank"]
    var load = stage
    load["phase"] = "load"
    for fault in ["absent","unverified","uncertain","failed","lost","stream","intervening","intent","browser",
      "address","swapped","declined","changed","human","cross","draft","replay","repeat","ok"] {
      setUp()
      backend.repaint?(1,1)
      call("driver/fence",["open":false,"planning_generation":1,"intent_revision":1])
      call("driver/target")
      backend.exactField = "e2"
      func read(_ view: Int, _ op: [String:String], from: Int? = nil) -> [String:Any] {
        var params: [String:Any] = ["view":view,"detail":"ax","planning_generation":1,"native_action":"tab","tab":op]
        if let from { params["native_from"] = from }
        return result(call("driver/observe",params))
      }
      if fault != "absent" {
        for info in [read(1,stage),read(2,stage,from:1)] {
          guard info["confirmed_phase"] as? String == "stage" else { XCTFail("Missing stage"); return }
          XCTAssertEqual(info["confirmed_source"] as? String,"blank")
          XCTAssertEqual(Set(info.keys),["native_kind","native_ref","view","confirmed_phase","confirmed_source"])
        }
        call("driver/fence",["open":true,"planning_generation":1,"intent_revision":1])
        if fault == "unverified" { backend.result = nil }
        if fault == "failed" { backend.result = false }
        approve(action1)
        let receipt = act(["verb":"tab","operation":stage,"view":2],view:2)
        XCTAssertEqual(backend.delivered.count,1,fault)
        backend.result = true
        XCTAssertEqual(receipt["detail"] as? String == "address_staged",!["unverified","failed"].contains(fault))
      }
      let edits = backend.delivered.count
      if fault == "lost" { backend.captureContinuity = nil }
      if fault == "stream" { backend.captureFrame = .init(stream:UUID(),generation:1,revision:1,continuity:9) }
      if fault == "intervening" { _ = call("driver/observe",["view":3,"detail":"ax","planning_generation":1]) }
      var next = load
      if fault == "address" { next["address"] = "https://different.org/" }
      if fault == "browser" { next["browser"] = "Safari" }
      let draft = read(4,next)
      if ["absent","unverified","failed","lost","stream","intervening","address","browser"].contains(fault) {
        XCTAssertTrue(draft.isEmpty,fault)
        continue
      }
      guard draft["confirmed_phase"] as? String == "load" else { XCTFail("Missing load \(fault)"); continue }
      let view = fault == "draft" ? 4 : 5
      if view == 5 {
        let fresh = read(5,fault == "swapped" ? stage : next,from:4)
        if fault == "swapped" { XCTAssertTrue(fresh.isEmpty); continue }
        XCTAssertEqual(fresh["confirmed_phase"] as? String,"load")
      }
      let intent = fault == "intent" ? 2 : 1
      call("driver/fence",["open":true,"planning_generation":1,"intent_revision":intent])
      if fault == "human" { backend.beforeEffect = { [unowned self] in
        self.live.human(LiveHumanEvent(kind:.pointerButton,location:CGPoint(x:500,y:500)))
      }}
      if fault == "changed" { backend.revalidateError = Refusal("changed") }
      if fault == "uncertain" { backend.result = nil }
      let id = fault == "replay" ? action1 : action2
      if fault != "declined" { approve(id) }
      let proposal: [String:Any] = ["verb":"tab","operation":fault == "cross" ? stage : next,"view":view]
      let receipt = act(proposal,intent:intent,view:view,id:id)
      XCTAssertEqual(receipt["detail"] as? String == "address_loaded",["ok","repeat"].contains(fault),fault)
      if ["repeat","uncertain","declined"].contains(fault) {
        call("driver/fence",["open":true,"planning_generation":1,"intent_revision":1])
        let again = String(repeating:"8",count:32)
        approve(again)
        _ = act(proposal,view:view,id:again)
      }
      XCTAssertEqual(backend.delivered.count,edits + (["ok","repeat","uncertain"].contains(fault) ? 1 : 0),fault)
    }
  }

  func testTabRequestBindsBothObservationsThroughApprovalAndNeverChangesIntoAClick() {
    checkDocumentAct(["title":"News"],other:["title":"Other"],kind:"tab")
  }

  func testOpeningANewTabCannotUseASwitchApprovalForTheSameTitle() {
    let link = ["title":"News","disposition":"new_active"]
    let existing = ["title":"News"]
    checkDocumentAct(link,other:existing,kind:"tab")
    checkDocumentAct(existing,other:link,kind:"tab")
    checkDocumentAct(link,other:["title":"Other","disposition":"new_active"],kind:"tab")
  }

  func testTabSourceMustHoldAcrossBothReadsAndApproval() {
    let open = ["title":"River","disposition":"new_active"]
    let fromResults = open.merging(["source":"results"]) { $1 }
    checkDocumentAct(fromResults,other:open,kind:"tab")
    checkDocumentAct(open,other:fromResults,kind:"tab")
    XCTAssertNil(LiveTabTitle(["title":"River","source":"results"]))
    XCTAssertNil(LiveTabTitle(["title":"River","tab_count":3,"source":"results"]))
    XCTAssertNil(LiveTabTitle(["title":"River","disposition":"new_active","source":"other"]))
  }

  func testInventoryCountBindsTabDraftAndApproval() {
    let tab: [String:Any] = ["title":"City","tab_count":3]
    checkDocumentAct(tab,other:["title":"City","tab_count":4],kind:"tab")
    checkDocumentAct(tab,other:["title":"City"],kind:"tab")
    checkDocumentAct(["title":"City"],other:tab,kind:"tab")
  }

  private func checkDocumentAct(_ op: [String:Any], other: [String:Any], kind: String = "document") {
    for mode in ["ok","noField","changed","injected","other","noApproval","arm","stale","takeover","replay",
      "autopilot","revoked","wrongIntent","click","cross"] {
      setUp()
      call("driver/fence", ["open":false,"planning_generation":1])
      call("driver/target")
      if mode != "noField" { backend.exactField = "e2" }
      var read: [String:Any] = ["view":1,"detail":"ax","planning_generation":1,
        "native_action":kind,kind:op]
      let draft = result(call("driver/observe",read))
      if mode == "noField" { XCTAssertTrue(draft.isEmpty); continue }
      guard draft["native_ref"] as? String == "e2" else { XCTFail("No draft"); return }
      var keys: Set<String> = ["view","native_ref","native_kind"]
      if op["tab_count"] != nil { keys.insert("confirmed_count") }
      if op["source"] != nil { keys.insert("confirmed_source") }
      XCTAssertEqual(draft["confirmed_source"] as? String,op["source"] as? String)
      XCTAssertEqual(Set(draft.keys),keys)
      XCTAssertEqual(draft["confirmed_count"] as? Int,op["tab_count"] as? Int)
      read["native_from"] = 1
      read["view"] = 2
      if mode == "changed" { read[kind] = other }
      let fresh = result(call("driver/observe",read))
      if mode == "changed" { XCTAssertTrue(fresh.isEmpty); continue }
      XCTAssertEqual(fresh["view"] as? UInt64,2)
      XCTAssertEqual(fresh["confirmed_count"] as? Int,op["tab_count"] as? Int)
      XCTAssertEqual(fresh["confirmed_source"] as? String,op["source"] as? String)
      let automatic = mode == "autopilot" || mode == "revoked"
      call("driver/fence",["open":true,"planning_generation":1,"intent_revision":1,"autopilot":automatic])
      if mode == "revoked" {
        call("driver/fence",["open":false,"planning_generation":1])
        call("driver/fence",["open":true,"planning_generation":1])
      }
      if mode != "noApproval" && !automatic { approve(action1) }
      if mode == "stale" { backend.captureContinuity = 10 }
      if mode == "takeover" {
        backend.duringRevalidation = { [unowned self] in
          self.live.human(LiveHumanEvent(kind:.pointerButton,location:CGPoint(x:500,y:500)))
        }
      }
      var actWire: [String:Any] = ["view":2,"verb":kind,"operation":mode == "other" ? other : op]
      if mode == "click" { actWire = ["view":2,"verb":"click","ref":"e2"] }
      if mode == "cross" {
        actWire = kind == "tab" ? ["view":2,"verb":"document","operation":["kind":"undo"]]
                               : ["view":2,"verb":"tab","operation":["title":"News"]]
      }
      if mode == "injected" { actWire["keys"] = "return" }
      _ = act(actWire,intent:mode == "wrongIntent" ? 2 : 1,view:2,arm:mode == "arm")
      if mode == "replay" {
        call("driver/fence",["open":true,"planning_generation":1])
        approve(action1)
        _ = act(actWire,view:2)
      }
      XCTAssertEqual(backend.delivered.count,["ok","autopilot","replay"].contains(mode) ? 1 : 0,mode)
    }
  }

  func testHomeSearchVideoNeedsItsOwnVerifiedSubmissionAndContinuousAuthority() {
    for fault in ["ok","unrelated","missing","editOnly","ordinary","uncertain","ordinaryView","lost","intent","capture",
      "human","number","action","generic","replay","revalidated","late","resultOnly"] {
      setUp()
      backend.repaint?(1,1)
      call("driver/fence",["open":false,"planning_generation":1,"intent_revision":1])
      call("driver/target")
      backend.exactField = "e1"
      func movie(_ view: Int, rank: Int = 2, from: Int? = nil) -> [String:Any]? {
        var p: [String:Any] = ["view":view,"detail":"ax","planning_generation":1,
          "native_action":"search_video","result_position":rank]
        if let from { p["native_from"] = from }
        return call("driver/observe",p)?["result"] as? [String:Any]
      }
      if fault == "missing" { XCTAssertNil(movie(1)); continue }
      let query = fault == "ordinary" ? "result_query" : "home_query"
      guard let first = readEdit(1,query)?["result"] as? [String:Any] else {
        XCTFail("Missing home source proof"); return
      }
      XCTAssertEqual(first["confirmed_source"] as? String,query == "home_query" ? "home" : "results")
      XCTAssertNotNil(readEdit(2,query,from:1)?["result"])
      call("driver/fence",["open":true,"planning_generation":1,"intent_revision":1])
      _ = act(["verb":"replace_field","value":"v1","ref":"e1","view":2],value:"lunar tides",view:2)
      XCTAssertEqual(backend.delivered.count,1)
      if fault == "editOnly" { XCTAssertNil(movie(3)); continue }
      backend.exactField = "e2"
      XCTAssertNotNil(readEdit(3,"search_submit")?["result"])
      XCTAssertNotNil(readEdit(4,"search_submit",from:3)?["result"])
      call("driver/fence",["open":true,"planning_generation":1,"intent_revision":1])
      if fault == "uncertain" { backend.result = nil }
      _ = act(["verb":"click","ref":"e2","view":4],view:4,id:action2)
      XCTAssertEqual(backend.delivered.count,2)
      backend.result = true
      backend.exactField = "e3"
      if fault == "ordinaryView" { _ = call("driver/observe",["view":5,"detail":"ax","planning_generation":1]) }
      if fault == "unrelated" { _ = readEdit(5,"search_submit") }
      if fault == "lost" { backend.captureContinuity = 23 }
      if fault == "intent" { call("driver/fence",["open":false,"planning_generation":1,"intent_revision":2]) }
      if fault == "human" { live.human(LiveHumanEvent(kind:.pointerButton,location:CGPoint(x:500,y:500))) }
      let firstResult = movie(6)
      if ["ordinary","uncertain","lost","intent","unrelated","ordinaryView","human"].contains(fault) {
        XCTAssertNil(firstResult,fault); continue
      }
      XCTAssertEqual(firstResult?["native_kind"] as? String,"search_video",fault)
      XCTAssertEqual(firstResult?["confirmed_position"] as? UInt64,2)
      if fault == "capture" { backend.captureContinuity = nil }
      if fault == "generic" {
        XCTAssertNil(call("driver/observe",["view":7,"detail":"ax","planning_generation":1,
          "native_action":"result_link","result_position":2,"native_from":6])?["result"])
        continue
      }
      let checked = movie(7,rank:fault == "number" ? 1 : 2,from:6)
      if ["number","capture"].contains(fault) { XCTAssertNil(checked); continue }
      XCTAssertNotNil(checked)
      backend.rejectResult = fault == "revalidated"
      call("driver/fence",["open":true,"planning_generation":1,"intent_revision":1])
      if fault == "late" { backend.captureContinuity = 99 }
      if fault == "resultOnly" { backend.result = nil }
      let receipt = act(["verb":"click","ref":fault == "action" ? "e2" : "e3","view":7],view:7,id:action3)
      let played = ["ok","replay"].contains(fault)
      XCTAssertEqual(receipt["detail"] as? String == "playback_advanced",played,fault)
      if fault == "replay" { XCTAssertNil(movie(8)) }
      XCTAssertEqual(backend.delivered.count,played || fault == "resultOnly" ? 3 : 2,fault)
    }
  }

  func testPriorResultsAuthorizeOnlyOneReplacementThenAFreshSearch() {
    for fault in ["missing","wrongRef","arm","return","blank","long","capture","stale","draft","uncertain","ok"] {
      setUp()
      backend.repaint?(1,1)
      call("driver/fence",["open":false,"planning_generation":1,"intent_revision":1])
      call("driver/target")
      if fault != "missing" { backend.exactField = "e1" }
      var fallback = false
      backend.projection = { _ in fallback = true; return [:] }
      let draft = readEdit(1,"result_query")
      XCTAssertFalse(fallback)
      if fault == "missing" { XCTAssertNil(draft?["result"]); continue }
      guard let result = draft?["result"] as? [String:Any] else { XCTFail("No prior results"); continue }
      XCTAssertEqual(result["confirmed_source"] as? String,"results")
      if fault == "capture" { backend.captureContinuity = nil }
      let view = fault == "draft" ? 1 : 2
      if view > 1 {
        let fresh = readEdit(2,"result_query",from:1)
        if fault=="capture" { XCTAssertNil(fresh?["result"]); continue }
        XCTAssertNotNil(fresh?["result"])
      }
      call("driver/fence",["open":true,"planning_generation":1,"intent_revision":1])
      if fault == "uncertain" { backend.result = nil }
      if fault == "stale" { backend.rejectQuery = true }
      if fault == "return" {
        _ = act(["verb":"press_key","keys":"return","view":view],view:view)
      } else {
        let value = fault == "blank" ? " " : (fault == "long" ? String(repeating:"x",count:121) : "new query")
        _ = act(["verb":"replace_field","value":"v1","ref":fault=="wrongRef" ? "e2" : "e1","view":view],
          value:value,view:view,arm:fault=="arm")
      }
      XCTAssertEqual(backend.delivered.count,["ok","uncertain"].contains(fault) ? 1 : 0,fault)
      backend.result = true
      backend.exactField = "e2"
      let second = readEdit(3,"search_submit")
      if fault != "ok" { XCTAssertNil(second?["result"],fault); continue }
      XCTAssertNotNil(second?["result"])
      XCTAssertNotNil(readEdit(4,"search_submit",from:3)?["result"])
      call("driver/fence",["open":true,"planning_generation":1,"intent_revision":1])
      _ = act(["verb":"click","ref":"e2","view":4],view:4,id:action2)
      XCTAssertEqual(backend.delivered.count,2)
      XCTAssertEqual(backend.queryChecks,1)
      XCTAssertEqual(backend.searchChecks,1)
    }
  }

  func testSearchSubmitRequiresAnUnbrokenEditAndNewApproval() {
    for fault in ["missing","unverified","armed","intervening","lost","replaced","newIntent","swapped",
      "draft","replayed","wrongRef","wrongVerb","human","closed","declined","uncertain","changed","ok"] {
      setUp()
      backend.repaint?(1,1)
      call("driver/fence",["open":false,"planning_generation":1,"intent_revision":1])
      call("driver/target")
      _ = call("driver/observe",["view":1,"detail":"ax","planning_generation":1])
      if fault != "missing" {
        call("driver/fence",["open":true,"planning_generation":1,"intent_revision":1])
        if fault == "unverified" { backend.result = nil }
        _ = act(["verb":"replace_field","value":"v1","ref":"e1","view":1],value:"test phrase",arm:fault=="armed")
        XCTAssertEqual(backend.delivered.count,1)
        backend.result = true
      }
      let edits = backend.delivered.count
      if fault == "lost" { backend.captureContinuity = nil }
      if fault == "replaced" { backend.captureFrame = .init(stream:UUID(),generation:1,revision:1,continuity:9) }
      if fault == "intervening" { _ = call("driver/observe",["view":2,"detail":"ax","planning_generation":1]) }
      backend.exactField = "e2"
      let draft = readEdit(3,"search_submit")
      if ["missing","unverified","armed","lost","replaced","intervening"].contains(fault) {
        XCTAssertNil(draft?["result"],fault)
        continue
      }
      guard draft?["result"] != nil else { XCTFail("Missing native submit draft \(fault)"); continue }
      if fault == "swapped" { backend.exactField = "e3" }
      let view = fault == "draft" ? 3 : 4
      if view == 4 {
        let fresh = readEdit(4,"search_submit",from:3)
        if fault == "swapped" { XCTAssertNil(fresh?["result"]); continue }
        XCTAssertNotNil(fresh?["result"])
      }
      let intent = fault == "newIntent" ? 2 : 1
      call("driver/fence",["open":true,"planning_generation":1,"intent_revision":intent])
      backend.repaint?(1,2)
      if fault == "human" { backend.beforeEffect = { [unowned self] in
        self.live.human(LiveHumanEvent(kind:.pointerButton,location:CGPoint(x:540,y:460)))
      }}
      if fault == "closed" { call("driver/fence",["open":false,"planning_generation":1]) }
      if fault == "uncertain" { backend.result = nil }
      if fault == "changed" { backend.revalidateError = Refusal("changed") }
      autoApprove = fault != "declined"
      let button: [String:Any] = ["verb":"click","ref":fault=="wrongRef" ? "e4":"e2","view":view]
      let proposal: [String:Any] = fault=="wrongVerb" ? ["verb":"press_key","keys":"return","view":view] : button
      _ = act(proposal,intent:intent,view:view,id:action2)
      if ["replayed","uncertain"].contains(fault) {
        call("driver/fence",["open":true,"planning_generation":1,"intent_revision":1])
        _ = act(proposal,view:view,id:String(repeating:"6",count:32))
      }
      XCTAssertEqual(backend.delivered.count,edits + (["ok","uncertain","replayed"].contains(fault) ? 1 : 0),fault)
      XCTAssertEqual(backend.searchChecks,["human","changed","ok","uncertain","replayed"].contains(fault) ? 1 : 0,fault)
    }
  }

  private final class PaintClock: @unchecked Sendable {
    var time: TimeInterval = 0
    var wake: (() -> Void)?
    func advance(_ delay: TimeInterval) {
      time += delay
      wake?()
    }
  }

  func testDocumentReturnMayAlignOnlyBeforeTheFirstRead() {
    let clock = PaintClock()
    resetSession(clock)
    let stream = UUID()
    backend.captureFrame = .init(stream:stream,generation:1,revision:1,continuity:9)
    backend.repaint?(1,1)
    var x = 0
    func paint() {
      guard clock.time >= 0.024, self.backend.captureFrame?.revision == 1 else { return }
      self.backend.captureFrame = .init(stream:stream,generation:1,revision:2,continuity:9)
      self.backend.repaint?(1,2)
    }
    clock.wake = paint
    backend.duringNativeRead = {
      x += 1
      clock.advance(0.050)
    }
    defer { clock.wake = nil }
    beginEdit("newline")
    XCTAssertEqual(x,1)
    let first = clock.time
    XCTAssertGreaterThanOrEqual(first,0.074)
    XCTAssertLessThan(first,0.085)
    XCTAssertEqual(result(readEdit(2,"newline",from:1))["native_ref"] as? String,"e2")
    XCTAssertEqual(clock.time-first,0.050,accuracy:0.0001)
    XCTAssertEqual(x,2)
    call("driver/fence",["open":true,"planning_generation":1])
    _ = act(["verb":"press_key","keys":"return","view":2],view:2)
    XCTAssertEqual(backend.delivered.count,1)
  }

  func testDocumentReturnQuietOrDelayedStartsOnceWithACurrentStamp() {
    for state in ["quiet","delayed","absent","above","overshoot","replaced","rebound","gap","rollback","same","interrupted","panel","stop","closed"] {
      let clock = PaintClock()
      resetSession(clock)
      let stream = UUID()
      func sample(_ revision: UInt64, streamID: UUID, generation: UInt64 = 1, continuity: UInt64 = 9) {
        self.backend.captureFrame = .init(stream:streamID,generation:generation,revision:revision,continuity:continuity)
      }
      sample(3,streamID:stream)
      backend.repaint?(1,3)
      call("driver/fence",["open":false,"planning_generation":1])
      call("driver/target")
      backend.exactField = "e2"
      var reads = 0
      backend.duringNativeRead = { reads += 1 }
      var injected = false
      clock.wake = { [unowned self] in
        if injected {
          if state == "delayed" && clock.time >= 0.040 { self.backend.repaint?(1,4) }
          return
        }
        injected = true
        switch state {
        case "delayed","absent": sample(4,streamID:stream)
        case "above": self.backend.repaint?(1,4)
        case "overshoot":
          clock.time += 0.250
          sample(4,streamID:stream)
          self.backend.repaint?(1,4)
        case "replaced": sample(4,streamID:UUID())
        case "rebound": sample(4,streamID:stream,generation:2)
        case "gap": sample(4,streamID:stream,continuity:10)
        case "rollback": sample(2,streamID:stream)
        case "same": self.backend.repaint?(1,3)
        case "interrupted": self.live.human(LiveHumanEvent(kind:.pointerButton,location:CGPoint(x:500,y:500)))
        case "panel": self.live.receive(self.line("driver/fence",["island_rects":[[0,0,200,150]]]))
        case "stop": self.live.receive(self.line("driver/stop"))
        case "closed": self.live.receive(self.line("driver/fence",["open":false,"planning_generation":2]))
        default: break
        }
      }
      let response = readEdit(1,"newline")
      clock.wake = nil
      let expected = ["quiet","same","delayed"].contains(state)
      XCTAssertEqual(response?["result"] != nil,expected,state)
      XCTAssertEqual(reads,expected ? 1 : 0,state)
      XCTAssertTrue(injected,state)
      XCTAssertTrue(backend.delivered.isEmpty,state)
      if state == "delayed" {
        XCTAssertTrue((0.040...0.046).contains(clock.time))
      } else if state == "overshoot" {
        XCTAssertEqual(clock.time,0.255,accuracy:0.0001)
      } else if ["quiet","same","absent"].contains(state) {
        XCTAssertEqual(clock.time,0.240,accuracy:0.0001,state)
      } else {
        XCTAssertLessThan(clock.time,0.01,state)
      }
    }
  }

  func testDocumentReturnRefusesANoticeFromAnotherBindingBeforeReading() {
    backend.repaint?(3,1)
    call("driver/fence",["open":false,"planning_generation":1])
    call("driver/target")
    backend.exactField = "e2"
    backend.duringNativeRead = { XCTFail("The local stamp still belongs to generation one") }
    XCTAssertNil(readEdit(1,"newline")?["result"])
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testDocumentReturnSeesCaptureChangesBeforeAnAsynchronousNotice() {
    let stream = UUID()
    for frame: LiveCapture.ReadStamp? in [.init(stream:stream,generation:1,revision:2,continuity:9),
      .init(stream:stream,generation:2,revision:1,continuity:9),
      .init(stream:stream,generation:1,revision:1,continuity:10),
      .init(stream:UUID(),generation:1,revision:1,continuity:9),nil] {
      setUp()
      backend.captureFrame = .init(stream:stream,generation:1,revision:1,continuity:9)
      backend.repaint?(1,1)
      beginEdit("newline")
      backend.duringNativeRead = { [weak backend] in backend?.captureFrame = frame }
      XCTAssertNil(readEdit(2,"newline",from:1)?["result"])
      call("driver/fence",["open":true,"planning_generation":1])
      _ = act(["verb":"press_key","keys":"return","view":2],view:2)
      XCTAssertTrue(backend.delivered.isEmpty)
    }
  }

  func testDocumentReturnRetainsStreamAcrossRefreshAndAtDispatch() {
    for fault in ["refresh","dispatch","paint","rollback"] {
      setUp()
      let id = UUID()
      backend.captureFrame = .init(stream:id,generation:1,revision:3,continuity:9)
      beginEdit("newline")
      backend.captureFrame = .init(stream:fault == "refresh" ? UUID() : id,generation:1,revision:4,continuity:9)
      let second = readEdit(2,"newline",from:1)
      if fault == "refresh" { XCTAssertNil(second?["result"]); continue }
      XCTAssertNotNil(second?["result"])
      call("driver/fence",["open":true,"planning_generation":1])
      backend.beforeEffect = { [weak backend] in
        backend?.captureFrame = .init(stream:fault == "dispatch" ? UUID() : id,generation:1,
          revision:fault == "rollback" ? 3 : 5,continuity:9)
      }
      _ = act(["verb":"press_key","keys":"return","view":2],view:2)
      XCTAssertEqual(backend.delivered.count,fault == "paint" ? 1 : 0,fault)
    }
  }

  func testDocumentReturnRejectsPaintInsideEitherRead() {
    for view in [1,2] {
      setUp()
      backend.repaint?(1,1)
      call("driver/fence", ["open":false, "planning_generation":1])
      call("driver/target")
      backend.exactField = "e2"
      if view == 2 { XCTAssertNotNil(readEdit(1,"newline")?["result"]) }
      backend.duringNativeRead = { [weak backend] in backend?.repaint?(1,2) }
      XCTAssertNil(readEdit(view,"newline",from:view == 2 ? 1 : nil)?["result"])
      call("driver/fence",["open":true,"planning_generation":1])
      _ = act(["verb":"press_key","keys":"return","view":view],view:view)
      XCTAssertTrue(backend.delivered.isEmpty)
    }
  }

  func testDocumentReturnAdmitsOnlyTheRecheckedStandaloneKey() {
    for fault in ["draft","arm","other","chord","text","frame","rebind","missing","ok"] {
      setUp()
      backend.repaint?(1,1)
      beginEdit("newline")
      let view = fault == "draft" ? 1 : 2
      if view == 2 { XCTAssertEqual(result(readEdit(2,"newline",from:1))["native_ref"] as? String,"e2") }
      call("driver/fence",["open":true,"planning_generation":1])
      if fault == "frame" { backend.repaint?(1,2) }
      if fault == "rebind" { backend.repaint?(2,1) }
      if fault == "missing" { backend.exactField = nil }
      let keys = fault == "chord" ? "shift+return" : fault == "other" ? "tab" : "return"
      let key: [String:Any] = ["verb":"press_key","keys":keys,"view":view]
      let proposal = fault == "text" ? ["verb":"type_text","value":"v1","view":view] as [String:Any] : key
      _ = act(proposal,value:fault == "text" ? "line" : nil,view:view,arm:fault == "arm")
      XCTAssertEqual(backend.delivered.count,["ok","frame"].contains(fault) ? 1 : 0,fault)
      XCTAssertEqual(backend.documentChecks,["ok","frame","missing"].contains(fault) ? 1 : 0,fault)
    }
  }

  func testMissingNativePlayerCannotFallBackToPixels() {
    call("driver/fence", ["open":false, "planning_generation":1])
    call("driver/target")
    backend.exactField = nil
    var observed = false
    backend.projection = { view in observed = true; return ["view":view,"withheld":NSNull()] }
    XCTAssertNil(readEdit(1,"pause")?["result"])
    XCTAssertNil(readEdit(2,"resume")?["result"])
    XCTAssertFalse(observed)
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testRevealCannotSpendAnOrdinaryClickOrGrantTheFollowingPress() {
    for mode in ["ok","wrong","malformed","changed","ordinary","unapproved","missing","click","arm",
      "after","before","stale","intervening","intent","lost","uncertain","unapprovedPress","replay","human","ref"] {
      setUp()
      autoApprove = false
      backend.playerNeedsReveal = mode != "ordinary"
      backend.repaint?(3,1)
      beginEdit("resume")
      if mode == "changed" { backend.playerNeedsReveal = false }
      let second = readEdit(2,"resume",from:1)
      if mode == "changed" {
        XCTAssertNil(second?["result"])
        continue
      }
      XCTAssertEqual(result(second)["native_kind"] as? String,mode == "ordinary" ? "resume" : "reveal")
      if mode == "missing" {
        XCTAssertNil(readEdit(3,"resume_revealed")?["result"])
        continue
      }
      call("driver/fence",["open":true,"planning_generation":1,"intent_revision":1])
      if mode != "unapproved" { approve(action1) }
      var move: [String:Any] = ["verb":"reveal","view":2,"operation":["ref":mode=="wrong" ? "e1":"e2"]]
      if mode == "malformed" { move["operation"]=["ref":"e2","at":[5,5]] as [String:Any] }
      if mode == "click" { move=["verb":"click","view":2,"ref":"e2"] }
      if mode == "before" { backend.repaint?(4,1) }
      if mode == "uncertain" { backend.result=nil }
      let receipt=act(move,view:2,arm:mode=="arm")
      if ["wrong","malformed","ordinary","unapproved","click","arm","before"].contains(mode) {
        XCTAssertTrue(backend.delivered.isEmpty,mode)
        continue
      }
      XCTAssertEqual(backend.delivered,[.reveal(ref:"e2")],mode)
      XCTAssertEqual(receipt["effects"] as? Int,1,mode)
      backend.playerNeedsReveal=false
      if mode == "after" { backend.repaint?(4,1) }
      if mode == "intervening" { _ = watching(3,1) }
      if mode == "lost" { backend.captureContinuity = nil }
      if mode == "human" { live.human(LiveHumanEvent(kind:.pointerButton,location:CGPoint(x:500,y:500))) }
      if mode == "ref" { backend.exactField="e4" }
      let first = readEdit(4,"resume_revealed")
      if ["after","intervening","lost","uncertain","human","ref"].contains(mode) {
        XCTAssertNil(first?["result"],mode)
        XCTAssertNil(readEdit(5,"resume_revealed")?["result"],mode)
        continue
      }
      XCTAssertNotNil(first?["result"],mode)
      XCTAssertNotNil(readEdit(5,"resume_revealed",from:4)?["result"],mode)
      let intent = mode == "intent" ? 2 : 1
      call("driver/fence",["open":true,"planning_generation":1,"intent_revision":intent])
      let key=mode=="replay" ? action1:action2
      if mode != "unapprovedPress" { approve(key) }
      if mode == "stale" { backend.repaint?(5,1) }
      _ = act(["verb":"click","view":5,"ref":"e2"],intent:intent,view:5,id:key)
      XCTAssertEqual(backend.delivered.count,mode=="ok" ? 2 : 1,mode)
      if mode=="ok" { XCTAssertEqual(backend.delivered.last,.click(ref:"e2")) }
    }
    autoApprove = true
  }

  func testNativePlaybackRequiresOneFreshBoundButtonAndTheSameCapture() {
    for kind in ["pause","resume"] {
    for fault in ["draft","ref","generic","arm","capture","reacquire","covered","takeover","ok"] {
      setUp()
      backend.repaint?(3,1)
      beginEdit(kind)
      backend.repaint?(3,2)
      let view = fault == "draft" ? 1 : 2
      if view == 2 { XCTAssertEqual(result(readEdit(2,kind,from:1))["native_ref"] as? String,"e2") }
      call("driver/fence",["open":true,"planning_generation":1])
      backend.repaint?(fault == "capture" ? 4 : 3,3)
      backend.duringRevalidation = { [unowned self] in
        self.backend.repaint?(fault == "reacquire" ? 4 : 3,4)
        if fault == "takeover" { self.live.human(LiveHumanEvent(kind:.pointerButton,location:CGPoint(x:500,y:500))) }
        if fault == "covered" { self.live.receive(self.line("driver/fence",["island_rects":[[0,0,300,240]]])) }
      }
      let click: [String:Any] = ["verb":"click","view":view,"ref":fault == "ref" ? "e1" : "e2"]
      let key: [String:Any] = ["verb":"press_key","keys":"space","view":view]
      _ = act(fault == "generic" ? key : click,view:view,arm:fault == "arm")
      XCTAssertEqual(backend.delivered.count,fault == "ok" ? 1 : 0,fault)
    }
    }
  }

  func testExactEditMovingIslandDuringRevalidationCannotPost() {
    beginEdit()
    XCTAssertNotNil(readEdit(2, from:1)?["result"])
    call("driver/fence", ["open":true,"planning_generation":1])
    approve(action1)
    backend.duringRevalidation = { [weak self] in
      guard let self else { return }
      self.live.receive(self.line("driver/fence", ["island_rects":[[0,0,300,240]]]))
    }
    let proposal: [String:Any] = ["verb":"replace_field","value":"v1","view":2,"ref":"e2"]
    live.receive(line("driver/act", ["binding":binding(view:2),"proposal":proposal,"value":"x"]))
    drain()
    XCTAssertEqual(backend.refChecks, 1)
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testNativeActionNeverSurvivesAStreamReplacement() {
    backend.repaint?(1,9)
    beginEdit()
    backend.repaint?(2,1)
    XCTAssertNil(readEdit(2,from:1)?["result"])
    XCTAssertTrue(backend.delivered.isEmpty)
  }

  func testPlanningInputCancelsInferenceWithoutOpeningTheFence() {
    call("driver/fence", ["open":false, "planning_generation":1])
    call("driver/target")
    XCTAssertNotNil(watching(1, 1)?["result"])
    XCTAssertFalse(live.isFenceOpen)
    live.human(LiveHumanEvent(kind: .key, keyCode:123))
    live.human(LiveHumanEvent(kind: .key, keyCode:123, isKeyUp:true))
    drain()
    sink.lock()
    let notes = sent.filter { $0["method"] as? String == "driver/takeover" }
    sink.unlock()
    XCTAssertEqual(notes.count, 1)
    XCTAssertEqual((notes.first?["params"] as? [String: Any])?["reason"] as? String, "keyboard")
    // An already queued refresh must not reset takeover in this plan.
    XCTAssertNil(watching(2, 1)?["result"])
    XCTAssertNil(call("driver/observe", ["view":3, "detail":"ax"])?["result"])
    XCTAssertEqual(result(call("driver/fence", ["open":true, "planning_generation":1]))["open"] as? Bool, false)
    call("driver/fence", ["open":false, "planning_generation":2])
    XCTAssertNil(watching(4, 1)?["result"])
    XCTAssertNotNil(watching(5, 2)?["result"])
    XCTAssertEqual(result(call("driver/fence", ["open":true, "planning_generation":2]))["open"] as? Bool, true)
  }

  func testPlanningInputDuringReadInvalidatesTheReadItself() {
    call("driver/fence", ["open":false, "planning_generation":1])
    call("driver/target")
    backend.projection = { [weak self] view in
      self?.live.human(LiveHumanEvent(kind: .scroll, location: CGPoint(x: 50, y: 60)))
      return ["view": view, "withheld": NSNull()]
    }
    XCTAssertNil(watching(1, 1)?["result"])
    XCTAssertFalse(live.isFenceOpen)
    XCTAssertEqual(result(call("driver/fence", ["open":true, "planning_generation":1]))["open"] as? Bool, false)
  }

  func testPlanningInputExemptsIslandAndStopsWatchingAtGoalEnd() {
    call("driver/fence", ["open":false, "planning_generation":4, "island_rects":[[20,20,120,80]]])
    call("driver/target")
    XCTAssertNotNil(watching(1, 4)?["result"])
    live.human(LiveHumanEvent(kind: .pointerButton, location: CGPoint(x: 60, y: 50)))
    XCTAssertNotNil(watching(2, 4)?["result"])
    call("driver/fence", ["open":false, "planning_generation":4])
    live.human(LiveHumanEvent(kind: .key, keyCode: 0))
    drain()
    sink.lock()
    let notes = sent.filter { $0["method"] as? String == "driver/takeover" }
    sink.unlock()
    XCTAssertTrue(notes.isEmpty)
  }

  func testNothingIsTakeoverWhileFenceCueAndActAreAllIdle() {
    call("driver/target")
    live.human(LiveHumanEvent(kind: .key, keyCode: 0)); drain()
    sink.lock(); XCTAssertEqual(sent.count, 1); sink.unlock()
  }

  func testIslandRectsAreExemptAndKeysAreNeverExempt() {
    ready()
    call("driver/fence", ["open": true, "planning_generation": 1, "island_rects": [[100, 100, 200, 50]]])
    live.human(LiveHumanEvent(kind: .pointerMove, location: CGPoint(x: 150, y: 120)))
    XCTAssertTrue(live.isFenceOpen)
    live.human(LiveHumanEvent(kind: .pointerMove, location: CGPoint(x: 150, y: 400)))
    XCTAssertFalse(live.isFenceOpen)
  }

  func testKeyboardAndEscapeReasons() {
    XCTAssertEqual(LiveSession.takeoverReason(LiveHumanEvent(kind: .key, keyCode: 53), releasing: false, cuePending: false), "escape")
    XCTAssertEqual(LiveSession.takeoverReason(LiveHumanEvent(kind: .key, keyCode: 0), releasing: false, cuePending: false), "keyboard")
    XCTAssertEqual(LiveSession.takeoverReason(LiveHumanEvent(kind: .scroll), releasing: false, cuePending: false), "pointer")
    // ⌘ alone is part of ⌘↵ while a cue is pending, but not otherwise.
    let cmd = LiveHumanEvent(kind: .flags, flags: .maskCommand)
    XCTAssertNil(LiveSession.takeoverReason(cmd, releasing: false, cuePending: true))
    XCTAssertEqual(LiveSession.takeoverReason(cmd, releasing: false, cuePending: false), "keyboard")
    XCTAssertEqual(LiveSession.takeoverReason(LiveHumanEvent(kind: .flags, flags: [.maskCommand, .maskShift]), releasing: true, cuePending: true), "keyboard")
    // The Return key-up after an approval is exempt only while releasing.
    let up = LiveHumanEvent(kind: .key, keyCode: 36, isKeyUp: true)
    XCTAssertNil(LiveSession.takeoverReason(up, releasing: true, cuePending: true))
    XCTAssertEqual(LiveSession.takeoverReason(up, releasing: false, cuePending: true), "keyboard")
  }

  func testTakeoverDuringAnActStopsBeforePostingAndLatchesUntilObserve() {
    ready()
    let gate = DispatchSemaphore(value: 0), started = DispatchSemaphore(value: 0)
    final class Blocking: LiveBackend, @unchecked Sendable {
      let started: DispatchSemaphore, gate: DispatchSemaphore
      var posted = false
      init(_ s: DispatchSemaphore, _ g: DispatchSemaphore) { started = s; gate = g }
      func bindTarget() throws -> LiveTargetInfo { LiveTargetInfo(app: "A", windowTitle: "A") }
      func observe(view: UInt64, detail: String, crop: [Int]?, exempt: [CGRect]) throws -> [String: Any] { [:] }
      func revalidate(view: UInt64, ref: String, exempt: [CGRect]) throws {}
      func deliver(_ act: LiveAct, view: UInt64, id: String, checkDelivery: (_ sent: Bool) throws -> Void) throws -> Bool? {
        started.signal(); gate.wait()
        try checkDelivery(false)
        posted = true
        return true
      }
      func dial(view: UInt64, ref: String, op: String, value: Double?) throws -> (value: Double, min: Double, max: Double) { (0, 0, 1) }
    }
    let blocking = Blocking(started, gate)
    // The replacement session uses the same fake approval keys as the
    // original. A key on the test Mac cannot satisfy or delay this test.
    var config = LiveSession.Config()
    config.keysUp = { [unowned self] in keysUp }
    live = LiveSession(session: session, backend: blocking, capture: capture, config:config, send: { [unowned self] in sink.lock(); sent.append($0); sink.unlock() }, onEnd: {})
    nextID = 2
    call("driver/target"); call("driver/observe", ["view": 1, "detail": "ax"])
    call("driver/fence", ["open": true, "planning_generation": 1])
    approve(action1)
    live.receive(line("driver/act", ["binding": binding(), "proposal": click]))
    XCTAssertEqual(started.wait(timeout: .now() + 1), .success)
    live.human(LiveHumanEvent(kind: .key, keyCode: 0))
    gate.signal(); drain()
    XCTAssertFalse(blocking.posted)
    sink.lock(); let receipts = sent.compactMap { $0["result"] as? [String: Any] }.filter { $0["action_id"] != nil }; sink.unlock()
    XCTAssertEqual(receipts.last?["effects"] as? Int, 0)
    XCTAssertEqual(result(call("driver/fence", ["open": true, "planning_generation": 1]))["open"] as? Bool, false)
    XCTAssertNotNil(call("driver/observe", ["view": 2, "detail": "ax"])?["result"]) // fresh observation clears the latch
    XCTAssertEqual(result(call("driver/fence", ["open": true, "planning_generation": 1]))["open"] as? Bool, true)
  }

  // MARK: cue
  func testApprovalIsSentOnlyAfterKeysAreReleased() {
    ready()
    XCTAssertEqual(result(call("driver/cue", ["action_id": action1, "pending": true]))["pending"] as? Bool, true)
    XCTAssertEqual(capture.starts, 1)
    _ = capture.handler?(.approve); drain()
    sink.lock()
    let confirmed = sent.last?["params"] as? [String: Any]
    sink.unlock()
    XCTAssertEqual(confirmed?["approved"] as? Bool, true)
    XCTAssertEqual(confirmed?["action_id"] as? String, action1)
    XCTAssertFalse(live.isCuePending); XCTAssertGreaterThanOrEqual(capture.stops, 1)
  }

  /// The Host raises a question before the app has drawn it. A ⌘↵ in between was for something else.
  func testAQuestionIsApprovedOnlyOnceItIsOnScreen() {
    ready()
    let up = result(call("driver/cue", ["action_id": action1, "pending": true, "await_shown": true]))
    XCTAssertEqual(up["pending"] as? Bool, true); XCTAssertEqual(up["waits"] as? Bool, true)
    func confirmed() -> Int { sink.lock(); defer { sink.unlock() }; return sent.filter { $0["method"] as? String == "driver/confirmed" }.count }
    XCTAssertEqual(capture.handler?(.approve), true, "swallowed, so no app takes it as Send"); drain()
    XCTAssertEqual(confirmed(), 0)
    XCTAssertEqual(result(call("driver/cue", ["action_id": action2, "shown": true]))["pending"] as? Bool, false, "another question")
    XCTAssertEqual(capture.handler?(.approve), true); drain()
    XCTAssertEqual(confirmed(), 0)
    XCTAssertTrue(live.isCuePending, "the question stays up")
    XCTAssertEqual(result(call("driver/cue", ["action_id": action1, "shown": true]))["pending"] as? Bool, true)
    _ = capture.handler?(.approve); drain()
    XCTAssertEqual(confirmed(), 1)
    // Escape never waits.
    call("driver/cue", ["action_id": action2, "pending": true, "await_shown": true])
    _ = capture.handler?(.decline); drain()
    XCTAssertEqual(confirmed(), 2)
    XCTAssertFalse(live.isCuePending)
  }

  /// A press meant for a question that just closed can't approve the one that follows it.
  func testALatePressNeverApprovesTheNextQuestion() {
    for closed in ["approved", "declined", "taken down"] {
      let clock = PaintClock()
      resetSession(clock, gap: 1)
      ready()
      call("driver/cue", ["action_id": action1, "pending": true])
      switch closed {
      case "approved": _ = capture.handler?(.approve); drain()
      case "declined": _ = capture.handler?(.decline); drain()
      default: call("driver/cue", ["action_id": action1, "pending": false])
      }
      XCTAssertFalse(live.isCuePending)
      XCTAssertNotNil(call("driver/cue", ["action_id": action2, "pending": true])?["result"], closed)
      clock.advance(0.9)
      XCTAssertEqual(capture.handler?(.approve), true, closed); drain()
      XCTAssertTrue(live.isCuePending, closed)
      clock.advance(0.2)
      _ = capture.handler?(.approve); drain()
      XCTAssertFalse(live.isCuePending, closed)
      sink.lock(); let last = sent.last?["params"] as? [String: Any]; sink.unlock()
      XCTAssertEqual(last?["action_id"] as? String, action2, closed)
      XCTAssertEqual(last?["approved"] as? Bool, true, closed)
    }
  }

  func testApprovalWithKeysStillDownIsNotApproved() {
    ready(); keysUp = false
    call("driver/cue", ["action_id": action1, "pending": true])
    _ = capture.handler?(.approve); drain()
    sink.lock(); let confirmed = sent.last?["params"] as? [String: Any]; sink.unlock()
    XCTAssertEqual(confirmed?["approved"] as? Bool, false)
  }

  func testDeclineSendsFalseAndFeedsTheEscapeCounter() {
    ready()
    call("driver/cue", ["action_id": action1, "pending": true])
    _ = capture.handler?(.decline); drain()
    sink.lock(); let confirmed = sent.last?["params"] as? [String: Any]; let e = escapes; sink.unlock()
    XCTAssertEqual(confirmed?["approved"] as? Bool, false); XCTAssertEqual(e, 1)
  }

  func testTakeoverInvalidatesAPendingCueAndNeverConfirms() {
    ready()
    call("driver/cue", ["action_id": action1, "pending": true])
    live.human(LiveHumanEvent(kind: .pointerButton, location: CGPoint(x: 900, y: 900))); drain()
    XCTAssertFalse(live.isCuePending)
    _ = capture.handler?(.approve) // handler was dropped by stop(); even if invoked late it is ignored
    drain()
    sink.lock(); let methods = sent.compactMap { $0["method"] as? String }; sink.unlock()
    XCTAssertEqual(methods, ["driver/takeover"])
  }

  func testObserveAndFenceOpenAreRefusedWhileCuePending() {
    ready()
    call("driver/cue", ["action_id": action1, "pending": true])
    XCTAssertEqual(error(call("driver/observe", ["view": 2, "detail": "ax"])), "not_allowed")
    XCTAssertEqual(result(call("driver/fence", ["open": true, "planning_generation": 1]))["open"] as? Bool, false)
    call("driver/cue", ["action_id": action1, "pending": false])
    XCTAssertFalse(live.isCuePending)
  }

  func testCueRetirementIsSpecificToTheActionEvenAfterApproval() {
    ready(); autoApprove = false
    let on = call("driver/cue", ["action_id":action2,"pending":true,"planning_generation":1])
    XCTAssertEqual(result(on)["pending"] as? Bool,true)
    call("driver/cue", ["action_id":action1,"pending":false])
    XCTAssertTrue(live.isCuePending)
    XCTAssertNotNil(capture.handler)
    _ = capture.handler?(.approve); drain()
    call("driver/cue", ["action_id":action1,"pending":false])
    XCTAssertEqual(act(click,id:action2)["status"] as? String,"verified")
    XCTAssertEqual(backend.delivered.count,1)
  }

  func testCueRetirementCanNeverRevokeAnUnrelatedPreparedNavigation() {
    browserCue()
    call("driver/cue", ["action_id":action2,"pending":false])
    XCTAssertTrue(live.isCuePending)
    _ = capture.handler?(.approve); drain()
    call("driver/cue", ["action_id":action2,"pending":false])
    XCTAssertEqual(result(call("driver/navigate",navBinding))["accepted"] as? Bool,true)
    XCTAssertEqual(backend.navigated.count,1)
  }

  func testCueRetirementOnNewGenerationDisarmsBrowserImmediately() {
    browserCue()
    let late = capture.handler
    call("driver/fence", ["open":false,"planning_generation":2,"intent_revision":1])
    XCTAssertFalse(live.isCuePending)
    XCTAssertNil(capture.handler)
    XCTAssertEqual(late?(.approve), true, "swallowed: the app in front could take it as Send"); drain()
    XCTAssertFalse(sent.contains { $0["method"] as? String == "driver/confirmed" })
    XCTAssertTrue(backend.navigated.isEmpty)
  }

  func testCueRetirementOldFencesCannotRevokeTheCurrentListenerOrApproval() {
    for open in [true, false] {
      setUp(); ready(); autoApprove = false
      call("driver/fence", ["open": false, "planning_generation": 2, "intent_revision": 4])
      call("driver/cue", ["action_id": action2, "pending": true, "planning_generation": 2])
      let late: [String: Any] = ["open": open, "planning_generation": 1,
        "intent_revision": 1, "island_rects": [[0, 0, 990, 990]]]
      XCTAssertEqual(result(call("driver/fence", late))["open"] as? Bool, false)
      XCTAssertTrue(live.isCuePending)
      XCTAssertEqual(capture.handler?(.approve), true); drain()
      call("driver/fence", late)
      XCTAssertEqual(result(call("driver/fence", ["open": true, "planning_generation": 2]))["open"] as? Bool, true)
      XCTAssertEqual(act(click, gen: 2, intent: 4, id: action2)["status"] as? String, "verified")
      XCTAssertTrue(backend.exempt.isEmpty)
      XCTAssertEqual(backend.delivered.count, 1)
    }
  }

  func testCueRetirementOldCloseCannotDiscardANewerBrowserDestination() {
    call("driver/fence", ["open": false, "planning_generation": 2, "intent_revision": 7])
    let nav: [String: Any] = ["app_bundle": "com.apple.TextEdit", "planning_generation": 2, "intent_revision": 7]
    let binding: [String: Any] = ["action_id": action2, "planning_generation": 2, "intent_revision": 7]
    call("driver/cue", ["action_id": action2, "pending": true, "navigation": nav])
    call("driver/fence", ["open": false, "planning_generation": 1, "intent_revision": 1])
    XCTAssertEqual(capture.handler?(.approve), true); drain()
    call("driver/fence", ["open": false, "planning_generation": 1, "intent_revision": 1])
    XCTAssertEqual(result(call("driver/navigate", binding))["accepted"] as? Bool, true)
  }

  func testCueRetirementRejectsAnAlreadyRetiredOrMalformedGeneration() {
    for value:Any in [1,3,-1,true,"2",NSNull()] {
      setUp(); ready()
      call("driver/fence", ["open":false,"planning_generation":2,"intent_revision":1])
      let reply=call("driver/cue", ["action_id":action1,"pending":true,"planning_generation":value])
      XCTAssertEqual(error(reply),"not_allowed")
      XCTAssertEqual(capture.starts,0)
      XCTAssertFalse(live.isCuePending)
    }
  }

  func testCueRetirementFencesAQueuedLegacyOrCurrentCue() {
    for legacy in [false,true] {
      for next in [1,2] {
        setUp(); ready()
        let blocked=DispatchSemaphore(value:0)
        live.actionQueue.async { _=blocked.wait(timeout:.now()+2) }
        var cue:[String:Any]=["action_id":action1,"pending":true]
        if !legacy {cue["planning_generation"]=1}
        live.receive(line("driver/cue",cue))
        live.receive(line("driver/fence",["open":false,"planning_generation":next,"intent_revision":1]))
        blocked.signal();drain()
        XCTAssertEqual(capture.starts,0)
        XCTAssertFalse(live.isCuePending)
        XCTAssertNil(capture.handler)
      }
    }
  }

  func testCueRetirementDuringTapStartupLeavesNoTapOrApproval() {
    for stop in [true,false] {
      setUp();ready()
      capture.beforeInstall = { [unowned self] in
        if stop { live.receive(line("driver/stop")) }
        else { live.receive(line("driver/fence",["open":false,"planning_generation":2,"intent_revision":1])) }
      }
      let outcome=call("driver/cue",["action_id":action1,"pending":true,"planning_generation":1])
      XCTAssertNotEqual(result(outcome)["pending"] as? Bool,true)
      XCTAssertNil(capture.handler)
      XCTAssertFalse(live.isCuePending)
    }
  }

  func testCueRetirementByAKeyBeforeTheQuestionIsUpDecidesNothing() {
    for key: LiveCueKey in [.approve, .decline] {
      setUp(); ready()
      var swallowed: Bool?
      capture.afterInstall = { [unowned self] in swallowed = capture.handler?(key) }
      XCTAssertEqual(error(call("driver/cue", ["action_id": action1, "pending": true])), "not_allowed")
      XCTAssertEqual(swallowed, key == .approve)
      XCTAssertFalse(live.isCuePending)
      XCTAssertNil(capture.handler)
      XCTAssertFalse(sent.contains { $0["method"] as? String == "driver/confirmed" })
    }
  }

  func testCueRetirementDuringReleaseCannotDisarmTheNextListener() {
    ready(); autoApprove = false
    call("driver/cue", ["action_id": action1, "pending": true])
    let blocked = DispatchSemaphore(value: 0)
    live.notifyQueue.async { _ = blocked.wait(timeout: .now() + 2) }
    _ = capture.handler?(.approve)
    live.receive(line("driver/cue", ["action_id": action1, "pending": false]))
    live.actionQueue.sync {}
    live.receive(line("driver/cue", ["action_id": action2, "pending": true]))
    live.actionQueue.sync {}
    blocked.signal(); drain()
    XCTAssertNotNil(capture.handler)
    XCTAssertFalse(sent.contains { $0["method"] as? String == "driver/confirmed" })
    _ = capture.handler?(.approve); drain()
    XCTAssertEqual(act(click, id: action2)["status"] as? String, "verified")
  }

  func testCueRetirementOnRebindDisallowsAnOldKeyEvenInTheSameGeneration() {
    ready(); autoApprove = false
    call("driver/cue", ["action_id": action1, "pending": true])
    let old = capture.handler
    call("driver/target")
    XCTAssertEqual(old?(.decline), false, "Escape always reaches the app in front")
    XCTAssertEqual(old?(.approve), true, "swallowed: the app in front could take it as Send"); drain()
    XCTAssertFalse(live.isCuePending)
    XCTAssertNil(capture.handler)
    XCTAssertFalse(sent.contains { $0["method"] as? String == "driver/confirmed" })
  }

  func testCueRetirementEscapeAndLostTapDuringReleaseStillCancel() {
    for key: LiveCueKey in [.decline, .tapLost] {
      setUp(); ready(); autoApprove = false
      call("driver/cue", ["action_id": action1, "pending": true])
      let blocked = DispatchSemaphore(value: 0)
      live.notifyQueue.async { _ = blocked.wait(timeout: .now() + 2) }
      XCTAssertEqual(capture.handler?(.approve), true)
      XCTAssertEqual(capture.handler?(key), true)
      blocked.signal(); drain()
      XCTAssertNil(capture.handler)
      XCTAssertFalse(live.isCuePending)
      XCTAssertEqual(escapes, key == .decline ? 1 : 0)
      XCTAssertFalse(sent.contains { ($0["params"] as? [String: Any])?["approved"] as? Bool == true })
      XCTAssertNotEqual(act(click)["status"] as? String, "verified")
      XCTAssertTrue(backend.delivered.isEmpty)
    }
  }

  func testCueNeedsATapAndAHexActionId() {
    ready(); capture.canStart = false
    XCTAssertEqual(error(call("driver/cue", ["action_id": action1, "pending": true])), "tap_unavailable")
    XCTAssertFalse(live.isCuePending)
    XCTAssertNil(call("driver/cue", ["action_id": "zz", "pending": true])); XCTAssertEqual(ended, 1)
  }

  func testTapLossInvalidatesCueAndNotifiesTakeover() {
    ready()
    call("driver/cue", ["action_id": action1, "pending": true])
    _ = capture.handler?(.tapLost); drain()
    sink.lock(); let note = sent.last; sink.unlock()
    XCTAssertEqual((note?["params"] as? [String: Any])?["reason"] as? String, "tap_lost")
  }

  // MARK: dial
  func testDialIsRefusedWhileCuePendingOrTakeoverLatchedButEndStillWorks() {
    call("driver/target")
    let ok = result(call("driver/dial", ["view": 1, "ref": "e1", "op": "begin"]))
    XCTAssertEqual(ok["value"] as? Double, 0.5)
    call("driver/cue", ["action_id": action1, "pending": true])
    XCTAssertEqual(error(call("driver/dial", ["view": 1, "ref": "e1", "op": "set", "value": 0.4])), "not_allowed")
    call("driver/cue", ["action_id": action1, "pending": false])
    live.human(LiveHumanEvent(kind: .pointerButton)) // no fence/cue/act ⇒ not a takeover
    call("driver/fence", ["open": true, "planning_generation": 1])
    live.human(LiveHumanEvent(kind: .pointerButton, location: CGPoint(x: 9, y: 9)))
    drain()   // the takeover notification is sent off-thread; let it land before the next reply
    XCTAssertEqual(error(call("driver/dial", ["view": 1, "ref": "e1", "op": "set", "value": 0.4])), "not_allowed")
    XCTAssertNotNil(call("driver/dial", ["view": 1, "ref": "e1", "op": "revert"])?["result"])
  }

  /// `probe` is accepted on the wire, and is refused in exactly the states `begin` is: no target, a pending
  /// cue, a latched takeover. (An open fence alone is fine: the person's own drag runs with no goal.)
  func testProbeIsOnTheWireAndRefusedLikeBegin() {
    XCTAssertEqual(error(call("driver/dial", ["view": 1, "ref": "e1", "op": "probe"])), "not_allowed")   // not bound yet
    call("driver/target")
    let ok = result(call("driver/dial", ["view": 1, "ref": "e1", "op": "probe"]))
    XCTAssertEqual([ok["value"] as? Double, ok["min"] as? Double, ok["max"] as? Double], [0.5, 0, 1])
    XCTAssertEqual(backend.dialOps, ["probe"])
    call("driver/cue", ["action_id": action1, "pending": true])
    XCTAssertEqual(error(call("driver/dial", ["view": 1, "ref": "e1", "op": "probe"])), "not_allowed")
    call("driver/cue", ["action_id": action1, "pending": false])
    call("driver/fence", ["open": true, "planning_generation": 1])
    live.human(LiveHumanEvent(kind: .pointerButton, location: CGPoint(x: 9, y: 9)))
    drain()
    XCTAssertEqual(error(call("driver/dial", ["view": 1, "ref": "e1", "op": "probe"])), "not_allowed")
    XCTAssertEqual(backend.dialOps, ["probe"], "refused probes never reach the backend")
  }

  func testShutdownSilencesEverything() {
    ready(); live.shutdown()
    XCTAssertNil(call("driver/observe", ["view": 2, "detail": "ax"]))
    XCTAssertFalse(live.isFenceOpen)
  }

  // MARK: key classification
  private final class TestPorts: @unchecked Sendable {
    var endpoints: [LiveKeyCapture.Endpoint] = []
    var events: [LiveCueKey] = []
    var removed: [Int] = []
    var now: TimeInterval = 1
    lazy var tap = LiveKeyCapture(uptime: { [weak self] in self?.now ?? 100 }, makePort: { [weak self] e in
      guard let self else { return nil }
      self.endpoints.append(e)
      let id = self.endpoints.count
      return .init(install: { true }, remove: { [weak self] in self?.removed.append(id) })
    })
    func arm(_ serial: Int, accept: Bool = true, retireImmediately: Bool = false) {
      XCTAssertTrue(tap.start(serial: serial) { [weak self] key in
        guard let self else { return false }
        self.events.append(key)
        if retireImmediately || key == .tapLost { self.tap.stop(through: serial) }
        return accept
      })
    }
    func key(_ code: Int64, _ endpoint: Int = 1, up: Bool = false, repeating: Bool = false) -> Bool {
      endpoints[endpoint - 1].receive(.key(code, code == 53 || up ? [] : .maskCommand, up: up, autorepeat: repeating))
    }
  }

  func testTapPairingReleaseAfterDeclineOrStopConsumesJustTheMatchingUp() {
    for code: Int64 in [53, 36, 76] {
      let p = TestPorts()
      p.arm(1, retireImmediately: code == 53)
      XCTAssertTrue(p.key(code))
      if code != 53 { p.tap.stop(through: 1) }
      XCTAssertTrue(p.removed.isEmpty)
      XCTAssertFalse(p.key(code == 53 ? 23 : 53))
      XCTAssertFalse(p.key(23, up: true))
      XCTAssertTrue(p.key(code, repeating: true))
      XCTAssertTrue(p.key(code, up: true))
      XCTAssertFalse(p.key(code, up: true))
      XCTAssertTrue(p.removed.isEmpty, "it still has a late ⌘↵ to swallow")
      p.now += 1.1
      XCTAssertFalse(p.key(code))
      XCTAssertEqual(p.removed, [1])
      XCTAssertEqual(p.events, [code == 53 ? .decline : .approve])
    }
  }

  func testTapPairingPredatingRepeatsRejectedDownsAndDoubleEscapePassThrough() {
    let p = TestPorts()
    p.arm(1, accept: false, retireImmediately: true)
    XCTAssertFalse(p.key(36, repeating: true))
    XCTAssertFalse(p.key(36, up: true))
    XCTAssertFalse(p.key(36))
    XCTAssertFalse(p.key(36, up: true))
    p.arm(2, retireImmediately: true)
    XCTAssertEqual(p.removed, [1])
    XCTAssertTrue(p.key(53, 2))
    XCTAssertFalse(p.key(53, 2)) // fresh Escape must reach the global hard-stop handler
    XCTAssertFalse(p.key(53, 2, up: true))
    p.now += 1.1
    XCTAssertFalse(p.key(53, 2))
    XCTAssertEqual(p.events, [.approve, .decline])
    XCTAssertEqual(p.removed, [1, 2])
  }

  func testTapPairingDoesNotOutliveLossOrTwoSecondsWithoutASign() {
    for lost in [true, false] {
      let p = TestPorts()
      p.arm(1, retireImmediately: true)
      XCTAssertTrue(p.key(36))
      p.now += 1.9
      XCTAssertTrue(p.key(36, repeating: true))
      if lost { XCTAssertFalse(p.endpoints[0].receive(.lost)) } else { p.now += 2.1 }
      XCTAssertFalse(p.key(36, up: true))
      XCTAssertEqual(p.events, [.approve])
      XCTAssertEqual(p.removed, [1])
    }
  }

  func testTapPairingSupersessionHandlesEitherTapOrder() {
    for oldFirst in [false, true] {
      let p = TestPorts()
      p.arm(1, retireImmediately: true)
      XCTAssertTrue(p.key(36))
      p.arm(2)
      XCTAssertTrue(p.removed.isEmpty)
      if oldFirst { XCTAssertFalse(p.key(36, 1)) }
      XCTAssertTrue(p.key(36, 2))
      XCTAssertEqual(p.removed, [1])
      XCTAssertFalse(p.key(36, 1, up: true))
      XCTAssertTrue(p.key(36, 2, up: true))
      XCTAssertEqual(p.events, [.approve, .approve])
      p.tap.stop(through: 2)
    }
  }

  func testTapOwnershipStopBeforeOrDuringCreationCannotInstallAnOldTap() {
    for stopBefore in [false, true] {
      var tap: LiveKeyCapture!
      var installs = 0, removals = 0
      var endpoint: LiveKeyCapture.Endpoint?
      tap = LiveKeyCapture { e in
        endpoint = e
        if !stopBefore { tap.stop(through: 1) }
        return .init(install: { installs += 1; return true }, remove: { removals += 1 })
      }
      if stopBefore { tap.stop(through: 1) }
      XCTAssertFalse(tap.start(serial: 1) { _ in XCTFail("retired callback"); return true })
      XCTAssertEqual(installs, 0)
      XCTAssertEqual(removals, stopBefore ? 0 : 1)
      XCTAssertFalse(endpoint?.receive(.key(36, .maskCommand, up: false, autorepeat: false)) ?? false)
      tap = nil
    }
  }

  func testTapOwnershipOldCallbacksAndOldStopCannotTouchAReplacement() {
    var endpoints: [LiveKeyCapture.Endpoint] = []
    var removals = 0
    let tap = LiveKeyCapture { endpoint in
      endpoints.append(endpoint)
      return .init(install: { true }, remove: { removals += 1 })
    }
    XCTAssertTrue(tap.start(serial: 1) { _ in XCTFail("retired callback"); return true })
    tap.stop(through: 1)
    XCTAssertTrue(tap.start(serial: 2) { key in XCTAssertEqual(key, .approve); return true })
    let down = LiveKeyCapture.Input.key(36, .maskCommand, up: false, autorepeat: false)
    let up = LiveKeyCapture.Input.key(36, [], up: true, autorepeat: false)
    XCTAssertFalse(endpoints[0].receive(.lost))
    XCTAssertFalse(endpoints[0].receive(.key(53, [], up: false, autorepeat: false)))
    XCTAssertFalse(endpoints[0].receive(down))
    XCTAssertFalse(endpoints[1].receive(up))
    tap.stop(through: 1)
    XCTAssertEqual(removals, 1)
    XCTAssertTrue(endpoints[1].receive(down))
    XCTAssertTrue(endpoints[1].receive(up))
    tap.stop(through: 2)
    XCTAssertFalse(endpoints[1].receive(.lost))
    XCTAssertFalse(endpoints[1].receive(down))
    XCTAssertEqual(removals, 2)
  }

  func testLateCommandReturnIsSwallowedForASecondAndDecidesNothing() {
    for code: Int64 in [36, 76] {
      let p = TestPorts()
      p.arm(1)
      p.tap.stop(through: 1)
      for _ in 0..<2 {
        p.now += 0.45
        XCTAssertTrue(p.key(code))
        XCTAssertTrue(p.key(code, repeating: true))
        XCTAssertTrue(p.key(code, up: true))
      }
      XCTAssertTrue(p.removed.isEmpty)
      p.now += 0.2
      XCTAssertFalse(p.key(code), "a second later ⌘↵ belongs to the app in front again")
      XCTAssertFalse(p.key(code, up: true))
      XCTAssertEqual(p.removed, [1])
      XCTAssertTrue(p.events.isEmpty)
    }
  }

  func testAReturnHeldForLongNeverReachesTheAppInFront() {
    for code: Int64 in [36, 76] {
      let p = TestPorts()
      p.arm(1, retireImmediately: true)
      XCTAssertTrue(p.key(code))
      for _ in 0..<100 {
        p.now += 0.1
        XCTAssertTrue(p.key(code, repeating: true))
        // ⌘ went up first.
        XCTAssertTrue(p.endpoints[0].receive(.key(code, [], up: false, autorepeat: true)))
      }
      XCTAssertTrue(p.removed.isEmpty)
      XCTAssertFalse(p.key(53), "Escape still gets through")
      let other: Int64 = code == 36 ? 76 : 36
      XCTAssertTrue(p.endpoints[0].receive(.key(other, [], up: false, autorepeat: false)), "nor the other one")
      XCTAssertTrue(p.key(other, up: true))
      XCTAssertTrue(p.key(code, up: true))
      XCTAssertEqual(p.removed, [1])
      XCTAssertEqual(p.events, [.approve])
    }
  }

  func testLatePlainReturnIsSwallowedForTheSameSecond() {
    let p = TestPorts()
    p.arm(1)
    p.tap.stop(through: 1)
    for code: Int64 in [36, 76] {
      XCTAssertTrue(p.endpoints[0].receive(.key(code, [], up: false, autorepeat: false)))
      XCTAssertTrue(p.key(code, up: true))
    }
    p.now += 1.1
    XCTAssertFalse(p.endpoints[0].receive(.key(36, [], up: false, autorepeat: false)))
    XCTAssertTrue(p.events.isEmpty)
  }

  func testLateTapPassesEverythingButReturn() {
    let p = TestPorts()
    p.arm(1)
    p.tap.stop(through: 1)
    let others: [(Int64, CGEventFlags)] = [(53, []), (53, .maskCommand), (36, .maskShift), (36, [.maskCommand, .maskShift]), (0, .maskCommand)]
    for (code, flags) in others {
      for (up, repeating) in [(false, false), (false, true), (true, false)] {
        XCTAssertFalse(p.endpoints[0].receive(.key(code, flags, up: up, autorepeat: repeating)), "\(code) \(flags)")
      }
    }
    XCTAssertFalse(p.key(36, repeating: true), "the app has this press already, so it keeps the repeats")
    XCTAssertFalse(p.key(36, up: true), "and the release")
    XCTAssertTrue(p.events.isEmpty)
  }

  func testLatePressStillHeldAfterTheSecondIsFinishedAsAPair() {
    let p = TestPorts()
    p.arm(1)
    p.tap.stop(through: 1)
    p.now += 0.9
    XCTAssertTrue(p.key(36))
    p.now += 1.5
    XCTAssertFalse(p.key(0), "only Return")
    XCTAssertTrue(p.key(36, repeating: true))
    XCTAssertTrue(p.removed.isEmpty)
    XCTAssertTrue(p.key(36, up: true))
    XCTAssertEqual(p.removed, [1])
    XCTAssertTrue(p.events.isEmpty)
  }

  func testLateTapGivesCommandReturnToANewQuestionAtOnce() {
    for held in [false, true] {
      for oldFirst in [false, true] {
        let p = TestPorts()
        p.arm(1)
        p.tap.stop(through: 1)
        if held { XCTAssertTrue(p.key(36)) }
        p.arm(2)
        if held {
          XCTAssertFalse(p.key(36, 2, repeating: true), "a press from before this question can't approve it")
          XCTAssertTrue(p.key(36, 1, repeating: true))
          XCTAssertFalse(p.key(36, 2, up: true))
          XCTAssertTrue(p.key(36, 1, up: true))
        }
        XCTAssertEqual(p.removed, [1])
        XCTAssertTrue(p.events.isEmpty)
        if oldFirst { XCTAssertFalse(p.key(36, 1)) }
        XCTAssertTrue(p.key(36, 2))
        XCTAssertTrue(p.key(36, 2, up: true))
        XCTAssertEqual(p.events, [.approve])
      }
    }
  }

  func testLateTapStaysWhenTheNextQuestionCannotListen() {
    var endpoints: [LiveKeyCapture.Endpoint] = []
    let tap = LiveKeyCapture(makePort: { endpoint in
      endpoints.append(endpoint)
      return .init(install: { endpoints.count == 1 }, remove: {})
    })
    XCTAssertTrue(tap.start(serial: 1) { _ in XCTFail("no question waits"); return true })
    tap.stop(through: 1)
    XCTAssertFalse(tap.start(serial: 2) { _ in XCTFail("no question waits"); return true })
    XCTAssertTrue(endpoints[0].receive(.key(36, .maskCommand, up: false, autorepeat: false)))
    XCTAssertTrue(endpoints[0].receive(.key(36, [], up: true, autorepeat: false)))
  }

  func testLateTapOutlivesTheSessionAndIsAlwaysRemoved() {
    for (sessionEnds, held) in [(true, false), (false, false), (true, true), (false, true)] {
      let gone = expectation(description: "removed, session ends \(sessionEnds), held \(held)")
      var endpoint: LiveKeyCapture.Endpoint?
      var tap: LiveKeyCapture? = LiveKeyCapture(makePort: { e in
        endpoint = e
        return .init(install: { true }, remove: { gone.fulfill() })
      })
      XCTAssertEqual(tap?.start(serial: 1) { _ in XCTFail("no question waits"); return true }, true)
      tap?.stop(through: 1)
      if sessionEnds { tap = nil }
      XCTAssertEqual(endpoint?.receive(.key(36, .maskCommand, up: false, autorepeat: false)), true)
      if !held { XCTAssertEqual(endpoint?.receive(.key(36, [], up: true, autorepeat: false)), true) }
      wait(for: [gone], timeout: 5)
      XCTAssertEqual(endpoint?.receive(.key(36, .maskCommand, up: false, autorepeat: false)), false)
      withExtendedLifetime(tap) {}
    }
  }

  func testTapOwnershipFailedInstallOrInactiveSessionPassesThrough() {
    var endpoints: [LiveKeyCapture.Endpoint] = []
    var removals = 0
    let tap = LiveKeyCapture { endpoint in
      endpoints.append(endpoint)
      return .init(install: { endpoints.count > 1 }, remove: { removals += 1 })
    }
    XCTAssertFalse(tap.start(serial: 1) { _ in XCTFail("install failed"); return true })
    XCTAssertEqual(removals, 1)
    XCTAssertFalse(endpoints[0].receive(.key(53, [], up: false, autorepeat: false)))
    XCTAssertTrue(tap.start(serial: 2) { _ in false })
    XCTAssertFalse(endpoints[1].receive(.key(36, .maskCommand, up: false, autorepeat: false)))
    XCTAssertFalse(endpoints[1].receive(.key(36, [], up: true, autorepeat: false)))
    tap.stop(through: 2)
  }

  func testTapOwnershipTeardownRemovesPortBeforeOpaqueContextIsReleased() {
    var endpoint: LiveKeyCapture.Endpoint?
    var removals = 0
    var tap: LiveKeyCapture? = LiveKeyCapture { e in
      endpoint = e
      return .init(install: { true }, remove: { removals += 1 })
    }
    XCTAssertEqual(tap?.start(serial: 1) { _ in true }, true)
    tap = nil
    XCTAssertEqual(removals, 1)
    XCTAssertEqual(endpoint?.receive(.key(53, [], up: false, autorepeat: false)), false)
  }

  func testKeyClassification() {
    func c(_ code: Int64, _ flags: CGEventFlags, up: Bool = false, repeat r: Bool = false, consumed: Set<Int64> = []) -> LiveKeyCapture.Decision {
      LiveKeyCapture.classify(keyCode: code, flags: flags, isKeyUp: up, autorepeat: r, consumedDown: consumed)
    }
    XCTAssertEqual(c(36, .maskCommand), .approve)
    XCTAssertEqual(c(76, [.maskCommand, .maskNumericPad, .maskNonCoalesced]), .approve)
    XCTAssertEqual(c(36, [.maskCommand, .maskAlphaShift]), .approve)
    XCTAssertEqual(c(36, [.maskCommand, .maskShift]), .pass)
    XCTAssertEqual(c(36, []), .pass)
    XCTAssertEqual(c(36, [.maskCommand], repeat: true), .consumeSilently)
    XCTAssertEqual(c(53, []), .decline)
    XCTAssertEqual(c(53, [.maskAlphaShift]), .decline)
    XCTAssertEqual(c(53, .maskShift), .pass)
    XCTAssertEqual(c(53, .maskCommand), .pass)
    XCTAssertEqual(c(0, .maskCommand), .pass)
    XCTAssertEqual(c(36, [], up: true, consumed: [36]), .consumeSilently)
    XCTAssertEqual(c(36, [], up: true), .pass)
  }

  // MARK: registry wiring
  func testRegistryRoutesRequestsAndSurvivesEnd() throws {
    var sockets = [Int32](repeating: -1, count: 2)
    XCTAssertEqual(socketpair(AF_UNIX, SOCK_STREAM, 0, &sockets), 0)
    defer { close(sockets[0]); close(sockets[1]) }
    let registry = DriverRegistry()
    let fake = FakeBackend()
    registry.backendFactory = { fake }
    registry.captureFactory = { FakeCapture() }
    XCTAssertTrue(registry.reserve(session, channel: sockets[0], lease: ActionLease()))
    _ = Wire.firstLine(fd: sockets[1], limit: 512, timeout: 1)
    registry.receive(session, line("driver/target"))
    let data = try XCTUnwrap(Wire.firstLine(fd: sockets[1], limit: 4096, timeout: 2))
    let reply = try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [String: Any])
    XCTAssertEqual((reply["result"] as? [String: Any])?["app"] as? String, "Calculator")
    registry.receive(session, line("driver/bogus"))
    let ending = Wire.firstLine(fd: sockets[1], limit: 512, timeout: 1)
    XCTAssertTrue(ending.map { String(decoding: $0, as: UTF8.self).contains("driver/ended") } == true)
    XCTAssertTrue(registry.admitOperation()); registry.finishOperation()
  }

  // MARK: C2 fixtures shared with the Rust host

  private func repoFile(_ path: String) -> URL {
    var root = URL(fileURLWithPath: #filePath)
    for _ in 0..<5 { root.deleteLastPathComponent() }
    return root.appendingPathComponent(path)
  }
  private func canonical(_ object: Any) throws -> String {
    String(decoding: try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]), as: UTF8.self)
  }

  /// Replays the exact request lines the Rust host sends (docs/apexdriver/fixtures/c2-host-requests.jsonl, asserted
  /// against the host by `c2_host_requests_match_the_committed_fixture_the_helper_replays`) into a real
  /// `LiveSession`, with ⌘↵ pressed when the cue goes up, and compares everything the helper sends back to
  /// c2-helper-lines.jsonl, which the Rust host's `c2_helper_lines_drive_the_host_flow_to_the_end` parses with its own types.
  func testHostRequestFixtureIsAcceptedAndRepliesMatchTheCommittedLines() throws {
    let requests = try String(contentsOf: repoFile("docs/apexdriver/fixtures/c2-host-requests.jsonl"), encoding: .utf8)
      .split(separator: "\n").map(String.init)
    XCTAssertGreaterThanOrEqual(requests.count, 9)
    let node = LiveNode<Int>(role: "AXButton", label: "Blue adapter", frame: CGRect(x: 10, y: 10, width: 40, height: 20),
                             actions: ["AXPress"], handle: 1)
    let geometry = try LiveGeometry(windowFrame: CGRect(x: 0, y: 0, width: 200, height: 100), scale: 1,
                                    imageSize: IntSize(200, 100), generation: 1)
    backend.projection = { view in
      let (obs, _) = LiveObservationBuilder.build(view: view, scene: 4, app: "Calculator", windowTitle: "Calculator",
                                                  geometry: geometry, nodes: [node], image: nil)
      return (try? JSONSerialization.jsonObject(with: JSONEncoder().encode(obs))) as? [String: Any] ?? [:]
    }
    autoApprove = false
    for line in requests {
      live.receive(Data(line.utf8)); drain()
      let request = try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any])
      if request["method"] as? String == "driver/cue", (request["params"] as? [String: Any])?["shown"] as? Bool == true {
        _ = capture.handler?(.approve); drain()   // the person's ⌘↵, once the question is on screen
      }
    }
    XCTAssertEqual(backend.delivered, [.click(ref: "e1")])
    XCTAssertEqual(backend.dialOps, ["begin", "probe"])   // the host's By Feel probe is accepted, in order
    XCTAssertEqual(ended, 1)   // the fixture ends with driver/stop
    sink.lock(); let replies = sent; sink.unlock()
    let produced = try replies.map { try canonical($0) }.joined(separator: "\n") + "\n"
    let path = repoFile("docs/apexdriver/fixtures/c2-helper-lines.jsonl")
    if ProcessInfo.processInfo.environment["APEX_WRITE_FIXTURES"] != nil { try produced.write(to: path, atomically: true, encoding: .utf8) }
    XCTAssertEqual(try String(contentsOf: path, encoding: .utf8), produced, "regenerate with APEX_WRITE_FIXTURES=1")
  }

  // MARK: review fixes

  /// A cue the host never clears (expired on its side, lost message) must not keep ⌘↵/Esc captured.
  func testHelperExpiresAStaleCueAndDestroysTheTap() throws {
    var config = LiveSession.Config()
    config.cueWindow = 0.15
    let capture = FakeCapture()
    let local = LiveSession(session: session, backend: backend, capture: capture, config: config,
                            send: { [unowned self] in sink.lock(); sent.append($0); sink.unlock() }, onEnd: {})
    func go(_ method: String, _ extra: [String: Any]) {
      var params = extra; params["session"] = session
      local.receive(try! JSONSerialization.data(withJSONObject: ["jsonrpc": "2.0", "id": nextID, "method": method, "params": params] as [String: Any]))
      nextID += 1
      local.actionQueue.sync {}
    }
    go("driver/target", [:])
    go("driver/cue", ["action_id": action1, "pending": true])
    XCTAssertTrue(local.isCuePending)
    XCTAssertEqual(capture.stops, 0)
    let deadline = Date().addingTimeInterval(3)
    while local.isCuePending, Date() < deadline { Thread.sleep(forTimeInterval: 0.02) }
    XCTAssertFalse(local.isCuePending)
    XCTAssertEqual(capture.stops, 1)
    XCTAssertNil(capture.handler)
  }

  /// Several threads write lines (reader, action queue, notifications); the transport must see whole lines.
  func testOutputLinesNeverInterleave() {
    let inside = NSLock()
    var active = 0, overlapped = false, lines = 0
    let local = LiveSession(session: session, backend: backend, capture: capture,
      send: { _ in
        inside.lock(); active += 1; if active > 1 { overlapped = true }; lines += 1; inside.unlock()
        Thread.sleep(forTimeInterval: 0.002)   // a slow, chunked write
        inside.lock(); active -= 1; inside.unlock()
      }, onEnd: {})
    var params: [String: Any] = ["session": session, "open": false, "planning_generation": 1]
    let fence = { (id: Int) in
      params["session"] = self.session
      local.receive(try! JSONSerialization.data(withJSONObject: ["jsonrpc": "2.0", "id": id, "method": "driver/fence", "params": params] as [String: Any]))
    }
    // Fence replies come from the reader thread; notifications come from the notify queue at the same time.
    let group = DispatchGroup()
    group.enter()
    DispatchQueue.global().async { for id in 2...21 { fence(id) }; group.leave() }
    group.enter()
    DispatchQueue.global().async {
      // notifyForTest already enqueues the write. An extra async hop lets
      // the sync barrier run before some actual writes have been queued.
      for _ in 0..<20 { local.notifyForTest() }
      local.notifyQueue.sync {}
      group.leave()
    }
    group.wait()
    XCTAssertFalse(overlapped, "two lines were written at the same time")
    XCTAssertEqual(lines, 40)
  }

  func testDefaultBackendFailsClosed() {
    let b = LiveUnwiredBackend()
    XCTAssertThrowsError(try b.bindTarget())
    XCTAssertThrowsError(try b.deliver(.click(ref: "e1"), view: 1, id: "x", checkDelivery: { _ in }))
  }
}
#endif
