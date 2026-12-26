import Foundation

// Pure admission policy for one Live proposal (swarm spec §3.3 driver/act, §2 invariants).
// Fails closed: anything unexpected is a refusal with zero effects. Nothing here touches the OS.

public enum LiveLevel: String, Equatable { case preview, supervised }

/// What the helper currently believes. The host's binding must match all of it.
public struct LiveHelperState: Equatable {
  public var session: String
  public var generation: UInt64
  public var intent: UInt64
  public var latestView: UInt64
  public var fenceOpen: Bool
  public var takeover: Bool
  public init(session: String, generation: UInt64, intent: UInt64, latestView: UInt64, fenceOpen: Bool, takeover: Bool) {
    self.session = session; self.generation = generation; self.intent = intent
    self.latestView = latestView; self.fenceOpen = fenceOpen; self.takeover = takeover
  }
}

public enum LiveEffect: Equatable {
  /// An operation separately bound by a refreshed local document view.
  /// This is never decoded as a model proposal.
  case document
  /// A separately bound native tab, never a model-proposed selector.
  case tab
  /// A local file list action. The model cannot provide a path or choose a row.
  case item
  /// A move onto a proven player control. No button event.
  case reveal(ref: String)
  case click(ref: String)
  /// A pixel of the screenshot the model was shown (image space).
  case clickAt([Int])
  case openItem(ref: String)
  case scroll(ref: String, direction: String, steps: Int)
  case scrollAt([Int], direction: String, steps: Int)
  /// `text` is the real value the host resolved from the handle; it has passed the field rules.
  case replaceField(ref: String, text: String)
  /// `text` is the real value the host resolved; it may hold newlines and tabs (`typeTextOK`).
  case typeText(ref: String?, text: String)
  /// Clicks the pixel first; the click must land in an editable field of the bound window.
  case typeTextAt([Int], text: String)
  /// `keys` is a wire combo such as `cmd+t`, already validated by the decoder.
  case pressKey(keys: String)
}

public enum LiveDecision: Equatable {
  case allow(LiveEffect)
  /// point / inspect / wait / ask / finish / stop: the helper posts nothing.
  case noEffect
  case refuse(String)
}

/// One-shot action IDs (M06): an ID that was ever admitted can never be admitted again.
/// Bounded to the most recent `capacity` IDs per session.
public final class LiveActionLedger: @unchecked Sendable {
  public static let capacity = 256
  private let lock = NSLock()
  private var order: [String] = []
  private var set = Set<String>()
  public init() {}

  public func contains(_ id: String) -> Bool { lock.lock(); defer { lock.unlock() }; return set.contains(id) }

  /// Returns false when the ID was already used.
  @discardableResult public func record(_ id: String) -> Bool {
    lock.lock(); defer { lock.unlock() }
    guard set.insert(id).inserted else { return false }
    order.append(id)
    if order.count > Self.capacity { set.remove(order.removeFirst()) }
    return true
  }
}

public enum LivePolicy {
  public static let maxUTF16Units = 512   // same as SpikeApp `ApexDriver.maxUTF16Units`

  /// Same rules as `ApexDriver.init`, kept here so SpikeCore can check before the app does.
  public static func fieldValueOK(_ text: String) -> Bool {
    !text.isEmpty && text.utf16.count <= maxUTF16Units
      && text.allSatisfy({ $0.utf16.count <= 16 }) && Policy.text(text)
      && text.rangeOfCharacter(from: .newlines.union(CharacterSet(charactersIn: "\t"))) == nil
  }

  /// Longest `type_text` literal, in UTF-16 units.
  public static let maxTypeTextUnits = 4000

  /// Rules for `type_text`: literal text only. No control character at all, `\n` and `\t` included: typing them posts
  /// Return and Tab keys, which one approved text step must never hide (primitive review of c83f2a78). A Return or
  /// Tab is its own `press_key` step. Refused whole, before the first character goes.
  /// The one exception is a line break by itself where the cursor is (`newLine`), which no key is ever pressed for.
  public static func typeTextOK(_ text: String) -> Bool {
    !text.isEmpty && text.utf16.count <= maxTypeTextUnits && Policy.text(text)
      && !text.unicodeScalars.contains { CharacterSet.controlCharacters.contains($0) || $0.value == 0x2028 || $0.value == 0x2029
        || $0.value == 0x85 }
  }

  /// Put into a box that holds lines of text as text, never as a Return, so it can send nothing.
  public static let newLine = "\n"

  private static func invalidBinding(_ binding: LiveBinding, state: LiveHelperState, view: UInt64) -> LiveDecision? {
    guard case .driverSession(let session) = binding.owner else { return .refuse("wrong_owner") }
    guard LiveBinding.isLowerHex(session, count: 64), LiveBinding.isLowerHex(binding.actionID, count: 32) else {
      return .refuse("bad_binding")
    }
    guard session == state.session else { return .refuse("wrong_session") }
    // Everything below is a stale binding: zero effects, the host re-observes.
    guard binding.planningGeneration == state.generation, binding.intentRevision == state.intent,
      binding.view == state.latestView, view == binding.view, binding.view >= 1 else {
      return .refuse("stale")
    }
    return nil
  }

