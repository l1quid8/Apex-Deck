#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
@testable import SpikeCore
@testable import SpikeApp

/// `driver/desktop`, `driver/idle` and the exact-window form of `driver/target`. (`FakeBackend` is final, so this
/// has its own small one.)
private final class DeskBackend: LiveBackend, @unchecked Sendable {
  var desktops = [Bool](), hints = [LiveTargetHint?](), delivered = [LiveAct]()
  var boundIsFront = true
  var bindError: Error?
  func desktop(image: Bool) -> [String: Any] {
    desktops.append(image)
    return ["windows": [["id": "w1", "app": "Finder"]], "apps": ["Finder"], "image": NSNull()]
  }
  func bindTarget() throws -> LiveTargetInfo { LiveTargetInfo(app: "Calculator", windowTitle: "Calculator") }
  func bindTarget(hint: LiveTargetHint?) throws -> LiveTargetInfo {
    hints.append(hint)
    if let bindError { throw bindError }
    return try bindTarget()
  }
  func observe(view: UInt64, detail: String, crop: [Int]?, exempt: [CGRect]) throws -> [String: Any] {
    ["view": view, "withheld": NSNull()]
  }
  func revalidate(view: UInt64, ref: String, exempt: [CGRect]) throws {}
  func deliver(_ act: LiveAct, view: UInt64, id: String, checkDelivery: (_ sent: Bool) throws -> Void) throws -> Bool? {
    try checkDelivery(false)
    delivered.append(act)
    return true
  }
  func dial(view: UInt64, ref: String, op: String, value: Double?) throws -> (value: Double, min: Double, max: Double) {
    throw Refusal("not_allowed")
  }
}

private final class Hands: @unchecked Sendable {
  var time: TimeInterval = 100
  var held = false
}

final class LiveDesktopSessionTests: XCTestCase {
  private let session = String(repeating: "a", count: 64)
  private let action = String(repeating: "1", count: 32)
  private var backend = DeskBackend()
  private var capture = FakeCapture()
  private var hands = Hands()
  private var sent = [[String: Any]]()
  private var ended = 0
  private let sink = NSLock()
  private var live: LiveSession!
  private var nextID = 2

  override func setUp() {
    backend = DeskBackend(); capture = FakeCapture(); hands = Hands(); sent = []; ended = 0; nextID = 2
    let hands = hands
    var config = LiveSession.Config()
    config.releaseTimeout = 0.05; config.releasePoll = 0.005; config.questionGap = 0
    config.keysUp = { true }
    config.held = { hands.held }
    config.uptime = { hands.time }
    config.sleep = { hands.time += $0 }
    live = LiveSession(session: session, backend: backend, capture: capture, config: config,
      send: { [unowned self] in sink.lock(); sent.append($0); sink.unlock() },
      onEscape: {},
      onEnd: { [unowned self] in sink.lock(); ended += 1; sink.unlock() })
  }

  private func drain() { live.actionQueue.sync {}; live.notifyQueue.sync {} }
  @discardableResult private func call(_ method: String, _ extra: [String: Any] = [:]) -> [String: Any]? {
    var params = extra; params["session"] = session
    let id = nextID; nextID += 1
    let line = try! JSONSerialization.data(withJSONObject: ["jsonrpc": "2.0", "id": id, "method": method, "params": params])
    live.receive(line)
    drain()
    sink.lock(); defer { sink.unlock() }
    return sent.last { $0["id"] as? Int == id }
  }
  private func result(_ r: [String: Any]?) -> [String: Any] { (r?["result"] as? [String: Any]) ?? [:] }
  private func error(_ r: [String: Any]?) -> String? { (r?["error"] as? [String: Any])?["message"] as? String }
  private func idle() -> Int { (result(call("driver/idle"))["idle_ms"] as? Int) ?? -1 }
  private func ready() {
    XCTAssertEqual(result(call("driver/target"))["bound"] as? Bool, true)
    XCTAssertNotNil(call("driver/observe", ["view": 1, "detail": "ax"])?["result"])
    XCTAssertEqual(result(call("driver/fence", ["open": true, "planning_generation": 1]))["open"] as? Bool, true)
  }
  private let click: [String: Any] = ["verb": "click", "view": 1, "ref": "e1"]
  private func act() -> [String: Any] {
    let binding: [String: Any] = ["owner": ["kind": "driver_session", "session": session], "planning_generation": 1,
      "intent_revision": 1, "view": 1, "action_id": action]
    return result(call("driver/act", ["binding": binding, "proposal": click]))
  }
  private func touch() { live.human(LiveHumanEvent(kind: .pointerMove, location: CGPoint(x: 900, y: 900))); drain() }

  func testDesktopAndIdleNeedNoBindingAndKeepTheSession() {
    XCTAssertEqual((result(call("driver/desktop", ["image": false]))["windows"] as? [Any])?.count, 1)
    XCTAssertNotNil(result(call("driver/desktop", ["image": true]))["apps"])
    XCTAssertEqual(backend.desktops, [false, true])
    XCTAssertEqual(result(call("driver/idle"))["front"] as? Bool, false, "nothing bound")
    XCTAssertTrue(backend.hints.isEmpty)
    XCTAssertEqual(ended, 0)
  }

  func testMalformedParamsEndTheReservation() {
    let bad: [(String, [String: Any])] = [
      ("driver/desktop", [:]), ("driver/desktop", ["image": 1]), ("driver/desktop", ["image": "yes"]),
      ("driver/desktop", ["image": true, "extra": 1]), ("driver/idle", ["extra": 1]),
      ("driver/target", ["pid": 5, "bundle_id": "com.apple.TextEdit", "exact": true]),
      ("driver/target", ["pid": 5, "bundle_id": "com.apple.TextEdit", "window": 7, "exact": 1]),
    ]
    for (method, params) in bad {
      setUp()
      XCTAssertNil(call(method, params), "\(method) \(params)")
      XCTAssertEqual(ended, 1, "\(method) \(params)")
    }
  }

