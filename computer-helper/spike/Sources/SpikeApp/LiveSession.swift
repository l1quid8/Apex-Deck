#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

// MARK: - Seams to lanes that are not in this worktree

/// Result of binding the target. `driver/target` is the ONLY place a target is chosen.
struct LiveTargetInfo { let app: String; let windowTitle: String }

/// One effect the helper may deliver. Refs are scoped to a view.
enum LiveAct: Equatable {
  case click(ref: String)
  case scroll(ref: String, direction: String, steps: Int)
  case replace(ref: String, text: String)
  var ref: String {
    switch self { case .click(let r), .scroll(let r, _, _), .replace(let r, _): return r }
  }
}

/// Thrown by a backend when it refused BEFORE posting any input (zero effects).
struct LiveNotDelivered: Error { let code: String }

/// SWARM-STUB(h3,h4): LiveCapture / LiveObservation / LiveVerifier / AXDial are other lanes.
/// The integrator replaces `LiveUnwiredBackend` with a backend built on them (or on `LiveHelperBackend`).
protocol LiveBackend: AnyObject {
  func bindTarget() throws -> LiveTargetInfo
  /// §3.2 projection as a JSON object.
  func observe(view: UInt64, detail: String, crop: [Int]?) throws -> [String: Any]
  /// LiveVerifier.revalidate: the ref still names the same live element in the latest view.
  func revalidate(view: UInt64, ref: String) throws
  /// Posts exactly one effect and verifies it. `guardOpen` must be called immediately before every
  /// posted input event and throws when the fence has closed. Returns ActionCheck's `changed`.
  func deliver(_ act: LiveAct, view: UInt64, id: String, guardOpen: () throws -> Void) throws -> Bool?
  /// SWARM-STUB(h7): AXDial.
  func dial(view: UInt64, ref: String, op: String, value: Double?) throws -> (value: Double, min: Double, max: Double)
}

/// Fails closed until a real backend is wired.
final class LiveUnwiredBackend: LiveBackend {
  func bindTarget() throws -> LiveTargetInfo { throw Refusal("target_unavailable") }
  func observe(view: UInt64, detail: String, crop: [Int]?) throws -> [String: Any] { throw Refusal("target_unavailable") }
  func revalidate(view: UInt64, ref: String) throws { throw Refusal("stale") }
  func deliver(_ act: LiveAct, view: UInt64, id: String, guardOpen: () throws -> Void) throws -> Bool? {
    throw LiveNotDelivered(code: "target_unavailable")
  }
  func dial(view: UInt64, ref: String, op: String, value: Double?) throws -> (value: Double, min: Double, max: Double) {
    throw Refusal("not_allowed")
  }
}

/// A physical (not own-tagged) input event, reduced to what the takeover rule needs.
struct LiveHumanEvent {
  enum Kind { case pointerMove, pointerButton, scroll, key, flags }
  let kind: Kind
  let location: CGPoint
  let keyCode: Int64
  let flags: CGEventFlags
  let isKeyUp: Bool
  init(kind: Kind, location: CGPoint = .zero, keyCode: Int64 = 0, flags: CGEventFlags = [], isKeyUp: Bool = false) {
    self.kind = kind; self.location = location; self.keyCode = keyCode; self.flags = flags; self.isKeyUp = isKeyUp
  }
}

extension LiveHumanEvent {
  /// Reduces a CGEvent to the takeover rule's inputs. Nil for event types the rule ignores.
  static func from(_ type: CGEventType, _ event: CGEvent) -> LiveHumanEvent? {
    switch type {
    case .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged:
      return LiveHumanEvent(kind: .pointerMove, location: event.location)
    case .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp, .otherMouseDown, .otherMouseUp:
      return LiveHumanEvent(kind: .pointerButton, location: event.location)
    case .scrollWheel: return LiveHumanEvent(kind: .scroll, location: event.location)
    case .keyDown, .keyUp:
      return LiveHumanEvent(kind: .key, keyCode: event.getIntegerValueField(.keyboardEventKeycode),
        flags: event.flags, isKeyUp: type == .keyUp)
    case .flagsChanged: return LiveHumanEvent(kind: .flags, flags: event.flags)
    default: return nil
    }
  }
}

