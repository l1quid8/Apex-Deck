#if APEXDRIVER_PREVIEW && !APEX_NIGHTLY
import AppKit
import SpikeCore

// MARK: - Backend seam (real implementation: LiveHelperBackend)

/// Result of binding the target. `driver/target` is the ONLY place a target is chosen, once per goal.
struct LiveTargetInfo {
  let app: String; let windowTitle: String
  var bundleID: String? = nil, pid: Int32? = nil
  /// The CGWindowID actually bound, so the Host can tell it got the window it asked for.
  var windowID: UInt32? = nil
}

/// The page in the bound window, for the Host's own check after a browser handoff: its address's host name and
/// whether the browser says it finished loading (nil: no page yet, or the browser doesn't say). Never a model's.
struct LivePage: Equatable {
  let host: String?
  let loaded: Bool?
  /// Meaningful only between reads in this binding. The address never leaves the helper.
  var revision: UInt32? = nil
}

/// The app the person was in when they pressed Option+Space, as the Island saw it. The helper still
/// checks it against the live window list and its own refusals; it never trusts it blindly.
struct LiveTargetHint: Equatable {
  let pid: Int32
  let bundle: String
  /// The CGWindowID of that app's front window at the moment of the press, when known.
  let windowID: UInt32?
  /// `windowID` or nothing: never another window of the app.
  var exact: Bool = false
}

/// One effect the helper may deliver. Refs are scoped to a view.
enum LiveAct: Equatable {
  case document(LiveDocumentOperation)
  case tab(LiveTabTitle)
  case item(LiveItemRequest)
  case reveal(ref: String)
  case click(ref: String)
  /// A pixel of the screenshot the model was shown; resolved by `revalidateAt`, not by a ref.
  case clickAt(at: [Int])
  case scroll(ref: String, direction: String, steps: Int)
  case scrollAt(at: [Int], direction: String, steps: Int)
  case replace(ref: String, text: String)
  /// Insert at the caret; `ref` (optional) is focused first.
  case typeText(ref: String?, text: String)
  /// Clicks the pixel first; the click must land in an editable field.
  case typeTextAt(at: [Int], text: String)
  /// A wire combo such as `cmd+t`, sent to the target app. No element involved.
  case pressKey(keys: String)
  /// Return into `ref`: revalidated like a click target, then sent only into the very field the session's last act
  /// replaced (the backend's one-use edit record: same native element, same window, still holding exactly the typed
  /// text), while it alone holds keyboard focus, is not secure, and the app is in front. Never focused or clicked first.
  case pressKeyIn(ref: String, keys: String)
  /// The element this act names, if any. Keyboard acts may name none.
  var ref: String? {
    switch self {
    case .click(let r), .reveal(let r), .scroll(let r, _, _), .replace(let r, _): return r
    case .typeText(let r, _): return r
    case .pressKeyIn(let r, _): return r
    case .clickAt, .scrollAt, .typeTextAt, .pressKey, .document, .tab, .item: return nil
    }
  }
  /// Typing of any kind: a Return right after it relies on the field it typed into (`PriorEdit`).
  var isTyping: Bool {
    switch self {
    case .typeText, .typeTextAt: return true
    default: return false
    }
  }
  /// The screenshot pixel this act names, if it names one instead of a ref.
  var at: [Int]? {
    switch self {
    case .clickAt(let at), .scrollAt(let at, _, _), .typeTextAt(let at, _): return at
    default: return nil
    }
  }
}

/// Thrown by a backend when it refused BEFORE posting any input (zero effects).
struct LiveNotDelivered: Error { let code: String }

/// What the session needs from the machine. `LiveHelperBackend` is the real one; tests use fakes.
/// Every method runs on the session's serial action queue, except `abortDial` and `close`, which
/// must be cheap, lock-protected and free of AX/IO (they run on tap callbacks and the registry).
protocol LiveBackend: AnyObject {
  var captureContinuity: UInt64? { get }
  var captureFrame: LiveCapture.ReadStamp? { get }
  func bindTarget() throws -> LiveTargetInfo
  /// Binds the hinted app's window instead of whatever is in front. Called once per goal.
  func bindTarget(hint: LiveTargetHint?) throws -> LiveTargetInfo
  func preserveTarget() throws -> LiveTargetInfo
  func navigate(_ request: BrowserNavigation, guardOpen: () -> Bool) -> BrowserNavigation.Outcome
  /// Read-only: which installed app a spoken name means.
  func resolveApp(_ name: String) -> Result<AppDirectory.App, Refusal>
  /// Read-only: the bound window's page (`LivePage`).
  func page() throws -> LivePage
  /// Read-only: the windows and apps on one display, and optionally its picture. Never touches the binding.
  func desktop(image: Bool) -> [String: Any]
  /// Read-only: the bound app is still the frontmost one.
  var boundIsFront: Bool { get }
  /// §3.2 projection as a JSON object.
  /// `exempt`: the Island's rects (global top-left points); nothing under them is published.
  func observe(view: UInt64, detail: String, crop: [Int]?, exempt: [CGRect]) throws -> [String: Any]
  func observationTiming(for view: UInt64) -> [String: Any]?
  func imageSkipReason(for view: UInt64) -> String?
  /// Optional AX-only proposal followed by a native identity check and a
  /// fresh projection. Only the first read may fall back to ordinary vision.
  func observeResult(view: UInt64, position: UInt64, submittedFrom: UInt64?, from: UInt64?, exempt: [CGRect]) throws -> (String,[String:Any])?
  func observeNative(view: UInt64, kind: String, from: UInt64?, exempt: [CGRect]) throws -> (String, [String: Any])?
  var playerNeedsReveal: Bool { get }
  func documentReady(_ operation: LiveDocumentOperation, view: UInt64, from: UInt64?) -> Bool
  /// A unique named document in the current app. True only when already focused.
  func locateDocument(_ operation: LiveDocumentOperation, view: UInt64, from: UInt64?, exempt: [CGRect]) -> Bool?
  func observeTab(_ title: LiveTabTitle, view: UInt64, from: UInt64?, exempt: [CGRect]) -> String?
  func observeItem(_ item: LiveItemRequest, view: UInt64, from: UInt64?, exempt: [CGRect]) -> String?
  /// LiveVerifier.revalidate: the ref still names the same live element in the latest view,
  /// in the same place, and clear of the Island (`exempt`, global top-left points).
  func revalidate(view: UInt64, ref: String, exempt: [CGRect]) throws
  func revalidateClick(view: UInt64, ref: String, exempt: [CGRect]) throws
  /// An element of this view that nothing is done to still reads exactly as it did, in the same place. Quick: asked
  /// right before input.
  func stillReads(view: UInt64, ref: String) -> Bool
  /// For a Return into the field the act before it filled.
  func revalidateReturn(view: UInt64, ref: String, exempt: [CGRect]) throws
  func revalidateQuery(view: UInt64, ref: String, exempt: [CGRect], check: () throws -> Void) throws
  func revalidateResult(view: UInt64, ref: String, position: UInt64, exempt: [CGRect]) throws
  func revalidateSearch(view: UInt64, ref: String, exempt: [CGRect]) throws
  func revalidateReplacement(view: UInt64, ref: String, exempt: [CGRect], check: () throws -> Void) throws
  /// For acts that name no element (`press_key`, an untargeted `type_text`): the bound window is
  /// still the one observed, in place and clear of the Island. Fails closed by default.
  func revalidateWindow(view: UInt64, exempt: [CGRect]) throws
  func revalidateDocumentReturn(view: UInt64, exempt: [CGRect]) throws
  /// For acts that name a screenshot pixel: window alive and unmoved, the view is the last one observed and
  /// had a screenshot, the pixel is inside the window and clear of the Island, the element under it belongs to
  /// the window and is not protected, and the pixels there still match the screenshot. Fails closed by default.
  func revalidateAt(view: UInt64, at: [Int], ref: String, exempt: [CGRect]) throws
  /// Call checkDelivery immediately before every input. Pass false until the first event
  /// can reach the app, true thereafter (an effect may cause its own repaint).
  func deliver(_ act: LiveAct, view: UInt64, id: String, checkDelivery: (_ sent: Bool) throws -> Void) throws -> Bool?
  func takeMatchingTitle(id:String,view:UInt64) -> Bool
  /// AXDial: AX value writes only, never input events. `op` "probe" only reads (no dial opens).
  func dial(view: UInt64, ref: String, op: String, value: Double?) throws -> (value: Double, min: Double, max: Double)
  /// Onset, takeover, stop: end any open dial with no further write.
  func abortDial()
  /// Wired to the session's `driver/frame` notice. A backend without capture ignores it. The handler gets the
  /// capture's generation and its revision: a new binding counts from one again.
  func onFrameChange(_ handler: @escaping @Sendable (UInt64, UInt64) -> Void)
  /// Session over: release capture, observers and the input latch. Idempotent.
  func close()
}

extension LiveBackend {
  func desktop(image: Bool) -> [String: Any] { ["windows": [Any](), "apps": [Any](), "image": NSNull()] }
  var boundIsFront: Bool { false }
  var playerNeedsReveal: Bool { false }
  func stillReads(view: UInt64, ref: String) -> Bool { false }
  func observationTiming(for view: UInt64) -> [String: Any]? { nil }
  func imageSkipReason(for view: UInt64) -> String? { nil }
  func observeTab(_ title: LiveTabTitle, view: UInt64, from: UInt64?, exempt: [CGRect]) -> String? { nil }
  func observeItem(_ item: LiveItemRequest, view: UInt64, from: UInt64?, exempt: [CGRect]) -> String? { nil }
  func documentReady(_ operation: LiveDocumentOperation, view: UInt64, from: UInt64?) -> Bool { false }
  func locateDocument(_ operation: LiveDocumentOperation, view: UInt64, from: UInt64?, exempt: [CGRect]) -> Bool? { nil }
  func revalidateReplacement(view: UInt64, ref: String, exempt: [CGRect], check: () throws -> Void) throws {
    try check()
    try revalidate(view:view,ref:ref,exempt:exempt)
  }
  var captureContinuity: UInt64? { nil }
  var captureFrame: LiveCapture.ReadStamp? { nil }
  func takeMatchingTitle(id:String,view:UInt64) -> Bool { false }
  func observeResult(view: UInt64, position: UInt64, submittedFrom: UInt64?, from: UInt64?, exempt: [CGRect]) throws -> (String,[String:Any])? { nil }
  func observeNative(view: UInt64, kind: String, from: UInt64?, exempt: [CGRect]) throws -> (String, [String: Any])? { nil }
  func revalidateClick(view: UInt64, ref: String, exempt: [CGRect]) throws {
    try revalidate(view: view, ref: ref, exempt: exempt)
  }
  func revalidateReturn(view: UInt64, ref: String, exempt: [CGRect]) throws {
    try revalidate(view: view, ref: ref, exempt: exempt)
  }
  func revalidateWindow(view: UInt64, exempt: [CGRect]) throws { throw Refusal("stale") }
  func revalidateQuery(view: UInt64, ref: String, exempt: [CGRect], check: () throws -> Void) throws { throw Refusal("stale") }
  func revalidateResult(view: UInt64, ref: String, position: UInt64, exempt: [CGRect]) throws { throw Refusal("stale") }
  func revalidateSearch(view: UInt64, ref: String, exempt: [CGRect]) throws { throw Refusal("stale") }
  func revalidateDocumentReturn(view: UInt64, exempt: [CGRect]) throws { throw Refusal("stale") }
  func revalidateAt(view: UInt64, at: [Int], ref: String, exempt: [CGRect]) throws { throw Refusal("stale") }
  func bindTarget(hint: LiveTargetHint?) throws -> LiveTargetInfo { try bindTarget() }
  func preserveTarget() throws -> LiveTargetInfo { throw Refusal("target_unavailable") }
  func navigate(_ request: BrowserNavigation, guardOpen: () -> Bool) -> BrowserNavigation.Outcome { .refused }
  func resolveApp(_ name: String) -> Result<AppDirectory.App, Refusal> { .failure(Refusal("app_not_found")) }
  func page() throws -> LivePage { throw Refusal("not_allowed") }
  func abortDial() {}
  func onFrameChange(_ handler: @escaping @Sendable (UInt64, UInt64) -> Void) {}
  func close() {}
}