  func testDesktopLeavesFenceBindingAndViewOrderAlone() {
    ready()
    call("driver/desktop", ["image": true])
    call("driver/idle")
    XCTAssertTrue(live.isFenceOpen)
    XCTAssertEqual(backend.hints.count, 1)
    call("driver/cue", ["action_id": action, "pending": true])
    _ = capture.handler?(.approve)
    drain()
    call("driver/desktop", ["image": false])
    XCTAssertEqual(act()["status"] as? String, "verified", "an approval survives looking")
    XCTAssertEqual(error(call("driver/observe", ["view": 1, "detail": "ax"])), "stale", "views still only increase")
  }

  func testDesktopLeavesTheTakeoverLatch() {
    ready()
    touch()
    XCTAssertNotNil(call("driver/desktop", ["image": false])?["result"])
    call("driver/idle")
    XCTAssertEqual(result(call("driver/fence", ["open": true, "planning_generation": 1]))["open"] as? Bool, false)
  }

  func testDesktopIsRefusedWhileACueIsPending() {
    ready()
    XCTAssertEqual(result(call("driver/cue", ["action_id": action, "pending": true]))["pending"] as? Bool, true)
    XCTAssertEqual(error(call("driver/desktop", ["image": true])), "not_allowed")
    XCTAssertTrue(backend.desktops.isEmpty)
    XCTAssertEqual(ended, 0)
  }

  func testIdleCountsFromTheLastPhysicalEvent() {
    XCTAssertGreaterThanOrEqual(idle(), 60_000, "no input yet")
    touch()                       // nothing is active: still stamped
    XCTAssertEqual(idle(), 0)
    hands.time += 3
    XCTAssertEqual(idle(), 3000)
    hands.held = true
    XCTAssertEqual(idle(), 0, "a held key is not idle")
    hands.held = false
    XCTAssertEqual(idle(), 3000)
  }

  func testEscapeWhileHeldIsReportedUntilTheNextTakeover() {
    func escaped() -> Bool? { result(call("driver/idle"))["escaped"] as? Bool }
    func key(_ code: Int64) { live.human(LiveHumanEvent(kind: .key, keyCode: code)); drain() }
    key(53)
    XCTAssertEqual(escaped(), false, "nothing was held")
    func ago() -> Int? { result(call("driver/idle"))["escape_ms"] as? Int }
    XCTAssertEqual(ago(), 0, "but a task with no window yet still has to hear of it")
    hands.time += 4; touch()
    XCTAssertEqual(ago(), 4000, "other input doesn't reset it")
    ready()
    touch()
    XCTAssertEqual(escaped(), false)
    key(0)
    XCTAssertEqual(escaped(), false, "another key is only input")
    key(53)
    XCTAssertEqual(escaped(), true, "no fence was open, and it still counts")
    hands.time += 60
    XCTAssertEqual(escaped(), true)
  }

  func testAppsThatHoldPasswordsAreNeverTargets() {
    for bundle in ["com.1password.1password", "com.agilebits.onepassword7", "com.bitwarden.desktop", "org.keepassxc.keepassxc",
      "com.dashlane.dashlanephonefinal", "com.apple.Passwords", "com.apple.keychainaccess"] {
      XCTAssertFalse(LiveTargetChoice.allowed(bundle), bundle)
    }
    XCTAssertTrue(LiveTargetChoice.allowed("com.apple.finder"))
  }

  func testIdleIsStampedWhileHeldAfterATakeover() {
    ready()
    touch()
    XCTAssertFalse(live.isFenceOpen)
    hands.time += 5
    XCTAssertEqual(idle(), 5000)
    touch()
    XCTAssertEqual(idle(), 0)
    XCTAssertEqual(result(call("driver/idle"))["front"] as? Bool, true)
    backend.boundIsFront = false
    XCTAssertEqual(result(call("driver/idle"))["front"] as? Bool, false)
    XCTAssertEqual(ended, 0)
  }

  func testExactTargetReachesTheBackendAndAGoneWindowLeavesNothingBound() {
    ready()
    backend.bindError = Refusal("target_gone")
    XCTAssertEqual(error(call("driver/target", ["pid": 5, "bundle_id": "com.apple.TextEdit", "window": 7, "exact": true])), "target_gone")
    XCTAssertEqual(backend.hints.last, LiveTargetHint(pid: 5, bundle: "com.apple.TextEdit", windowID: 7, exact: true))
    XCTAssertEqual(error(call("driver/observe", ["view": 2, "detail": "ax"])), "target_unavailable")
    XCTAssertEqual(ended, 0)
  }

  func testExactChoiceNeverFallsBackToAnotherWindow() {
    let rows = [LiveTargetChoice.Row(pid: 10, windowID: 1, layer: 0, alpha: 1, frame: CGRect(x: 0, y: 0, width: 900, height: 600))]
    func pick(_ window: UInt32, exact: Bool) -> Result<LiveTargetChoice.Row, Refusal> {
      LiveTargetChoice.chooseHinted(rows: rows, hint: LiveTargetHint(pid: 10, bundle: "com.apple.TextEdit", windowID: window, exact: exact),
        bundle: { _ in "com.apple.TextEdit" })
    }
    XCTAssertEqual(try pick(1, exact: true).get().windowID, 1)
    XCTAssertEqual(try pick(2, exact: false).get().windowID, 1)
    guard case .failure(let refusal) = pick(2, exact: true) else { return XCTFail("bound another window") }
    XCTAssertEqual(refusal.code, "target_gone")
  }
}
#endif