  public static func checkDocument(level: LiveLevel, binding: LiveBinding, state: LiveHelperState,
    view: UInt64, ledger: LiveActionLedger) -> LiveDecision {
    if let error = invalidBinding(binding,state:state,view:view) { return error }
    return checked(.document,level:level,binding:binding,state:state,ledger:ledger)
  }

  public static func checkItem(level: LiveLevel, binding: LiveBinding, state: LiveHelperState,
    view: UInt64, ledger: LiveActionLedger) -> LiveDecision {
    if let error = invalidBinding(binding,state:state,view:view) { return error }
    return checked(.item,level:level,binding:binding,state:state,ledger:ledger)
  }

  public static func checkTab(level: LiveLevel, binding: LiveBinding, state: LiveHelperState,
    view: UInt64, ledger: LiveActionLedger) -> LiveDecision {
    if let error = invalidBinding(binding,state:state,view:view) { return error }
    return checked(.tab,level:level,binding:binding,state:state,ledger:ledger)
  }

  public static func checkReveal(level: LiveLevel, binding: LiveBinding, state: LiveHelperState,
    view: UInt64, ref: String, ledger: LiveActionLedger) -> LiveDecision {
    if let error = invalidBinding(binding,state:state,view:view) { return error }
    guard LiveProposal.isRef(ref) else { return .refuse("bad_proposal") }
    return checked(.reveal(ref:ref),level:level,binding:binding,state:state,ledger:ledger)
  }

  /// Decide without recording anything.
  public static func check(level: LiveLevel, binding: LiveBinding, state: LiveHelperState,
    proposal: LiveProposal, value: String? = nil, ledger: LiveActionLedger) -> LiveDecision {
    if let error = invalidBinding(binding,state:state,view:proposal.view) { return error }
    let effect: LiveEffect
    switch proposal.verb {
    case .inspect, .point, .wait, .ask, .finish, .stop:
      return value == nil ? .noEffect : .refuse("unexpected_value")
    case .click(let ref):
      guard value == nil else { return .refuse("unexpected_value") }
      effect = .click(ref: ref)
    case .clickAt(let at):
      guard value == nil else { return .refuse("unexpected_value") }
      effect = .clickAt(at)
    case .openItem(let ref):
      guard value == nil else { return .refuse("unexpected_value") }
      effect = .openItem(ref: ref)
    case .scroll(let ref, let direction, let steps):
      guard value == nil else { return .refuse("unexpected_value") }
      effect = .scroll(ref: ref, direction: direction, steps: steps)
    case .scrollAt(let at, let direction, let steps):
      guard value == nil else { return .refuse("unexpected_value") }
      effect = .scrollAt(at, direction: direction, steps: steps)
    case .replaceField(let ref, _):
      guard let value else { return .refuse("needs_value") }
      guard fieldValueOK(value) else { return .refuse("invalid_value") }
      effect = .replaceField(ref: ref, text: value)
    case .typeText(let ref, _):
      guard let value else { return .refuse("needs_value") }
      guard typeTextOK(value) || ref == nil && value == newLine else { return .refuse("invalid_value") }
      effect = .typeText(ref: ref, text: value)
    case .typeTextAt(let at, _):
      guard let value else { return .refuse("needs_value") }
      guard typeTextOK(value) else { return .refuse("invalid_value") }
      effect = .typeTextAt(at, text: value)
    case .pressKey(let keys):
      guard value == nil else { return .refuse("unexpected_value") }
      effect = .pressKey(keys: keys)
    }
    return checked(effect,level:level,binding:binding,state:state,ledger:ledger)
  }

  private static func checked(_ effect: LiveEffect, level: LiveLevel, binding: LiveBinding,
    state: LiveHelperState, ledger: LiveActionLedger) -> LiveDecision {
    guard level == .supervised else { return .refuse("not_supervised") }
    guard !state.takeover else { return .refuse("takeover") }
    guard state.fenceOpen else { return .refuse("fence_closed") }
    guard !ledger.contains(binding.actionID) else { return .refuse("replayed") }
    return .allow(effect)
  }

  /// `check`, then burn the action ID on allow so even a failed dispatch can never be retried.
  public static func admit(level: LiveLevel, binding: LiveBinding, state: LiveHelperState,
    proposal: LiveProposal, value: String? = nil, ledger: LiveActionLedger) -> LiveDecision {
    let decision = check(level: level, binding: binding, state: state, proposal: proposal, value: value, ledger: ledger)
    if case .allow = decision, !ledger.record(binding.actionID) { return .refuse("replayed") }
    return decision
  }
}