/// Fails closed. Only the default for a bare `DriverRegistry` (tests); `Server` installs the real backend.
final class LiveUnwiredBackend: LiveBackend {
  func bindTarget() throws -> LiveTargetInfo { throw Refusal("target_unavailable") }
  func observe(view: UInt64, detail: String, crop: [Int]?, exempt: [CGRect]) throws -> [String: Any] { throw Refusal("target_unavailable") }
  func revalidate(view: UInt64, ref: String, exempt: [CGRect]) throws { throw Refusal("stale") }
  func deliver(_ act: LiveAct, view: UInt64, id: String, checkDelivery: (_ sent: Bool) throws -> Void) throws -> Bool? {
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
  func start(serial: Int, _ handler: @escaping @Sendable (LiveCueKey) -> Bool) -> Bool
  func stop(through serial: Int)
}

// MARK: - Session

final class LiveSession: @unchecked Sendable {
  static let maxRequestLine = 64 * 1024
  static let maxResponseLine = 4 * 1024 * 1024
  static let ledgerLimit = LiveActionLedger.capacity

  struct Config {
    var releaseTimeout: TimeInterval = 2
    var releasePoll: TimeInterval = 0.01
    var keysUp: @Sendable () -> Bool = {
      !CGEventSource.keyState(.combinedSessionState, key: 55) && !CGEventSource.keyState(.combinedSessionState, key: 54)
        && !CGEventSource.keyState(.combinedSessionState, key: 36) && !CGEventSource.keyState(.combinedSessionState, key: 76)
    }
    /// The person is holding something down: a mouse button, a modifier or any ordinary key. They are not idle,
    /// however long ago the event was. Caps Lock (57) is a latch, not a hold.
    var held: @Sendable () -> Bool = {
      let state = CGEventSourceStateID.combinedSessionState
      return [CGMouseButton.left, .right, .center].contains { CGEventSource.buttonState(state, button: $0) }
        || !CGEventSource.flagsState(state).isDisjoint(with: [.maskShift, .maskControl, .maskAlternate, .maskCommand])
        || (0..<128).contains { $0 != 57 && CGEventSource.keyState(state, key: CGKeyCode($0)) }
    }
    var uptime: @Sendable () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }
    var sleep: @Sendable (TimeInterval) -> Void = { Thread.sleep(forTimeInterval: $0) }
    /// The helper's own limit on a pending cue (the host's is 30 s): a lost or late host message
    /// must not leave the ⌘↵/Esc tap installed.
    var cueWindow: TimeInterval = 32
    /// How long after one question closes a ⌘↵ can't approve the next: a late press was meant for the first.
    var questionGap: TimeInterval = 1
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
  /// One whole line at a time. `send` writes in chunks from the reader, action and notify threads.
  private let sendLock = NSLock()
  private var ended = false
  private var nextID = 2
  private var inFlight = false
  /// The target is actually bound. Only true after `bindTarget()` succeeded, so a refused
  /// bind can never let a later fence, cue, observe or dial through.
  private var bound = false
  private var latestView: UInt64 = 0
  private typealias Frame = (generation: UInt64, revision: UInt64)
  private var latestFrame: Frame = (0, 0)
  private var observedFrame: Frame?
  private var observedCapture: LiveCapture.ReadStamp?
  private var observedContinuity: UInt64?
  private var maxIntent: UInt64 = 0
  /// The host's exact intent revision when its `driver/fence` carries one (optional, additive to §3.3).
  private var fenceIntent: UInt64?
  private var fenceOpen = false
  private var generation: UInt64 = 0
  private var islandRects: [CGRect] = []
  private var islandRevision: UInt64 = 0
  private var executing = false
  private var takeoverLatched = false
  /// Escape was pressed since the last takeover.
  private var escapedWhileHeld = false
  // The model may still be working with the observed screen while no input
  // fence is open. A refresh for that plan cannot undo a person's takeover.
  private var watchingPlan: UInt64?
  private var interruptedPlan: UInt64?
  private struct NativeView {
    let view, plan: UInt64
    let kind, ref: String
    let refreshed: Bool
    let capture, continuity: UInt64
    let document: LiveDocumentOperation?
    let tab: LiveTabTitle?
    var item: LiveItemRequest? = nil
    var moveOnly = false
    var resumeIntent: UInt64? = nil
    var documentRead: LiveCapture.ReadStamp? = nil
    var searchEdit: SearchEdit? = nil
    var addressStage: AddressStage? = nil
    var addressStream: LiveCapture.ReadStamp? = nil
    var resultPosition: UInt64? = nil

    var rechecksNativeState: Bool {
      refreshed && ["insert", "replace", "replace_empty", "replace_draft", "replace_with_search", "selection", "newline", "pause", "resume", "resume_revealed", "document", "tab", "item", "search_submit", "result_link", "result_query", "home_query", "search_video"].contains(kind)
    }