/// What the cue's active tap reports. Everything else passes through the tap untouched.
enum LiveCueKey: Equatable { case approve, decline, tapLost }

protocol LiveCueCapturing: AnyObject {
  /// Creates the active tap. Returns false when it cannot be created (then no cue may be shown).
  func start(_ handler: @escaping @Sendable (LiveCueKey) -> Void) -> Bool
  func stop()
}

// MARK: - Session

final class LiveSession: @unchecked Sendable {
  static let maxRequestLine = 64 * 1024
  static let maxResponseLine = 4 * 1024 * 1024
  static let ledgerLimit = 256

  struct Config {
    var releaseTimeout: TimeInterval = 2
    var releasePoll: TimeInterval = 0.01
    var keysUp: @Sendable () -> Bool = {
      !CGEventSource.keyState(.combinedSessionState, key: 55) && !CGEventSource.keyState(.combinedSessionState, key: 54)
        && !CGEventSource.keyState(.combinedSessionState, key: 36) && !CGEventSource.keyState(.combinedSessionState, key: 76)
    }
    var uptime: @Sendable () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }
    var sleep: @Sendable (TimeInterval) -> Void = { Thread.sleep(forTimeInterval: $0) }
  }

  let session: String
  private let backend: LiveBackend
  private let capture: LiveCueCapturing
  private let send: @Sendable ([String: Any]) -> Void
  private let onEnd: @Sendable () -> Void
  private let onEscape: @Sendable () -> Void
  private let config: Config
  let actionQueue: DispatchQueue
  let notifyQueue: DispatchQueue

  private let lock = NSLock()
  private var ended = false
  private var nextID = 2
  private var inFlight = false
  private var bound = false
  private var latestView: UInt64 = 0
  private var maxIntent: UInt64 = 0
  private var fenceOpen = false
  private var generation: UInt64 = 0
  private var islandRects: [CGRect] = []
  private var executing = false
  private var takeoverLatched = false
  private var cueAction: String?
  private var cueSerial = 0
  private var releasing = false
  private var ledger = [String]()
  private var ledgerSet = Set<String>()
  private var stopping = false

  init(session: String, backend: LiveBackend, capture: LiveCueCapturing, config: Config = Config(),
    actionQueue: DispatchQueue = DispatchQueue(label: "live-session.actions"),
    notifyQueue: DispatchQueue = DispatchQueue(label: "live-session.notify"),
    send: @escaping @Sendable ([String: Any]) -> Void, onEscape: @escaping @Sendable () -> Void = {},
    onEnd: @escaping @Sendable () -> Void) {
    self.session = session; self.backend = backend; self.capture = capture; self.config = config
    self.actionQueue = actionQueue; self.notifyQueue = notifyQueue
    self.send = send; self.onEscape = onEscape; self.onEnd = onEnd
  }

  // MARK: Test/inspection helpers
  var isFenceOpen: Bool { lock.lock(); defer { lock.unlock() }; return fenceOpen }
  var isCuePending: Bool { lock.lock(); defer { lock.unlock() }; return cueAction != nil }
  var isEnded: Bool { lock.lock(); defer { lock.unlock() }; return ended }

  // MARK: Wire

  static let ids = Set(["driver/target", "driver/observe", "driver/fence", "driver/cue", "driver/act", "driver/dial", "driver/stop"])
  private static func isHex(_ s: String, _ n: Int) -> Bool {
    s.utf8.count == n && s.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) }
  }
  private static func uint(_ v: Any?) -> UInt64? {
    guard let n = v as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID(), n.doubleValue >= 0,
      n.doubleValue == n.doubleValue.rounded(), n.doubleValue < 9e15 else { return nil }
    return n.uint64Value
  }

  /// Called synchronously from the socket reader. Anything malformed ends the reservation.
  func receive(_ line: Data) {
    guard line.count <= Self.maxRequestLine,
      let object = (try? JSONSerialization.jsonObject(with: line)) as? [String: Any],
      object["jsonrpc"] as? String == "2.0", let id = object["id"] as? Int,
      let method = object["method"] as? String, Self.ids.contains(method),
      let params = object["params"] as? [String: Any], params["session"] as? String == session
    else { return end() }
    lock.lock()
    guard !ended, id == nextID else { lock.unlock(); return end() }
    nextID += 1
    let concurrent = method == "driver/fence" || method == "driver/stop"
    if !concurrent {
      guard !inFlight else { lock.unlock(); return end() }
      inFlight = true
    }
    lock.unlock()
    if method == "driver/stop" { return end() }
    if method == "driver/fence" { return reply(id, fence(params)) }
    actionQueue.async { [self] in
      let result = run(method, params)
      lock.lock(); inFlight = false; lock.unlock()
      reply(id, result)
    }
  }

  private enum Reply { case ok([String: Any]), fail(String), end }

  private func reply(_ id: Int, _ result: Reply) {
    switch result {
    case .end: end()
    case .fail(let code): emit(["jsonrpc": "2.0", "id": id, "error": ["code": -32000, "message": code]])
    case .ok(let value):
      emit(["jsonrpc": "2.0", "id": id, "result": value])
    }
  }
  private func emit(_ value: [String: Any]) {
    lock.lock(); let done = ended; lock.unlock()
    if !done { send(value) }
  }
  private func notify(_ method: String, _ params: [String: Any]) {
    notifyQueue.async { [self] in
      var p = params; p["session"] = session
      emit(["jsonrpc": "2.0", "method": method, "params": p])
    }
  }

  /// Ends the reservation (registry sends `driver/ended` and shuts the channel).
  func end() { onEnd() }

  /// Called by the registry from `endLocked`. Never blocks.
  func shutdown() {
    lock.lock()
    ended = true; stopping = true; fenceOpen = false; cueAction = nil; cueSerial += 1
    lock.unlock()
    capture.stop()
  }

  private func run(_ method: String, _ p: [String: Any]) -> Reply {
    switch method {
    case "driver/target": return target()
    case "driver/observe": return observe(p)
    case "driver/cue": return cue(p)
    case "driver/act": return act(p)
    case "driver/dial": return dial(p)
    default: return .end
    }
  }

  // MARK: driver/target, observe

  private func target() -> Reply {
    lock.lock()
    if bound { lock.unlock(); return .end } // a second call ends the reservation
    bound = true
    lock.unlock()
    do {
      let info = try backend.bindTarget()
      return .ok(["app": info.app, "window_title": info.windowTitle, "bound": true])
    } catch let e as Refusal { return .fail(e.code) } catch { return .fail("target_unavailable") }
  }

  private func observe(_ p: [String: Any]) -> Reply {
    guard let view = Self.uint(p["view"]), view >= 1, let detail = p["detail"] as? String,
      detail == "ax" || detail == "ax+image" else { return .end }
    var crop: [Int]?
    if let raw = p["crop"] {
      guard let a = raw as? [Int], a.count == 4, a[2] >= 1, a[3] >= 1, a.allSatisfy({ $0 >= 0 }) else { return .end }
      crop = a
    }
    lock.lock()
    // Review suspends screen publication; a cue-pending observe is a host bug, refuse it.
    guard bound, !stopping, cueAction == nil, view > latestView else {
      let code = !bound ? "target_unavailable" : (cueAction != nil ? "not_allowed" : "stale")
      lock.unlock(); return .fail(code)
    }
    latestView = view
    // A fresh observation is how the host resumes after `continue`.
    takeoverLatched = false
    lock.unlock()
    do {
      let projection = try backend.observe(view: view, detail: detail, crop: crop)
      guard let data = try? JSONSerialization.data(withJSONObject: projection), data.count <= Self.maxResponseLine
      else { return .fail("too_large") }
      return .ok(projection)
    } catch let e as Refusal { return .fail(e.code) } catch { return .fail("capture_unavailable") }
  }

  // MARK: driver/fence

  private func fence(_ p: [String: Any]) -> Reply {
    guard let open = p["open"] as? Bool, let gen = Self.uint(p["planning_generation"]) else { return .end }
    var rects: [CGRect]?
    if let raw = p["island_rects"] {
      guard let list = raw as? [[Double]], list.count <= 4,
        list.allSatisfy({ $0.count == 4 && $0.allSatisfy(\.isFinite) && $0[2] >= 0 && $0[3] >= 0 }) else { return .end }
      rects = list.map { CGRect(x: $0[0], y: $0[1], width: $0[2], height: $0[3]) }
    }
    lock.lock(); defer { lock.unlock() }
    if let rects { islandRects = rects }
    if gen >= generation { generation = gen }
    if !open { fenceOpen = false }
    else {
      // Open only for the current generation, never while a takeover/cue/stop is in force.
      fenceOpen = bound && gen == generation && !takeoverLatched && cueAction == nil && !stopping
    }
    return .ok(["open": fenceOpen, "planning_generation": NSNumber(value: generation)])
  }

  // MARK: driver/act

  private func receipt(_ id: String, _ view: UInt64, _ status: String, _ effects: Int, _ detail: String) -> Reply {
    .ok(["action_id": id, "view": NSNumber(value: view), "status": status, "effects": effects, "detail": detail, "next_view": NSNull()])
  }

  private func act(_ p: [String: Any]) -> Reply {
    guard let b = p["binding"] as? [String: Any], let owner = b["owner"] as? [String: Any],
      owner["kind"] as? String == "driver_session", owner["session"] as? String == session,
      let pg = Self.uint(b["planning_generation"]), let intent = Self.uint(b["intent_revision"]),
      let view = Self.uint(b["view"]), let id = b["action_id"] as? String, Self.isHex(id, 32),
      let proposal = p["proposal"] as? [String: Any], let verb = proposal["verb"] as? String
    else { return .end }
    func fail(_ status: String, _ detail: String) -> Reply { receipt(id, view, status, 0, detail) }
    let value = p["value"]
    if value != nil, !(value is String) { return fail("refused", "bad_value") }

    // SWARM-STUB(h5): LivePolicy / LiveProposal decode. Minimal strict check of the three effect verbs.
    var act: LiveAct?
    switch verb {
    case "click":
      guard Set(proposal.keys).subtracting(["note"]) == ["verb", "view", "ref"], let ref = proposal["ref"] as? String,
        value == nil else { return fail("refused", "bad_proposal") }
      act = .click(ref: ref)
    case "scroll":
      guard Set(proposal.keys).subtracting(["note"]) == ["verb", "view", "ref", "direction", "steps"],
        let ref = proposal["ref"] as? String, let dir = proposal["direction"] as? String, dir == "up" || dir == "down",
        let steps = (proposal["steps"] as? NSNumber)?.intValue, (1...5).contains(steps), value == nil
      else { return fail("refused", "bad_proposal") }
      act = .scroll(ref: ref, direction: dir, steps: steps)
    case "replace_field":
      // Independent second check: the same rules as the SpikeApp ApexDriver struct.
      guard Set(proposal.keys).subtracting(["note"]) == ["verb", "view", "ref", "value"],
        let ref = proposal["ref"] as? String, let text = value as? String,
        (try? ApexDriver(["snapshot": "live", "element": 1, "text": text])) != nil
      else { return fail("refused", "bad_value") }
      act = .replace(ref: ref, text: text)
    case "point", "inspect":
      guard value == nil else { return fail("refused", "bad_proposal") }
    default: return fail("refused", "verb_not_allowed")
    }
    guard (proposal["view"] as? NSNumber)?.uint64Value == view else { return fail("stale", "view_mismatch") }

    // Atomic admission: all five binding fields, fence, cue, takeover, ledger. Then `executing`.
    lock.lock()
    guard !stopping, bound else { lock.unlock(); return fail("refused", "not_allowed") }
    if pg != generation || intent < maxIntent || view != latestView { lock.unlock(); return fail("stale", "binding_mismatch") }
    maxIntent = max(maxIntent, intent)
    if cueAction != nil { lock.unlock(); return fail("refused", "cue_pending") }
    guard fenceOpen, !takeoverLatched else { lock.unlock(); return fail("refused", "fence_closed") }
    if ledgerSet.contains(id) { lock.unlock(); return fail("refused", "action_replayed") }
    ledger.append(id); ledgerSet.insert(id)
    if ledger.count > Self.ledgerLimit { ledgerSet.remove(ledger.removeFirst()) }
    guard let act else {
      // point/inspect never post input; the fence still closes after the call.
      fenceOpen = false
      lock.unlock()
      return receipt(id, view, "verified", 0, "no_input")
    }
    executing = true
    lock.unlock()
    defer {
      lock.lock(); executing = false; fenceOpen = false; lock.unlock()
    }

    do { try backend.revalidate(view: view, ref: act.ref) } catch { return fail("stale", "revalidate_failed") }
    let guardOpen: () throws -> Void = { [self] in
      lock.lock(); let open = fenceOpen && generation == pg && !takeoverLatched && !stopping; lock.unlock()
      guard open else { throw LiveNotDelivered(code: "fence_closed") }
    }
    do {
      try guardOpen()
      let changed = try backend.deliver(act, view: view, id: id, guardOpen: guardOpen)
      switch changed {
      case .some(true): return receipt(id, view, "verified", 1, "changed")
      case .some(false): return receipt(id, view, "no_visible_change", 1, "no_visible_change")
      case .none: return receipt(id, view, "not_checked", 1, "not_checked")
      }
    } catch let e as LiveNotDelivered {
      return fail("refused", e.code)
    } catch {
      // Thrown after delivery may have started: never retry.
      return receipt(id, view, "uncertain", 1, "delivery_uncertain")
    }
  }

  // MARK: driver/dial

  private func dial(_ p: [String: Any]) -> Reply {
    guard let view = Self.uint(p["view"]), let ref = p["ref"] as? String, let op = p["op"] as? String,
      ["begin", "set", "end", "revert"].contains(op) else { return .end }
    var value: Double?
    if let raw = p["value"] {
      guard let n = raw as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID(), n.doubleValue.isFinite else { return .end }
      value = n.doubleValue
    }
    lock.lock()
    // `end`/`revert` must always be allowed so a dial can be put back after a takeover.
    let closing = op == "end" || op == "revert"
    let refused = !bound || stopping || cueAction != nil || executing || (takeoverLatched && !closing)
    lock.unlock()
    if refused { return .fail("not_allowed") }
    do {
      let r = try backend.dial(view: view, ref: ref, op: op, value: value)
      guard r.value.isFinite, r.min.isFinite, r.max.isFinite else { return .fail("not_allowed") }
      return .ok(["value": r.value, "min": r.min, "max": r.max])
    } catch let e as Refusal { return .fail(e.code) } catch { return .fail("not_allowed") }
  }

  // MARK: driver/cue

  private func cue(_ p: [String: Any]) -> Reply {
    guard let id = p["action_id"] as? String, Self.isHex(id, 32), let pending = p["pending"] as? Bool else { return .end }
    lock.lock()
    guard !stopping else { lock.unlock(); return .fail("not_allowed") }
    if !pending {
      let was = cueAction != nil
      cueAction = nil; cueSerial += 1; releasing = false
      lock.unlock()
      if was { capture.stop() }
      return .ok(["pending": false])
    }
    guard bound, !takeoverLatched, cueAction == nil else { lock.unlock(); return .fail("not_allowed") }
    cueAction = id; cueSerial += 1; releasing = false
    let serial = cueSerial
    lock.unlock()
    let started = capture.start { [weak self] key in self?.captured(key, serial: serial) }
    if !started {
      lock.lock(); if cueSerial == serial { cueAction = nil }; lock.unlock()
      return .fail("tap_unavailable")
    }
    return .ok(["pending": true])
  }

  /// Runs on the tap thread: only flips state and enqueues. No AX, no IO.
  private func captured(_ key: LiveCueKey, serial: Int) {
    lock.lock()
    guard !ended, cueSerial == serial, let action = cueAction, !releasing else { lock.unlock(); return }
    switch key {
    case .tapLost:
      cueAction = nil; cueSerial += 1; fenceOpen = false; takeoverLatched = true
      lock.unlock()
      capture.stop()
      notify("driver/takeover", ["reason": "tap_lost"])
    case .decline:
      cueAction = nil; cueSerial += 1
      lock.unlock()
      // Double Esc stays a hard end during review: the registry may end the reservation here.
      onEscape()
      capture.stop()
      notify("driver/confirmed", ["action_id": action, "approved": false])
    case .approve:
      releasing = true
      lock.unlock()
      notifyQueue.async { [self] in finishApproval(action: action, serial: serial) }
    }
  }

  /// §3.3: send `approved:true` only after ⌘ and Return are both up (≤ 2 s), else `approved:false`.
  private func finishApproval(action: String, serial: Int) {
    let deadline = config.uptime() + config.releaseTimeout
    var released = config.keysUp()
    while !released, config.uptime() < deadline { config.sleep(config.releasePoll); released = config.keysUp() }
    lock.lock()
    guard !ended, cueSerial == serial, cueAction == action else { lock.unlock(); capture.stop(); return } // invalidated
    let approved = released && !takeoverLatched
    cueAction = nil; cueSerial += 1; releasing = false
    lock.unlock()
    capture.stop()
    emit(["jsonrpc": "2.0", "method": "driver/confirmed",
      "params": ["session": session, "action_id": action, "approved": approved] as [String: Any]])
  }

  // MARK: takeover

  /// Pure rule so it can be tested without a tap. `state` is read under the lock by `human`.
  static func takeoverReason(_ e: LiveHumanEvent, releasing: Bool, cuePending: Bool) -> String? {
    switch e.kind {
    case .pointerMove, .pointerButton, .scroll: return "pointer"
    case .flags:
      let others = e.flags.intersection([.maskShift, .maskControl, .maskAlternate])
      // Pressing/releasing ⌘ alone is part of ⌘↵, so it is not a takeover while a cue is pending.
      if (cuePending || releasing) && others.isEmpty { return nil }
      return "keyboard"
    case .key:
      if releasing, e.isKeyUp, e.keyCode == 36 || e.keyCode == 76 { return nil }
      return e.keyCode == 53 ? "escape" : "keyboard"
    }
  }

  /// Called from the listen-only ActivityTap callback for non-own events. Closes the fence
  /// synchronously (flag flip under a short lock); the notification is sent off-thread.
  func human(_ e: LiveHumanEvent) {
    lock.lock()
    guard !ended, fenceOpen || executing || cueAction != nil else { lock.unlock(); return }
    if e.kind != .key, e.kind != .flags, islandRects.contains(where: { $0.contains(e.location) }) { lock.unlock(); return }
    guard let reason = Self.takeoverReason(e, releasing: releasing, cuePending: cueAction != nil) else { lock.unlock(); return }
    let hadCue = cueAction != nil
    fenceOpen = false; takeoverLatched = true; cueAction = nil; cueSerial += 1; releasing = false
    lock.unlock()
    if hadCue { capture.stop() }
    notify("driver/takeover", ["reason": reason])
  }
}
#endif