    func permits(_ verb: LiveProposal.Verb, text: String?) -> Bool {
      guard !moveOnly else { return false }
      if kind == "pause" || kind == "resume" || kind == "resume_revealed" || kind == "search_submit" || kind == "result_link" || kind == "search_video" {
        guard refreshed, text == nil, case .click(let target) = verb else { return false }
        return target == ref
      }
      if kind == "newline" {
        guard refreshed, text == nil, case .pressKey("return") = verb else { return false }
        return true
      }
      guard refreshed, let text, !text.isEmpty,
        !text.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0)
          || CharacterSet.newlines.contains($0) }) else { return false }
      switch verb {
      case .replaceField(let target, "v1"):
        if kind == "result_query" || kind == "home_query" {
          return ref == target && text.utf16.count <= 120 && LiveText.clean(text).utf16.elementsEqual(text.utf16)
        }
        return ref == target && (kind == "replace"
          || (LiveFieldState(rawValue:kind) != nil && LiveFieldBinding.message(text)))
      case .typeText(nil, "v1"): return kind == "insert" || kind == "selection"
      default: return false
      }
    }
  }
  private var nativeView: NativeView?
  // Only the next fresh observation can consume a successful move. A
  // separate approval, view and action ID are required to press anything.
  private var revealedIntent: UInt64?
  // A completed, non-submitting edit is the only predecessor of a native
  // search confirmation. Its exact field, button and page stay in the backend.
  private struct SearchEdit {
    let view, plan, intent: UInt64
    let frame: LiveCapture.ReadStamp
    enum Next { case submit, homeSubmit, video }
    var next: Next = .submit
    var expires: TimeInterval? = nil
    var valid: Bool { next != .video || expires.map { ProcessInfo.processInfo.systemUptime < $0 } == true }
  }
  private var pendingSearch: SearchEdit?
  private struct AddressStage {
    let edit: SearchEdit
    let operation: LiveBlankAddress
    let expires: TimeInterval
    var valid: Bool { ProcessInfo.processInfo.systemUptime < expires }
  }
  private var pendingAddress: AddressStage?
  /// One immediately following draft can use this window. The helper also
  /// pins the file, app launch, field and window locally, including across
  /// the stream change caused by an explicitly approved raise.
  private struct DocumentWindow {
    let name: LiveDocumentName
    let view, plan, capture, continuity: UInt64
    let intent: UInt64?
  }
  private var documentWindow: DocumentWindow?
  private var cueAction: String?
  private var cueSerial = 0
  private var cueReady = false
  /// The person can see this question, whole. The Host says so once the app has drawn it. An older Host never does, and
  /// its question counts as shown from the start.
  private var cueShown = false
  private var cueClosedAt: TimeInterval?
  private var releasing = false
  private let ledger = LiveActionLedger()
  /// The one action ⌘↵ approved and no act has spent yet. Set only by the key capture.
  private var approvedAction: String?
  /// The planning generation the cue behind `approvedAction` was raised in. An approval never crosses a generation:
  /// a cue pending when the Host moved on can't later deliver under a new one (primitive review of c83f2a78).
  private var cueGeneration: UInt64 = 0
  private var approvedGeneration: UInt64?
  /// Owner-enabled Autopilot: set only by a `driver/fence` open that says so, and cleared by everything that
  /// clears `approvedAction` or closes the fence (takeover, onset, stop, cue change, act).
  private var autopilotFence = false
  /// The planning generation of a verified `replace_field` whose Return the Host may still send (`into`). One use:
  /// spent by the next act of any kind, and voided by real input outside the Island (even while no fence is open:
  /// the person may move between the edit and the Return), stop, a rebind or a closing fence.
  private var armedReturn: UInt64?
  /// The planning generation of an act the Host sent with `arm`: the very next act, if it is a Return, depends on it
  /// and goes only while `armedReturn` still holds for it (primitive review of 9b2760b5: a Return after a cursor
  /// typing step went into whatever field held focus next). Spent by the next act of any kind.
  private var dependentReturn: UInt64?
  // Navigation has a separate one-shot approval. It never authorizes driver/act,
  // opens an input fence, changes the bound window or uses a model proposal.
  private struct NavigationCue {
    let id: String
    let generation, intent: UInt64
    let request: BrowserNavigation
    let expires: TimeInterval
    var approved = false
  }
  private var navigation: NavigationCue?
  private var browserCue = false
  private var stopping = false
  /// When this session last saw a physical event, for `driver/idle`.
  private var lastHumanAt: TimeInterval?
  private var lastEscapeAt: TimeInterval?

  init(session: String, backend: LiveBackend, capture: LiveCueCapturing, config: Config = Config(),
    actionQueue: DispatchQueue = DispatchQueue(label: "live-session.actions"),
    notifyQueue: DispatchQueue = DispatchQueue(label: "live-session.notify"),
    send: @escaping @Sendable ([String: Any]) -> Void, onEscape: @escaping @Sendable () -> Void = {},
    onEnd: @escaping @Sendable () -> Void) {
    self.session = session; self.backend = backend; self.capture = capture; self.config = config
    self.actionQueue = actionQueue; self.notifyQueue = notifyQueue
    self.send = send; self.onEscape = onEscape; self.onEnd = onEnd
    // Record the repaint before queueing its notice. The Host may already have sent an
    // action when the write completes. A rebind restarts the revision in a newer generation.
    backend.onFrameChange { [weak self] generation, revision in
      guard let self else { return }
      lock.lock(); defer { lock.unlock() }
      guard !ended, (generation, revision) > latestFrame else { return }
      latestFrame = (generation, revision)
      notify("driver/frame", ["generation": NSNumber(value: generation), "revision": NSNumber(value: revision)])
    }
  }

  // MARK: Test/inspection helpers
  var isFenceOpen: Bool { lock.lock(); defer { lock.unlock() }; return fenceOpen }
  var isCuePending: Bool { lock.lock(); defer { lock.unlock() }; return cueAction != nil }
  var isEnded: Bool { lock.lock(); defer { lock.unlock() }; return ended }

  // MARK: Wire

  static let ids = Set(["driver/target", "driver/observe", "driver/fence", "driver/cue", "driver/act", "driver/dial", "driver/navigate", "driver/resolve_app", "driver/page", "driver/desktop", "driver/idle", "driver/stop"])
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
    // The reader can process a closing fence before an older ordinary request gets CPU.
    let receivedSerial = cueSerial
    lock.unlock()
    if method == "driver/stop" { return end() }
    if method == "driver/fence" { return reply(id, fence(params)) }
    actionQueue.async { [self] in
      let result = method == "driver/cue" ? cue(params, receivedSerial: receivedSerial) : run(method, params)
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
    if done { return }
    sendLock.lock(); defer { sendLock.unlock() }
    send(value)
  }
  private func notify(_ method: String, _ params: [String: Any]) {
    notifyQueue.async { [self] in
      var p = params; p["session"] = session
      emit(["jsonrpc": "2.0", "method": method, "params": p])
    }
  }

  #if DEBUG
  /// Test hook: one notification line, as `driver/takeover` would send.
  func notifyForTest() { notify("driver/takeover", ["reason": "pointer"]) }
  #endif

  /// Ends the reservation (registry sends `driver/ended` and shuts the channel).
  func end() {
    lock.lock()
    stopping = true; fenceOpen = false
    retireCueLocked()
    lock.unlock()
    onEnd()
  }

  /// Called by the registry from `endLocked`. Never blocks.
  func shutdown() {
    lock.lock()
    ended = true; stopping = true; fenceOpen = false
    retireCueLocked()
    armedReturn = nil; dependentReturn = nil
    lock.unlock()
    backend.abortDial()
    backend.close()
  }

  private func run(_ method: String, _ p: [String: Any]) -> Reply {
    switch method {
    case "driver/target": return target(p)
    case "driver/observe": return observe(p)
    case "driver/navigate": return navigate(p)
    case "driver/resolve_app": return resolveApp(p)
    case "driver/page": return page()
    case "driver/act": return act(p)
    case "driver/dial": return dial(p)
    case "driver/desktop": return desktop(p)
    case "driver/idle": return idle(p)
    default: return .end
    }
  }

  // MARK: driver/target, observe

  /// Binds (or re-binds, once per goal). A re-bind drops the old binding first: nothing approved or fenced
  /// for the previous window can reach the new one, and a refused bind leaves the session unbound.
  private func target(_ p: [String: Any]) -> Reply {
    var hint: LiveTargetHint?
    let preserve = p["preserve_window"] != nil
    if preserve {
      guard let value = p["preserve_window"] as? NSNumber, CFGetTypeID(value) == CFBooleanGetTypeID(),
        value.boolValue, p["pid"] == nil, p["bundle_id"] == nil, p["window"] == nil else { return .end }
    }
    var exact = false
    if let raw = p["exact"] {
      guard let value = raw as? NSNumber, CFGetTypeID(value) == CFBooleanGetTypeID(), value.boolValue,
        p["window"] != nil else { return .end }
      exact = true
    }
    if p["pid"] != nil || p["bundle_id"] != nil || p["window"] != nil {
      guard let pid = Self.uint(p["pid"]), pid >= 1, pid <= UInt64(Int32.max), let bundle = p["bundle_id"] as? String,
        !bundle.isEmpty, bundle.utf8.count <= 255 else { return .end }
      var window: UInt32?
      if let raw = p["window"] {
        guard let w = Self.uint(raw), w <= UInt64(UInt32.max) else { return .end }
        window = UInt32(w)
      }
      hint = LiveTargetHint(pid: Int32(pid), bundle: bundle, windowID: window, exact: exact)
    }
    lock.lock()
    let previouslyBound = bound
    retireCueLocked()
    bound = false; observedFrame = nil; fenceOpen = false; approvedAction = nil
    pendingSearch = nil
    pendingAddress = nil
    documentWindow = nil
    nativeView = nil
    watchingPlan = nil
    takeoverLatched = interruptedPlan == generation
    autopilotFence = false; navigation = nil; browserCue = false; armedReturn = nil; dependentReturn = nil
    lock.unlock()
    backend.abortDial()
    do {
      guard !preserve || previouslyBound else { return .fail("target_unavailable") }
      let info = try preserve ? backend.preserveTarget() : backend.bindTarget(hint:hint)
      lock.lock()
      bound = !stopping
      lock.unlock()
      var out: [String: Any] = ["app": info.app, "window_title": info.windowTitle, "bound": true]
      if preserve { out["preserved"] = true }
      if let id = info.bundleID { out["bundle_id"] = id }
      if let pid = info.pid { out["pid"] = Int(pid) }
      if let window = info.windowID { out["window"] = Int(window) }
      return .ok(out)
    } catch let e as Refusal { return .fail(e.code) } catch { return .fail("target_unavailable") }
  }

  /// Return has no model proposal to reuse. Before its first projection
  /// only, let one pending paint land so the AX read can start on the
  /// resulting frame. A quiet stream just uses its current frame. Neither
  /// a timeout nor a delayed notification can authorize a different stamp.
  private func startReturnRead(_ first: LiveCapture.ReadStamp, view: UInt64, plan: UInt64,
    serial: Int, island: UInt64, intent: UInt64?, frame: inout Frame) -> LiveCapture.ReadStamp? {
    let start = config.uptime()
    var prior = first
    // Only wait on the action queue. Stop, fence and human input remain
    // independent and never need to wait for the capture producer.
    for _ in 0..<64 {
      lock.lock()
      guard bound, !ended, !stopping, !fenceOpen, approvedAction == nil, cueAction == nil, !takeoverLatched,
        plan == generation, plan == watchingPlan, interruptedPlan != plan, view == latestView,
        serial == cueSerial, island == islandRevision, intent == fenceIntent,
        let stamp = backend.captureFrame, prior.sameStream(as:stamp),
        latestFrame.generation == first.generation, latestFrame.revision <= stamp.revision
      else { lock.unlock(); return nil }
      let pending = latestFrame.revision != stamp.revision
      let current = latestFrame
      lock.unlock()
      let elapsed = config.uptime()-start
      guard elapsed.isFinite, elapsed >= 0 else { return nil }
      let remaining = 0.240 - elapsed
      let repainted = stamp.revision != first.revision
      guard !repainted || remaining >= 0 else { return nil }
      if !pending && (repainted || remaining <= 0.0001) {
        frame = current
        return stamp
      }
      guard remaining > 0.0001 else { return nil }
      prior = stamp
      config.sleep(min(remaining,0.005))
    }
    return nil
  }

  private func observe(_ p: [String: Any]) -> Reply {
    guard let view = Self.uint(p["view"]), view >= 1, let detail = p["detail"] as? String,
      detail == "ax" || detail == "ax+safe-image-v1" else { return .end }
    let plan = Self.uint(p["planning_generation"])
    if p["planning_generation"] != nil, plan == nil || plan == 0 { return .end }
    let nativeKind = p["native_action"] as? String, from = Self.uint(p["native_from"])
    let document = LiveDocumentOperation(p["document"])
    let tab = LiveTabTitle(p["tab"])
    let item = LiveItemRequest(p["item"])
    let resultPosition = Self.uint(p["result_position"])
    let video = nativeKind == "search_video"
    if nativeKind == "result_link" || video || p["result_position"] != nil {
      guard nativeKind == "result_link" || video, let rank = resultPosition, (1...5).contains(rank),
        detail == "ax", p.count == (from == nil ? 6 : 7) else { return .end }
    }
    if nativeKind == "item" || p["item"] != nil {
      guard item != nil, nativeKind == "item", detail == "ax", p.count == (from == nil ? 6 : 7)
      else { return .end }
    }
    if nativeKind == "search_submit" || nativeKind == "result_query" || nativeKind == "home_query" {
      guard detail == "ax", p.count == (from == nil ? 5 : 6) else { return .end }
    }
    if nativeKind == "tab" || p["tab"] != nil {
      guard tab != nil, nativeKind == "tab", detail == "ax", p.count == (from == nil ? 6 : 7)
      else { return .end }
    }
    if nativeKind == "document" || p["document"] != nil {
      guard document != nil, nativeKind == "document", detail == "ax",
        p.count == (from == nil ? 6 : 7) else { return .end }
    }
    if let nativeKind, LiveFieldState(rawValue:nativeKind) != nil {
      guard detail == "ax", p.count == (from == nil ? 5 : 6) else { return .end }
    }
    if p["native_action"] != nil || p["native_from"] != nil {
      guard let nativeKind, ["insert","replace","replace_empty","replace_draft","replace_with_search","selection","newline","pause","resume","resume_revealed","document","tab","item","search_submit","result_link","result_query","home_query","search_video"].contains(nativeKind), plan != nil, p["crop"] == nil,
        p["native_from"] == nil || (from != nil && detail == "ax") else { return .end }
    }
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
    // A goal or explicit Continue closes the fence at a newer generation
    // before it reads. The observation must never be able to advance it.
    guard plan.map({ $0 == generation }) ?? true, interruptedPlan != generation else {
      lock.unlock(); return .fail("stale")
    }
    let previous = nativeView
    let continuity = nativeKind == nil ? nil : backend.captureContinuity
    let address = from == nil ? pendingAddress : previous?.addressStage
    pendingAddress = nil
    let stream = tab?.address == nil ? nil : backend.captureFrame
    if let operation = tab?.address {
      guard let stream, stream.continuity == continuity,
        from == nil || previous?.addressStream?.sameStream(as:stream) == true,
        !fenceOpen, approvedAction == nil, !takeoverLatched
      else { lock.unlock(); return .fail("stale") }
      if operation.phase == .load {
        guard let address, address.valid, operation.follows(address.operation),
          plan == address.edit.plan, plan == watchingPlan, address.edit.intent == fenceIntent,
          (from != nil || latestView == address.edit.view), address.edit.frame.sameStream(as:stream)
        else { lock.unlock(); return .fail("stale") }
      }
    }
    let search = from == nil ? pendingSearch : previous?.searchEdit
    pendingSearch = nil
    if nativeKind == "search_submit" || video {
      guard let search, (search.next == .video) == video, search.valid,
        plan == search.plan, plan == watchingPlan, search.intent == fenceIntent,
        (from != nil || latestView == search.view), search.frame.sameStream(as:backend.captureFrame),
        search.frame.continuity == continuity, !fenceOpen, approvedAction == nil, !takeoverLatched
      else { lock.unlock(); return .fail("stale") }
    }
    let revealed = revealedIntent
    revealedIntent = nil
    if nativeKind == "resume_revealed" {
      guard detail == "ax", let previous, let intent = from == nil ? revealed : previous.resumeIntent,
        (from == nil ? previous.moveOnly && previous.refreshed : previous.kind == nativeKind),
        previous.view == latestView, previous.plan == plan, plan == watchingPlan, intent == fenceIntent,
        previous.capture == latestFrame.generation, previous.continuity == continuity,
        !fenceOpen, approvedAction == nil, !takeoverLatched
      else { lock.unlock(); return .fail("stale") }
    }
    let located = documentWindow
    documentWindow = nil
    if document?.kind == .append, from == nil {
      guard let located, previous?.document?.kind == .focus, previous?.view == located.view,
        located.view == latestView, located.plan == plan, plan == watchingPlan,
        located.name == document?.name, located.capture == latestFrame.generation,
        located.continuity == continuity, located.intent == fenceIntent,
        !fenceOpen, approvedAction == nil, !takeoverLatched else {
        lock.unlock(); return .fail("stale")
      }
    }
    if let from {
      guard let previous, !previous.refreshed, previous.plan == plan, watchingPlan == plan,
        previous.continuity == continuity, previous.document == document, previous.tab == tab, previous.item == item,
        previous.kind == nativeKind, previous.resultPosition == resultPosition, previous.view == from, latestView == from, previous.capture == latestFrame.generation,
        !fenceOpen, approvedAction == nil, !takeoverLatched
      else { lock.unlock(); return .fail("stale") }
    }
    nativeView = nil
    if let plan { watchingPlan = plan }
    latestView = view
    // An observation can itself take long enough to span a repaint. Only a successful
    // projection can authorize an effect, and only against the frame it started on.
    var frame = latestFrame
    let capturedFrom = backend.captureContinuity
    let serial = cueSerial, island = islandRevision, intent = fenceIntent
    observedFrame = nil
    // A fresh observation is how the host resumes after `continue`.
    takeoverLatched = false
    let exempt = islandRects
    lock.unlock()
    // Accepted frames are stamped under the capture lock before the
    // asynchronous notice that advances latestFrame. Check both sources.
    let captureStart = backend.captureFrame
    var readStart = nativeKind == "newline" ? captureStart : nil
    if nativeKind == "newline", readStart == nil || readStart?.continuity != continuity { return .fail("stale") }
    if from == nil, let plan, let start = readStart, frame.generation != 0 {
      guard let aligned = startReturnRead(start,view:view,plan:plan,serial:serial,
        island:island,intent:intent,frame:&frame) else { return .fail("stale") }
      readStart = aligned
    }
    if nativeKind == "newline", from != nil,
      previous?.documentRead?.sameStream(as:readStart) != true { return .fail("stale") }
    do {
      let projection: [String:Any]
      var edit: NativeView?
      var alreadyFocused: LiveDocumentName?
      if let document, document.kind == .focus {
        guard let plan, let continuity, let name = document.name,
          from == nil || located == nil,
          let focused = backend.locateDocument(document,view:view,from:from,exempt:exempt),
          (!focused || from == nil), continuity == backend.captureContinuity else { return .fail("stale") }
        // The ref never indexes the general AX table and cannot authorize a click.
        projection = ["native_kind":"document","native_ref":"e1","view":view,"focused":focused]
        edit = NativeView(view:view,plan:plan,kind:"document",ref:"e1",refreshed:from != nil,
          capture:frame.generation,continuity:continuity,document:document,tab:nil)
        if focused { alreadyFocused = name }
      } else if let item {
        guard let plan, let continuity, let ref = backend.observeItem(item,view:view,from:from,exempt:exempt),
          LiveProposal.isRef(ref), from == nil || previous?.ref == ref, continuity == backend.captureContinuity
        else { return .fail("stale") }
        projection = ["native_kind":"item","native_ref":ref,"view":view]
        edit = NativeView(view:view,plan:plan,kind:"item",ref:ref,refreshed:from != nil,
          capture:frame.generation,continuity:continuity,document:nil,tab:nil,item:item)
      } else if let tab {
        guard let plan, let continuity, let ref = backend.observeTab(tab,view:view,from:from,exempt:exempt),
          LiveProposal.isRef(ref), from == nil || previous?.ref == ref, continuity == backend.captureContinuity
        else { return .fail("stale") }
        projection = ["native_kind":"tab","native_ref":ref,"view":view]
        edit = NativeView(view:view,plan:plan,kind:"tab",ref:ref,refreshed:from != nil,
          capture:frame.generation,continuity:continuity,document:nil,tab:tab,
          addressStage:tab.address?.phase == .load ? address : nil,addressStream:stream)
      } else if let position = resultPosition {
        guard let plan, let continuity,
          let kind = nativeKind, let (ref,read) = try backend.observeResult(view:view,position:position,
            submittedFrom:video ? search?.view : nil,from:from,exempt:exempt),
          LiveProposal.isRef(ref), read["image"] is NSNull, read["withheld"] is NSNull,
          Self.uint(read["view"]) == view, from == nil || previous?.ref == ref,
          continuity == backend.captureContinuity else { return .fail("stale") }
        projection = ["native_kind":kind,"native_ref":ref,"observation":read,"confirmed_position":position]
        edit = NativeView(view:view,plan:plan,kind:kind,ref:ref,refreshed:from != nil,
          capture:frame.generation,continuity:continuity,document:nil,tab:nil,searchEdit:video ? search : nil,
          resultPosition:position)
      } else if let nativeKind, let plan,
        let (ref, read) = try backend.observeNative(view:view,
          kind:document?.focusedEditor == true ? "focused_cursor" : nativeKind,from:from,exempt:exempt) {
        guard LiveProposal.isRef(ref), read["image"] is NSNull, read["withheld"] is NSNull,
          Self.uint(read["view"]) == view, from == nil || previous?.ref == ref
        else { return .fail("stale") }
        guard let continuity, continuity == backend.captureContinuity else { return .fail("stale") }
        let moveOnly = nativeKind == "resume" && backend.playerNeedsReveal
        let exposed = nativeKind == "resume_revealed"
        guard from == nil || previous?.moveOnly == moveOnly,
          !exposed || (!backend.playerNeedsReveal && previous?.ref == ref) else { return .fail("stale") }
        if let document {
          guard backend.documentReady(document,view:view,from:from) else { return .fail("stale") }
          projection = ["native_kind":nativeKind,"native_ref":ref,"view":view]
        } else {
          projection = ["native_kind":moveOnly ? "reveal" : nativeKind,"native_ref":ref,"observation":read]
        }
        edit = NativeView(view:view, plan:plan, kind:nativeKind, ref:ref, refreshed:from != nil,
          capture:frame.generation, continuity:continuity, document:document, tab:nil,
          moveOnly:moveOnly,resumeIntent:exposed ? (revealed ?? previous?.resumeIntent) : nil,
          searchEdit:nativeKind == "search_submit" ? search : nil)
      } else {
        // An ambiguous selection or player never grants pixel authority.
        guard from == nil, LiveFieldState(rawValue:nativeKind ?? "") == nil,
          !["pause","resume","resume_revealed","selection","search_submit","result_query","home_query"].contains(nativeKind ?? ""), document == nil
        else { return .fail("stale") }
        projection = try backend.observe(view: view, detail: detail, crop: crop, exempt: exempt)
      }
      var result = projection
      // Report only a required count verified by the native inventory.
      // Never disclose inventories from ordinary unqualified observations.
      if let count = edit?.document?.name?.windowCount ?? edit?.tab?.tabCount {
        result["confirmed_count"] = count
      }
      if edit?.kind == "result_query" { result["confirmed_source"] = LiveWebSource.results.rawValue }
      if edit?.kind == "home_query" { result["confirmed_source"] = "home" }
      if let source = edit?.item?.source { result["confirmed_source"] = source.rawValue }
      if let phase = edit?.tab?.address?.phase { result["confirmed_phase"] = phase.rawValue }
      if let source = edit?.tab?.source {
        result["confirmed_source"] = source.rawValue
      }
      guard let data = try? JSONSerialization.data(withJSONObject: result), data.count <= Self.maxResponseLine
      else { return .fail("too_large") }
      if edit == nil, projection["withheld"] is NSNull, Self.uint(projection["view"]) == view,
        let requested = p["visual_timing"] as? NSNumber, CFGetTypeID(requested) == CFBooleanGetTypeID(), requested.boolValue,
        data.count < Self.maxResponseLine - 512 {
        if let timing = backend.observationTiming(for: view),
          Self.uint(timing["view"]) == view, JSONSerialization.isValidJSONObject(timing),
          let encoded = try? JSONSerialization.data(withJSONObject: timing), encoded.count <= 256 {
          result["visual_timing"] = timing
        }
        if detail == "ax+safe-image-v1", projection["image"] is NSNull,
          let reason = backend.imageSkipReason(for: view), LiveProjector.ImageSkipReason(rawValue: reason) != nil {
          result["image_skip_reason"] = reason
        }
      }
      lock.lock()
      // A local document Return must first finish BOTH reads without a
      // repaint. Only a completed approval candidate can be checked again.
      if let readStart {
        guard let readEnd = backend.captureFrame, readStart == readEnd, serial == cueSerial,
          island == islandRevision, intent == fenceIntent, !fenceOpen, approvedAction == nil else {
          lock.unlock(); return .fail("stale")
        }
        edit?.documentRead = readStart
      }
      guard !stopping, !takeoverLatched, plan == nil || (plan == generation && plan == watchingPlan),
        nativeKind != "search_submit" || search?.frame.sameStream(as:backend.captureFrame) == true,
        tab?.address == nil || stream?.sameStream(as:backend.captureFrame) == true,
        nativeKind != "newline" || frame == latestFrame else {
        lock.unlock(); return .fail("stale")
      }
      nativeView = edit
      if let alreadyFocused, let edit, !fenceOpen, frame.generation == latestFrame.generation {
        documentWindow = DocumentWindow(name:alreadyFocused,view:view,plan:edit.plan,capture:edit.capture,
          continuity:edit.continuity,intent:fenceIntent)
      }
      // A draft can only inform a proposal. No fence can turn it into input.
      observedCapture = captureStart
      observedFrame = edit?.refreshed == false ? nil : frame
      observedContinuity = capturedFrom == backend.captureContinuity ? capturedFrom : nil
      lock.unlock()
      return .ok(result)
    } catch let e as Refusal { return .fail(e.code) } catch { return .fail("capture_unavailable") }
  }

  // MARK: driver/fence

  private func fence(_ p: [String: Any]) -> Reply {
    // Rects-only form (additive to §3.3): `{session, island_rects}` replaces the takeover-exemption rects and
    // touches nothing else, so the Island resizing between ⌘↵ and the act cannot void the approval.
    let rectsOnly = p["open"] == nil && p["planning_generation"] == nil && p["island_rects"] != nil
    guard rectsOnly || (p["open"] as? Bool != nil && Self.uint(p["planning_generation"]) != nil) else { return .end }
    let open = p["open"] as? Bool ?? false, gen = Self.uint(p["planning_generation"]) ?? 0
    var rects: [CGRect]?
    if let raw = p["island_rects"] {
      guard let list = raw as? [[Double]], list.count <= 4,
        list.allSatisfy({ $0.count == 4 && $0.allSatisfy(\.isFinite) && $0[2] >= 0 && $0[3] >= 0 }) else { return .end }
      rects = list.map { CGRect(x: $0[0], y: $0[1], width: $0[2], height: $0[3]) }
    }
    var intent: UInt64?
    if let raw = p["intent_revision"] { guard let n = Self.uint(raw) else { return .end }; intent = n }
    lock.lock(); defer { lock.unlock() }
    // An old plan can still finish a poll after its task was cancelled.
    // Deny that generation before even its intent or exemption rects can
    // overwrite a newer binding. Stop and takeover have independent paths.
    if !rectsOnly, gen < generation {
      return .ok(["open": false, "planning_generation": NSNumber(value: generation)])
    }
    if let rects, rects != islandRects {
      islandRects = rects
      islandRevision &+= 1
    }
    if rectsOnly { return .ok(["open": fenceOpen, "planning_generation": NSNumber(value: generation)]) }
    // Any non-rect fence invalidates a prepared browser action.
    navigation = nil
    pendingSearch = nil
    pendingAddress = nil
    if let intent { fenceIntent = intent }
    // A late listener must not capture keys for a discarded browser handoff,
    // a closed plan, or any cue queued before this fence.
    let pendingAtOpen = cueAction != nil
    if !open || gen > generation || (browserCue && pendingAtOpen) {
      retireCueLocked()
    } else if !pendingAtOpen {
      cueSerial += 1
    }
    if gen > generation {
      armedReturn = nil; dependentReturn = nil
      // A new generation voids whatever the old one cued or approved: the approval was for that plan only.
      approvedAction = nil; approvedGeneration = nil; autopilotFence = false
    }
    if gen > generation || !open { watchingPlan = nil }
    documentWindow = nil
    revealedIntent = nil
    generation = gen
    if !open {
      armedReturn = nil
      fenceOpen = false; autopilotFence = false
      // Onset closes the fence first: whatever was approved is void, and an open dial stops writing.
      approvedAction = nil; autopilotFence = false
      backend.abortDial()
    } else {
      // Open only for the current generation, never while a takeover/cue/stop is in force.
      fenceOpen = bound && gen == generation && !takeoverLatched && !pendingAtOpen && !stopping
      autopilotFence = fenceOpen && (p["autopilot"] as? Bool) == true
    }
    return .ok(["open": fenceOpen, "planning_generation": NSNumber(value: generation)])
  }

  // MARK: driver/act

  private func receipt(_ id: String, _ view: UInt64, _ status: String, _ effects: Int, _ detail: String) -> Reply {
    .ok(["action_id": id, "view": NSNumber(value: view), "status": status, "effects": effects, "detail": detail, "next_view": NSNull()])
  }

  /// Verbs `driver/act` accepts. point/inspect post nothing; the rest of the proposal verbs are
  /// host-side only (wait/ask/finish/stop never reach the helper).
  private static let effectVerbs: Set<String> = ["click", "scroll", "replace_field", "type_text", "press_key"]
  private static let actVerbs: Set<String> = ["click", "scroll", "replace_field", "type_text", "press_key", "point", "inspect"]

  private func act(_ p: [String: Any]) -> Reply {
    guard let rawBinding = p["binding"] as? [String: Any], var rawProposal = p["proposal"] as? [String: Any],
      let verb = rawProposal["verb"] as? String,
      let bindingData = try? JSONSerialization.data(withJSONObject: rawBinding),
      let binding = try? LiveBinding.decode(bindingData),
      case .driverSession(let owner) = binding.owner, owner == session
    else { return .end }
    let id = binding.actionID, view = binding.view
    func fail(_ status: String, _ detail: String) -> Reply { receipt(id, view, status, 0, detail) }
    // The Host supplies the independently resolved recipient inside the
    // strict wire proposal. Older helpers (and the model parser) reject
    // the extra key. Older Hosts cannot issue unpinned pixel actions.
    guard p["at_ref"] == nil else { return fail("refused","bad_proposal") }
    let atRef: String?
    if rawProposal["at"] != nil && Self.effectVerbs.contains(verb) {
      guard ["click","scroll","type_text"].contains(verb),
        let ref = rawProposal.removeValue(forKey:"at_ref") as? String, LiveProposal.isRef(ref),
        rawProposal["ref"] == nil else { return fail("refused","bad_proposal") }
      atRef = ref
    } else {
      guard rawProposal["at_ref"] == nil else { return fail("refused","bad_proposal") }
      atRef = nil
    }
    let value = p["value"]
    if value != nil, !(value is String) { return fail("refused", "bad_value") }
    let proposal: LiveProposal?
    let document: LiveDocumentOperation?
    let tab: LiveTabTitle?
    var item: LiveItemRequest?
    var reveal: String?
    if verb == "reveal" {
      guard p.count == 3, rawProposal.count == 3, Self.uint(rawProposal["view"]) == view,
        let operation = rawProposal["operation"] as? [String:Any], operation.count == 1,
        let ref = operation["ref"] as? String, LiveProposal.isRef(ref)
      else { return fail("refused","bad_proposal") }
      reveal = ref
      proposal = nil
      document = nil
      tab = nil
    } else if verb == "document" {
      // The Host's local request is outside the model vocabulary. Require
      // the exact operation twice observed for this action, with no keys,
      // values, coordinates, arming or other modifiers.
      guard p.count == 3, rawProposal.count == 3, Self.uint(rawProposal["view"]) == view,
        let operation = LiveDocumentOperation(rawProposal["operation"]) else { return fail("refused","bad_proposal") }
      document = operation
      proposal = nil
      tab = nil
    } else if verb == "item" {
      guard p.count == 3, rawProposal.count == 3, Self.uint(rawProposal["view"]) == view,
        let operation = LiveItemRequest(rawProposal["operation"]) else { return fail("refused","bad_proposal") }
      proposal = nil
      document = nil
      tab = nil
      item = operation
    } else if verb == "tab" {
      guard p.count == 3, rawProposal.count == 3, Self.uint(rawProposal["view"]) == view,
        let title = LiveTabTitle(rawProposal["operation"]) else { return fail("refused","bad_proposal") }
      proposal = nil
      document = nil
      tab = title
    } else {
      guard Self.actVerbs.contains(verb) else { return fail("refused", "verb_not_allowed") }
      guard let proposalData = try? JSONSerialization.data(withJSONObject: rawProposal),
        let decoded = try? LiveProposal.decode(proposalData)
      else { return fail("refused", ["replace_field", "type_text"].contains(verb) ? "bad_value" : "bad_proposal") }
      guard decoded.view == view else { return fail("stale", "view_mismatch") }
      proposal = decoded
      document = nil
      tab = nil
    }
    let spends = document != nil || tab != nil || item != nil || reveal != nil || Self.effectVerbs.contains(verb)
    let text = value as? String
    // `into`: the Host's own Return after a verified edit names the field it must land in. Host-built, outside the
    // model's proposal grammar; only Return, and only that field while it holds focus (`LiveAct.pressKeyIn`).
    let into = p["into"]
    // `arm`: the Host asks for this edit to arm its one Return only when the request goes on after it. An edit with
    // nothing after it arms nothing, so moving the mouse afterwards is not a takeover (review of e3d9064b).
    if let raw = p["arm"] {
      // A named replacement, a cursor typing step, or a key that is not itself a Return (primitive review of 9b2760b5).
      // Never a click: no click is a Return's destination (primitive review of 9c8bb0f3).
      let armable: Bool = {
        switch proposal?.verb {
        case .replaceField: return true
        case .typeText(let ref, _): return ref == nil
        case .pressKey(let keys): return !Self.isReturn(keys)
        default: return false
        }
      }()
      guard let flag = raw as? NSNumber, CFGetTypeID(flag) == CFBooleanGetTypeID(), armable
      else { return fail("refused", "bad_proposal") }
    }
    let arm = p["arm"] as? Bool == true
    // `repaints`: a routine step on a listed control, matched by the Host in a look taken just before. The control itself
    // is checked again below, and so are these beside it, the words that say what it acts on. A video or a cursor
    // elsewhere in the window doesn't void it.
    if let raw = p["repaints"] {
      let listed: Bool = {
        switch proposal?.verb {
        case .click, .scroll: return true
        default: return false
        }
      }()
      guard let refs = raw as? [String], refs.count <= 12, refs.allSatisfy(LiveProposal.isRef), listed, !arm, into == nil
      else { return fail("refused", "bad_proposal") }
    }
    if let into {
      // Return exactly as approved, modifiers included (Shift+Return is a new line, not Send: review of e3d9064b).
      guard let ref = into as? String, LiveProposal.isRef(ref), case .pressKey(let keys) = proposal?.verb,
        Self.isReturn(keys)
      else { return fail("refused", "bad_proposal") }
    }

    // Atomic admission: all five binding fields, fence, cue, takeover, approval, ledger. Then `executing`.
    lock.lock()
    guard !stopping, bound, navigation == nil else { lock.unlock(); return fail("refused", "not_allowed") }
    revealedIntent = nil
    pendingSearch = nil
    pendingAddress = nil
    let staged = nativeView?.addressStage
    // A refused submission also spends the staged address.
    nativeView?.addressStage = nil
    guard nativeView?.document == document, nativeView?.tab == tab, nativeView?.item == item,
      (nativeView?.moveOnly == true) == (reveal != nil)
    else { lock.unlock(); return fail("refused","bad_proposal") }
    if let edit = nativeView {
      guard !arm, into == nil, edit.plan == generation, watchingPlan == generation,
        edit.view == view, edit.refreshed,
        (edit.kind != "search_submit" && edit.kind != "search_video") ||
          (edit.searchEdit?.valid == true && edit.searchEdit?.intent == binding.intentRevision),
        edit.tab?.address?.phase != .load ||
          (staged?.valid == true && staged?.edit.intent == binding.intentRevision),
        edit.resumeIntent == nil || edit.resumeIntent == binding.intentRevision,
        proposal.map({ edit.permits($0.verb,text:text) }) ??
          ((document != nil && edit.kind == "document") || (tab != nil && edit.kind == "tab")
            || (item != nil && edit.kind == "item")
            || (edit.moveOnly && edit.kind == "resume" && reveal == edit.ref && fenceIntent == binding.intentRevision))
      else { lock.unlock(); return fail("refused", "bad_proposal") }
    }
    // With an exact revision from the fence, the binding must match it. Without one the helper cannot
    // know it, so it is a monotonic high-water mark: an older revision is stale, a newer one raises it.
    let intentStale = binding.intentRevision < maxIntent
    maxIntent = max(maxIntent, binding.intentRevision)
    // One approval covers exactly one action; any effect attempt spends it, whatever the outcome.
    let approved = (approvedAction == id && approvedGeneration == binding.planningGeneration
        && binding.planningGeneration == generation)
      || (autopilotFence && fenceOpen && !takeoverLatched && cueAction == nil)
    // What a person approved is still exactly the picture they saw.
    let beside = autopilotFence && approvedAction != id ? p["repaints"] as? [String] : nil
    if spends { approvedAction = nil; approvedGeneration = nil; autopilotFence = false }
    // The Host's Return spends the edit's arming; any other act voids it. Taken before any refusal below, so a
    // refused or failed Return can never be tried again.
    let armed = armedReturn == binding.planningGeneration
    let dependent = dependentReturn == binding.planningGeneration
    if spends || into != nil { armedReturn = nil; dependentReturn = nil }
    if arm { dependentReturn = binding.planningGeneration }
    if into != nil, !armed { lock.unlock(); return fail("refused", "submit_unarmed") }
    // A Return that follows an armed step goes only on that step's arming: verified, and nothing real in between.
    if dependent, into == nil, case .pressKey(let keys) = proposal?.verb, Self.isReturn(keys), !armed {
      lock.unlock(); return fail("refused", "submit_unarmed")
    }
    let state = LiveHelperState(session: session, generation: generation, intent: fenceIntent ?? (intentStale ? maxIntent : binding.intentRevision),
      latestView: latestView, fenceOpen: fenceOpen, takeover: takeoverLatched)
    if cueAction != nil { lock.unlock(); return fail("refused", "cue_pending") }
    var effect: LiveEffect?
    let decision: LiveDecision
    if let proposal {
      decision = LivePolicy.check(level:.supervised,binding:binding,state:state,proposal:proposal,value:text,ledger:ledger)
    } else if let reveal {
      decision = LivePolicy.checkReveal(level:.supervised,binding:binding,state:state,view:view,ref:reveal,ledger:ledger)
    } else if item != nil {
      decision = LivePolicy.checkItem(level:.supervised,binding:binding,state:state,view:view,ledger:ledger)
    } else if tab != nil {
      decision = LivePolicy.checkTab(level:.supervised,binding:binding,state:state,view:view,ledger:ledger)
    } else {
      decision = LivePolicy.checkDocument(level:.supervised,binding:binding,state:state,view:view,ledger:ledger)
    }
    switch decision {
    case .refuse(let code):
      lock.unlock()
      switch code {
      case "wrong_owner", "bad_binding", "wrong_session": return .end
      case "stale": return fail("stale", "binding_mismatch")
      case "takeover", "fence_closed": return fail("refused", "fence_closed")
      case "replayed": return fail("refused", "action_replayed")
      case "invalid_value": return fail("refused", "bad_value")
      default: return fail("refused", "bad_proposal")
      }
    case .noEffect:
      // point/inspect never post input; the fence still closes after the call.
      _ = ledger.record(id); fenceOpen = false; autopilotFence = false
      lock.unlock()
      return receipt(id, view, "verified", 0, "no_input")
    case .allow(let allowed): effect = allowed
    }
    guard let effect else { lock.unlock(); return fail("refused", "bad_proposal") }
    // Speech, model output and screen text cannot approve: only the key capture's ⌘↵ for THIS action (or the owner's Autopilot fence).
    guard approved else { lock.unlock(); return fail("refused", "not_approved") }
    guard ledger.record(id) else { lock.unlock(); return fail("refused", "action_replayed") }
    // Only a fresh, single-use AX proposal gets a native state check in
    // place of pixel equality. Capture loss or replacement is always stale.
    let native = nativeView
    func continuous() -> Bool {
      guard let native else { return true }
      if native.tab?.address != nil, native.addressStream?.sameStream(as:backend.captureFrame) != true { return false }
      if native.tab?.address?.phase == .load, staged?.valid != true { return false }
      if native.kind == "newline", native.documentRead?.sameStream(as:backend.captureFrame) != true { return false }
      if native.kind == "search_submit" || native.kind == "search_video" {
        guard let search = native.searchEdit, search.valid, search.frame.sameStream(as:backend.captureFrame) else { return false }
      }
      return backend.captureContinuity == native.continuity
    }
    let continuity = observedContinuity
    func holds(_ expected: Frame, _ live: Frame) -> Bool {
      expected.generation == live.generation && continuous()
        && (native?.rechecksNativeState == true || expected.revision == live.revision
          || beside != nil && continuity != nil && backend.captureContinuity == continuity)
    }
    guard let decisionFrame = observedFrame, holds(decisionFrame,latestFrame) else {
      fenceOpen = false
      lock.unlock(); return fail("stale", "frame_changed")
    }
    let decisionCapture = observedCapture
    executing = true
    let editorIsland = nativeView == nil ? nil : islandRevision
    if editorIsland != nil { observedFrame = nil }
    let exempt = islandRects
    lock.unlock()
    defer {
      lock.lock(); executing = false; fenceOpen = false; autopilotFence = false; lock.unlock()
    }

    // Second, independent check of the typed text: the same rules as the SpikeApp ApexDriver struct.
    let act: LiveAct
    switch effect {
    case .document:
      guard let document else { return fail("refused","bad_proposal") }
      act = .document(document)
    case .tab:
      guard let tab else { return fail("refused","bad_proposal") }
      act = .tab(tab)
    case .item:
      guard let item else { return fail("refused","bad_proposal") }
      act = .item(item)
    case .reveal(let ref): act = .reveal(ref:ref)
    case .click(let ref): act = .click(ref: ref)
    case .clickAt(let at): act = .clickAt(at: at)
    case .scroll(let ref, let direction, let steps): act = .scroll(ref: ref, direction: direction, steps: steps)
    case .scrollAt(let at, let direction, let steps): act = .scrollAt(at: at, direction: direction, steps: steps)
    case .replaceField(let ref, let typed):
      guard (try? ApexDriver(["snapshot": "live", "element": 1, "text": typed])) != nil else { return fail("refused", "bad_value") }
      act = .replace(ref: ref, text: typed)
    case .typeText(let ref, let typed):
      // Second, independent check; the multi-line rule applies to this verb only.
      guard LivePolicy.typeTextOK(typed) || ref == nil && typed == LivePolicy.newLine else { return fail("refused", "bad_value") }
      act = .typeText(ref: ref, text: typed)
    case .typeTextAt(let at, let typed):
      guard LivePolicy.typeTextOK(typed) else { return fail("refused", "bad_value") }
      act = .typeTextAt(at: at, text: typed)
    case .pressKey(let keys):
      guard LiveKeys.isCombo(keys) else { return fail("refused", "bad_proposal") }
      act = (into as? String).map { .pressKeyIn(ref: $0, keys: keys) } ?? .pressKey(keys: keys)
    }
    let pg = binding.planningGeneration
    func gate() -> (open: Bool, frame: Frame) {
      lock.lock(); defer { lock.unlock() }
      let covered = editorIsland.map { $0 != islandRevision } ?? false
      return (fenceOpen && generation == pg && !takeoverLatched && !stopping && !covered, latestFrame)
    }
    do {
      if case .replace(let ref, _) = act, native?.kind == "result_query" || native?.kind == "home_query" {
        try backend.revalidateQuery(view:view,ref:ref,exempt:exempt) {
          let current = gate()
          guard current.open, holds(decisionFrame,current.frame) else { throw Refusal("stale") }
        }
      }
      else if case .replace(let ref, _) = act {
        try backend.revalidateReplacement(view:view,ref:ref,exempt:exempt) {
          let current = gate()
          guard current.open, holds(decisionFrame,current.frame) else { throw Refusal("stale") }
        }
      }
      else if case .click(let ref) = act, native?.kind == "result_link" || native?.kind == "search_video" {
        guard let position = native?.resultPosition else { return fail("refused","bad_proposal") }
        try backend.revalidateResult(view:view,ref:ref,position:position,exempt:exempt)
      }
      else if case .click(let ref) = act, native?.kind == "search_submit" {
        try backend.revalidateSearch(view:view,ref:ref,exempt:exempt)
      }
      else if case .click(let ref) = act { try backend.revalidateClick(view: view, ref: ref, exempt: exempt) }
      else if case .reveal(let ref) = act { try backend.revalidateClick(view:view,ref:ref,exempt:exempt) }
      else if native?.kind == "newline" {
        guard case .pressKey("return") = act else { return fail("refused","bad_proposal") }
        try backend.revalidateDocumentReturn(view:view,exempt:exempt)
      }
      else if case .pressKeyIn(let ref, _) = act { try backend.revalidateReturn(view: view, ref: ref, exempt: exempt) }
      else if let ref = act.ref { try backend.revalidate(view: view, ref: ref, exempt: exempt) }
      else if let at = act.at {
        guard let ref = atRef else { return fail("refused","bad_proposal") }
        try backend.revalidateAt(view:view, at:at, ref:ref, exempt:exempt)
      }
      else { try backend.revalidateWindow(view: view, exempt: exempt) }
    } catch {
      if case .replace = act, (error as? Refusal)?.code == "field_not_readable" { return fail("refused", "field_not_readable") }
      if act.ref != nil { return fail("stale", Self.refRevalidationDetail(error)) }
      guard act.at != nil else { return fail("stale", "revalidate_failed") }
      // A pixel act: the pixels changing is stale (the host re-plans); any other refusal ends the goal.
      let code = Self.revalidateCode(error)
      return code == "content_changed" ? fail("stale", "content_changed") : fail("refused", code)
    }
    do {
      // Revalidation can block. Check the frame again at dispatch, before any input.
      // Once delivery starts, its own repaint cannot prove that nothing was delivered.
      let final = gate()
      guard final.open else { return fail("refused", "fence_closed") }
      guard holds(decisionFrame,final.frame) else { return fail("stale", "frame_changed") }
      // The picture in which the words beside the control were last read: the look the step was chosen on, then again
      // after each repaint. Once each, so that the last checks of the control itself are not left behind by slower reads.
      // The capture's own picture counts as well, since it can be ahead of its notice.
      var reread = decisionFrame.revision, rereadCapture = decisionCapture
      let changed = try backend.deliver(act, view: view, id: id) { sent in
        // Read before the gate, so Stop or a takeover during these reads still counts.
        if !sent, let beside {
          let picture = gate().frame.revision, capture = backend.captureFrame
          if reread != picture || rereadCapture != capture {
            guard beside.allSatisfy({ backend.stillReads(view: view, ref: $0) }) else { throw LiveNotDelivered(code: "target_changed") }
            reread = picture; rereadCapture = capture
          }
        }
        let current = gate()
        guard current.open else { throw LiveNotDelivered(code: "fence_closed") }
        // The capture producer advances before its notification reaches the session.
        // A normal click must match both, including the interval after the pointer move.
        if !sent, native == nil {
          switch act {
          case .click, .clickAt:
            let capture = backend.captureFrame
            guard decisionCapture == capture || beside != nil && decisionCapture?.sameStream(as: capture) == true else { throw LiveNotDelivered(code:"frame_changed") }
          default: break
          }
        }
        guard sent ? (native == nil || (continuous() && decisionFrame.generation == current.frame.generation))
                   : holds(decisionFrame,current.frame) else { throw LiveNotDelivered(code: "frame_changed") }
      }
      switch changed {
      case .some(true):
        if case .reveal = act {
          lock.lock()
          guard !stopping, !takeoverLatched, fenceOpen, generation == pg, watchingPlan == pg,
            fenceIntent == binding.intentRevision, latestView == view, editorIsland == islandRevision,
            holds(decisionFrame,latestFrame) else {
            lock.unlock()
            return receipt(id,view,"uncertain",1,"not_checked")
          }
          revealedIntent = binding.intentRevision
          lock.unlock()
        }
        if let document, document.kind == .focus, let name = document.name {
          lock.lock()
          guard !stopping, !takeoverLatched, fenceOpen, generation == pg, watchingPlan == pg,
            latestView == view, editorIsland == islandRevision, latestFrame.generation > decisionFrame.generation,
            // A staged capture always begins at zero. A nonzero token
            // here means a loss and recovery since the last backend gate.
            let continuity = backend.captureContinuity, continuity == 0 else {
            lock.unlock()
            return receipt(id,view,"uncertain",1,"not_checked")
          }
          documentWindow = DocumentWindow(name:name,view:view,plan:pg,capture:latestFrame.generation,
            continuity:continuity,intent:fenceIntent)
          let promoted = latestFrame
          lock.unlock()
          // Capture callbacks normally enqueue a notice on a separate
          // queue. Publish this new generation before the raise reply so a
          // following observation cannot start on the old generation.
          // The Host ignores duplicate and out-of-order frame numbers.
          emit(["jsonrpc":"2.0","method":"driver/frame","params":["session":session,
            "generation":NSNumber(value:promoted.generation),"revision":NSNumber(value:promoted.revision)]])
        }
        if let operation = native?.tab?.address {
          lock.lock()
          defer { lock.unlock() }
          guard !stopping, !takeoverLatched, fenceOpen, generation == pg, watchingPlan == pg,
            latestView == view, editorIsland == islandRevision, fenceIntent == binding.intentRevision,
            latestFrame.generation == decisionFrame.generation, let frame = backend.captureFrame,
            native?.addressStream?.sameStream(as:frame) == true else {
            return receipt(id,view,"uncertain",1,"not_checked")
          }
          if operation.phase == .stage {
            pendingAddress = AddressStage(edit:SearchEdit(view:view,plan:pg,intent:binding.intentRevision,frame:frame),
              operation:operation,expires:ProcessInfo.processInfo.systemUptime + 30)
            return receipt(id,view,"verified",1,"address_staged")
          }
          return receipt(id,view,"verified",1,"address_loaded")
        }
        var next: SearchEdit.Next?
        if case .replace = act, !arm, native == nil || native?.kind == "result_query" || native?.kind == "home_query" {
          next = native?.kind == "home_query" ? .homeSubmit : .submit
        } else if case .click = act, native?.kind == "search_submit", native?.searchEdit?.next == .homeSubmit {
          next = .video
        }
        if let next {
          lock.lock()
          if !stopping, !takeoverLatched, fenceOpen, generation == pg, watchingPlan == pg,
            latestView == view, fenceIntent == binding.intentRevision, latestFrame.generation == decisionFrame.generation,
            let frame = backend.captureFrame {
            pendingSearch = SearchEdit(view:view,plan:pg,intent:binding.intentRevision,frame:frame,next:next,
              expires:next == .video ? ProcessInfo.processInfo.systemUptime + 30 : nil)
          }
          lock.unlock()
        }
        // A verified replacement arms exactly one Host Return into it, unless anything interrupted meanwhile.
        if arm, Self.armable(act) {
          lock.lock()
          if generation == pg, !takeoverLatched, !stopping { armedReturn = pg }
          lock.unlock()
        }
        return receipt(id, view, "verified", 1, native?.resultPosition != nil ? "playback_advanced" : "changed")
      case .some(false): return receipt(id, view, "no_visible_change", 1, "no_visible_change")
      case .none:
        if case .click = act, backend.takeMatchingTitle(id:id,view:view), gate().open {
          return receipt(id,view,"not_checked",1,"title_matched")
        }
        return receipt(id, view, "not_checked", 1, "not_checked")
      }
    } catch let e as LiveNotDelivered {
      return fail(e.code == "frame_changed" ? "stale" : "refused", e.code)
    } catch {
      // Thrown after delivery may have started: never retry.
      return receipt(id, view, "uncertain", 1, "delivery_uncertain")
    }
  }

  /// The acts whose verification can arm the Host's one Return after them (`arm`).
  static func armable(_ act: LiveAct) -> Bool {
    switch act {
    case .replace, .typeText(nil, _): return true
    case .pressKey(let keys): return !isReturn(keys)
    default: return false
    }
  }

  /// A Return combo the Host may send `into` a field: Return, optionally held with modifiers.
  static func isReturn(_ keys: String) -> Bool {
    keys.split(separator: "+", omittingEmptySubsequences: false).last == "return" && LiveKeys.isCombo(keys)
  }

  /// Only exact, known AX failures may leave the helper. Keep these distinct from pixel
  /// content_changed, which can trigger a fresh plan. Never forward arbitrary error text.
  private static func refRevalidationDetail(_ error: Error) -> String {
    switch (error as? Refusal)?.code {
    case "target_gone": return "ax_target_gone"
    case "element_changed": return "ax_element_changed"
    case "role_changed": return "ax_role_changed"
    case "disabled": return "ax_disabled"
    case "content_changed": return "ax_content_changed"
    case "moved": return "ax_moved"
    case "outside_window": return "ax_outside_window"
    case "island_area": return "ax_island_area"
    case "occluded": return "ax_occluded"
    case "protected_field": return "ax_protected_field"
    case "capture_unavailable": return "ax_capture_unavailable"
    case "unknown_ref": return "ax_unknown_ref"
    case "stale": return "ax_stale"
    default: return "revalidate_failed"
    }
  }

  /// The refusal code of a failed pixel-act revalidation, short and safe to put in a receipt.
  static func revalidateCode(_ error: Error) -> String {
    guard let refusal = error as? Refusal else { return "revalidate_failed" }
    return LiveHelperBackend.shortCode(refusal)
  }

  // MARK: driver/dial

  private func dial(_ p: [String: Any]) -> Reply {
    guard let view = Self.uint(p["view"]), let ref = p["ref"] as? String, let op = p["op"] as? String,
      ["probe", "begin", "set", "end", "revert"].contains(op) else { return .end }
    var value: Double?
    if let raw = p["value"] {
      guard let n = raw as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID(), n.doubleValue.isFinite else { return .end }
      value = n.doubleValue
    }
    lock.lock()
    // `end`/`revert` must always be allowed so a dial can be put back after a takeover.
    let closing = op == "end" || op == "revert"
    let refused = !bound || stopping || cueAction != nil || executing || ((takeoverLatched || nativeView != nil) && !closing)
    lock.unlock()
    if refused { return .fail("not_allowed") }
    do {
      let r = try backend.dial(view: view, ref: ref, op: op, value: value)
      guard r.value.isFinite, r.min.isFinite, r.max.isFinite else { return .fail("not_allowed") }
      return .ok(["value": r.value, "min": r.min, "max": r.max])
    } catch let e as Refusal { return .fail(e.code) } catch { return .fail("not_allowed") }
  }

  // MARK: driver/resolve_app

  private func resolveApp(_ p: [String: Any]) -> Reply {
    guard let name = p["name"] as? String, !name.isEmpty, name.utf8.count <= 64 else { return .end }
    lock.lock()
    let stopped = stopping
    lock.unlock()
    guard !stopped else { return .fail("not_allowed") }
    switch backend.resolveApp(name) {
    case .success(let app): return .ok(["app": LiveText.clean(app.name), "bundle_id": app.bundle])
    case .failure(let refusal): return .fail(refusal.code)
    }
  }

  // MARK: driver/page

  /// Host-only browser checks. No path, query, fragment, page text or address hash on the wire.
  private func page() -> Reply {
    lock.lock()
    let refused = !bound || stopping
    lock.unlock()
    guard !refused else { return .fail("not_allowed") }
    do {
      let page = try backend.page()
      let host = page.host.map { $0.lowercased() }.flatMap(Self.hostName)
      let revision = page.revision.flatMap { $0 > 0 && host != nil ? $0 : nil }
      return .ok(["host": host ?? NSNull(), "loaded": page.loaded.map { $0 as Any } ?? NSNull(),
        "revision": revision.map { $0 as Any } ?? NSNull()])
    } catch let e as Refusal { return .fail(e.code) } catch { return .fail("not_allowed") }
  }

  /// A plain DNS host name (letters, digits, '-' and '.', at most 253), else nil.
  static func hostName(_ s: String) -> String? {
    guard !s.isEmpty, s.utf8.count <= 253,
      s.utf8.allSatisfy({ (97...122).contains($0) || (48...57).contains($0) || $0 == 45 || $0 == 46 }) else { return nil }
    return s
  }

  // MARK: driver/desktop, idle

  /// Looking only: bound or not, and the binding, fence, latest view and takeover latch are left as they are.
  private func desktop(_ p: [String: Any]) -> Reply {
    guard p.count == 2, let image = p["image"] as? NSNumber, CFGetTypeID(image) == CFBooleanGetTypeID() else { return .end }
    lock.lock()
    let refused = stopping || executing || cueAction != nil
    lock.unlock()
    guard !refused else { return .fail("not_allowed") }
    let desktop = backend.desktop(image: image.boolValue)
    guard let data = try? JSONSerialization.data(withJSONObject: desktop), data.count < Self.maxResponseLine - 512
    else { return .fail("too_large") }
    return .ok(desktop)
  }

  /// How long the person has left the mouse and keyboard alone. Never clears the takeover latch: resuming is the
  /// Host's decision, through the fence.
  private func idle(_ p: [String: Any]) -> Reply {
    guard p.count == 1 else { return .end }
    lock.lock()
    let last = lastHumanAt, lastEscape = lastEscapeAt
    let isBound = bound
    let escaped = escapedWhileHeld
    lock.unlock()
    let since = { [config] (at: TimeInterval?) -> Int in
      at.map { Int(min(max(config.uptime() - $0, 0), 86_400) * 1000) } ?? 86_400_000
    }
    return .ok(["idle_ms": config.held() ? 0 : since(last), "front": isBound && backend.boundIsFront, "escaped": escaped,
      "escape_ms": since(lastEscape)])
  }

  // MARK: driver/navigate

  private func navigate(_ p: [String: Any]) -> Reply {
    lock.lock()
    guard let nav = navigation, nav.approved, !stopping, !takeoverLatched, !fenceOpen,
      !executing, cueAction == nil, nav.generation == generation, nav.intent == fenceIntent,
      config.uptime() < nav.expires, p["action_id"] as? String == nav.id,
      Self.uint(p["planning_generation"]) == generation, Self.uint(p["intent_revision"]) == nav.intent,
      ledger.record(nav.id)
    else { navigation = nil; lock.unlock(); return .fail("not_allowed") }
    executing = true
    lock.unlock()
    defer { lock.lock(); navigation = nil; executing = false; lock.unlock() }
    let outcome = backend.navigate(nav.request) { [self] in
      lock.lock(); defer { lock.unlock() }
      return navigation?.id == nav.id && generation == nav.generation && fenceIntent == nav.intent
        && !takeoverLatched && !stopping && !fenceOpen && config.uptime() < nav.expires
    }
    switch outcome {
    case .refused: return .fail("browser_unavailable")
    case .uncertain: return .ok(["action_id": nav.id, "uncertain": true])
    case .accepted(let frontmost):
      return .ok(["action_id": nav.id, "accepted": true, "frontmost": frontmost])
    }
  }

  // MARK: driver/cue

  /// `{browser, url}` for a website, `{app_bundle}` to bring an installed app forward, or `{app_bundle, window,
  /// pid}` to raise exactly that window of it.
  static func openRequest(_ fields: [String: Any]) -> BrowserNavigation? {
    if let bundle = fields["app_bundle"] as? String {
      guard fields["browser"] == nil, fields["url"] == nil else { return nil }
      if fields["window"] == nil, fields["pid"] == nil { return BrowserNavigation(launch: bundle) }
      guard let window = uint(fields["window"]), window >= 1, window <= UInt64(UInt32.max),
        let pid = uint(fields["pid"]), pid >= 1, pid <= UInt64(Int32.max) else { return nil }
      return BrowserNavigation(launch: bundle, window: UInt32(window), pid: Int32(pid))
    }
    guard let browser = fields["browser"] as? String, let address = fields["url"] as? String else { return nil }
    return BrowserNavigation(browser: browser, address: address)
  }

  /// Only the current listener's owner may tear it down. Hold the session lock through
  /// detachment so a delayed cleanup cannot remove the next request's listener.
  private func retireCueLocked() {
    let installed = cueAction != nil, serial = cueSerial
    cueAction = nil; cueReady = false; cueSerial += 1; releasing = false
    approvedAction = nil; approvedGeneration = nil; autopilotFence = false
    navigation = nil; browserCue = false
    if installed { cueClosedAt = config.uptime(); capture.stop(through: serial) }
  }

  private func cue(_ p: [String: Any], receivedSerial: Int) -> Reply {
    guard let id = p["action_id"] as? String, Self.isHex(id, 32) else { return .end }
    if p["shown"] as? Bool == true {
      lock.lock(); defer { lock.unlock() }
      let up = cueAction == id
      if up { cueShown = true }
      return .ok(["pending": up])
    }
    guard let pending = p["pending"] as? Bool else { return .end }
    let waits = p["await_shown"] as? Bool == true
    lock.lock()
    guard !stopping else { lock.unlock(); return .fail("not_allowed") }
    if !pending {
      if cueAction == id || approvedAction == id || navigation?.id == id { retireCueLocked() }
      lock.unlock()
      return .ok(["pending": false])
    }
    guard !takeoverLatched, cueAction == nil, navigation == nil, receivedSerial == cueSerial,
      p["planning_generation"] == nil || (generation > 0 && Self.uint(p["planning_generation"]) == generation)
    else { lock.unlock(); return .fail("not_allowed") }
    if let raw = p["navigation"] {
      guard !fenceOpen, !executing, !ledger.contains(id), let fields = raw as? [String: Any],
        let request = Self.openRequest(fields),
        Self.uint(fields["planning_generation"]) == generation, let intent = fenceIntent,
        intent > 0, Self.uint(fields["intent_revision"]) == intent
      else { lock.unlock(); return .fail("not_allowed") }
      navigation = NavigationCue(id: id, generation: generation, intent: intent,
        request: request, expires: config.uptime() + config.cueWindow)
    } else if !bound { lock.unlock(); return .fail("not_allowed") }
    // The same owner-controlled flag as driver/fence. Only the prepared
    // destination is admitted. Ordinary input stays closed.
    if navigation != nil, p["autopilot"] as? Bool == true {
      navigation?.approved = true
      approvedAction = nil; autopilotFence = false
      lock.unlock()
      return .ok(["pending": false, "prepared": true])
    }
    browserCue = navigation != nil
    cueAction = id; cueReady = false; cueShown = !waits; cueSerial += 1; releasing = false; approvedAction = nil; autopilotFence = false
    cueGeneration = generation
    let serial = cueSerial
    lock.unlock()
    let started = capture.start(serial: serial) { [weak self] key in self?.captured(key, serial: serial) ?? false }
    lock.lock()
    guard started, !ended, !stopping, !takeoverLatched, serial == cueSerial, cueAction == id,
      cueGeneration == generation else {
      // Stop can race tap creation. This ordinary request still owns actionQueue
      // so no later cue can be installing its tap here.
      if serial == cueSerial { retireCueLocked() } else { capture.stop(through: serial) }
      lock.unlock()
      return .fail(started ? "not_allowed" : "tap_unavailable")
    }
    cueReady = true
    lock.unlock()
    DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + config.cueWindow) { [weak self] in
      self?.expireCue(serial: serial)
    }
    return .ok(waits ? ["pending": true, "waits": true] : ["pending": true])
  }

  /// Independent review timeout: a cue still pending (and not mid-approval) after the window is dropped,
  /// the tap destroyed and any approval cleared, whatever the host did or did not say.
  private func expireCue(serial: Int) {
    lock.lock()
    guard !ended, cueSerial == serial, cueAction != nil, !releasing else { lock.unlock(); return }
    retireCueLocked()
    lock.unlock()
  }

  /// Runs on the tap thread: only flips state and enqueues. No AX, no IO.
  private func captured(_ key: LiveCueKey, serial: Int) -> Bool {
    lock.lock()
    // ⌘↵ that meets a question already closed, or not up yet, decides nothing but is still swallowed: the app in
    // front could take it as Send.
    guard !ended, cueSerial == serial, let action = cueAction else { lock.unlock(); return key == .approve }
    if !cueReady, key != .tapLost { retireCueLocked(); lock.unlock(); return key == .approve }
    switch key {
    case .tapLost:
      retireCueLocked()
      fenceOpen = false; takeoverLatched = true
      lock.unlock()
      backend.abortDial()
      notify("driver/takeover", ["reason": "tap_lost"])
    case .decline:
      retireCueLocked()
      lock.unlock()
      // Double Esc stays a hard end during review: the registry may end the reservation here.
      onEscape()
      notify("driver/confirmed", ["action_id": action, "approved": false])
    case .approve:
      // Too early to be an answer to this question. It is swallowed, and the question stays.
      guard cueShown, !releasing, cueClosedAt.map({ config.uptime() - $0 >= config.questionGap }) ?? true
      else { lock.unlock(); return true }
      releasing = true
      lock.unlock()
      notifyQueue.async { [self] in finishApproval(action: action, serial: serial) }
    }
    return true
  }

  /// §3.3: send `approved:true` only after ⌘ and Return are both up (≤ 2 s), else `approved:false`.
  private func finishApproval(action: String, serial: Int) {
    let deadline = config.uptime() + config.releaseTimeout
    var released = config.keysUp()
    while !released, config.uptime() < deadline { config.sleep(config.releasePoll); released = config.keysUp() }
    lock.lock()
    guard !ended, cueSerial == serial, cueAction == action else { lock.unlock(); return }
    let approved = released && !takeoverLatched && (!browserCue || navigation?.id == action)
    cueAction = nil; cueReady = false; cueSerial += 1; releasing = false; cueClosedAt = config.uptime()
    // The only place an approval is minted: the helper's own key capture, after both keys are up.
    if browserCue {
      if approved { navigation?.approved = true } else { navigation = nil }
    } else {
      // Approved only for the generation the cue was raised in, and only while that generation is current.
      let current = approved && cueGeneration == generation
      approvedAction = current ? action : nil
      approvedGeneration = current ? cueGeneration : nil
    }
    capture.stop(through: serial)
    lock.unlock()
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
    // Before every guard: `driver/idle` counts each physical event, whatever the session is doing.
    lastHumanAt = config.uptime()
    if e.kind == .key, e.keyCode == 53, !e.isKeyUp { lastEscapeAt = lastHumanAt }
    // Escape while a task is held closes no fence, but it means "don't go on by yourself": `driver/idle` says so.
    if takeoverLatched, e.kind == .key, e.keyCode == 53, !e.isKeyUp { escapedWhileHeld = true }
    // An approved action not yet spent is live: real input between ⌘↵ and the act takes over and voids it
    // (primitive review of c83f2a78: a click, key or wheel there let the approved act deliver).
    let active = fenceOpen || executing || cueAction != nil || navigation != nil || approvedAction != nil || watchingPlan != nil
    // Between a verified edit and the Host's Return, or between ⌘↵ and the act it approved, no fence is open, but
    // real input still ends the goal. Letting go of ⌘↵ (⌘ alone, Return's key-up) is not input.
    let armedOnly = !(fenceOpen || executing || cueAction != nil || navigation != nil)
      && (armedReturn != nil || approvedAction != nil)
    guard !ended, active || armedOnly else { lock.unlock(); return }
    if e.kind != .key, e.kind != .flags, islandRects.contains(where: { $0.contains(e.location) }) { lock.unlock(); return }
    let letGo = releasing || armedOnly || approvedAction != nil
    guard let reason = Self.takeoverReason(e, releasing: letGo, cuePending: cueAction != nil || letGo)
    else { lock.unlock(); return }
    armedReturn = nil
    if let plan = watchingPlan {
      interruptedPlan = plan
      watchingPlan = nil
      observedFrame = nil
    }
    retireCueLocked()
    fenceOpen = false; takeoverLatched = true
    escapedWhileHeld = reason == "escape"
    lock.unlock()
    backend.abortDial()
    notify("driver/takeover", ["reason": reason])
  }
}
#endif
