import Foundation

/// Dial position carried by an adjustable shelf span (C3 `adjust`). Never shown
/// as a number: the view only uses it to place the word within its range.
struct DialState: Equatable, Sendable {
    let ref: String
    let view: UInt64
    let value: Double
    let min: Double
    let max: Double
}

/// Why a confirm cue went away (C3 `confirm_cleared.outcome`).
enum ConfirmOutcome: String, Sendable {
    case approved, declined, expired, invalidated
}

enum DriverPhase: String, Sendable {
    case listening, thinking, acting, held, ready, paused
}

enum EndReason: String, Sendable {
    case stop, revoked, timeout, error, finished
}

enum TakeoverReason: String, Sendable {
    case pointer, keyboard, escape, tapLost = "tap_lost", locked
}

/// Async host → app events (C3). Decoded strictly; see `RuntimeEvent.decode`.
enum RuntimeEvent: Equatable, Sendable {
    case phase(DriverPhase)
    case shelf(ShelfMessage)
    case confirm(actionID: String, message: ShelfMessage)
    case confirmCleared(actionID: String, outcome: ConfirmOutcome)
    case takeover(TakeoverReason)
    case ended(EndReason)
}

/// What one decoded line turned out to be. Events never carry `seq`/`state`.
enum RuntimeLine: Equatable, Sendable {
    case event(RuntimeEvent)
    /// A well-formed event name we do not know, or a known one with bad fields.
    /// Ignored and counted by the caller; never a crash and never partial.
    case ignoredEvent
    /// Not an event: a reply to a numbered command.
    case reply
}

extension RuntimeEvent {
    static let maxLine = 16 * 1024

    /// Whether a line is an event (has `event`, no `seq`, no `state`).
    static func classify(_ line: Data) -> RuntimeLine {
        guard line.count <= maxLine,
              let object = (try? JSONSerialization.jsonObject(with: line)) as? [String: Any]
        else { return .reply }
        guard object["event"] != nil, object["seq"] == nil, object["state"] == nil else { return .reply }
        guard let event = decode(object) else { return .ignoredEvent }
        return .event(event)
    }

    private static func isActionID(_ value: Any?) -> String? {
        guard let id = value as? String, id.utf8.count == 32,
              id.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else { return nil }
        return id
    }

    /// Strict: exact key sets, typed values, valid copy. nil ⇒ ignore.
    static func decode(_ object: [String: Any]) -> RuntimeEvent? {
        guard let name = object["event"] as? String else { return nil }
        if let version = object["version"] { guard (version as? Int) == 1 else { return nil } }
        let keys = Set(object.keys).subtracting(["version"])
        switch name {
        case "phase":
            guard keys == ["event", "phase"], let raw = object["phase"] as? String,
                  let phase = DriverPhase(rawValue: raw) else { return nil }
            return .phase(phase)
        case "progress":
            let id = isActionID(object["panel_id"])
            guard keys == (id == nil ? ["event", "message"] : ["event", "message", "panel_id"]),
                  let raw = shelfMessage(object["message"]),
                  let progress = ShelfMessage(actionProgress: raw, panelID: id) else { return nil }
            return .shelf(progress)
        case "shelf":
            guard keys == ["event", "message"], let message = shelfMessage(object["message"]),
                  message.kind != .confirm else { return nil }
            return .shelf(message)
        case "confirm":
            guard keys == ["event", "action_id", "message"], let id = isActionID(object["action_id"]),
                  let message = shelfMessage(object["message"]), message.kind == .confirm else { return nil }
            return .confirm(actionID: id, message: message)
        case "confirm_cleared":
            guard keys == ["event", "action_id", "outcome"], let id = isActionID(object["action_id"]),
                  let raw = object["outcome"] as? String, let outcome = ConfirmOutcome(rawValue: raw)
            else { return nil }
            return .confirmCleared(actionID: id, outcome: outcome)
        case "takeover":
            guard keys == ["event", "reason"], let raw = object["reason"] as? String,
                  let reason = TakeoverReason(rawValue: raw) else { return nil }
            return .takeover(reason)
        case "ended":
            guard keys == ["event", "reason"], let raw = object["reason"] as? String,
                  let reason = EndReason(rawValue: raw) else { return nil }
            return .ended(reason)
        default:
            return nil
        }
    }

    private static func shelfMessage(_ value: Any?) -> ShelfMessage? {
        guard let object = value as? [String: Any],
              let data = try? JSONSerialization.data(withJSONObject: object),
              let message = try? JSONDecoder().decode(ShelfMessage.self, from: data),
              message.isValid, !message.hasCodeyText else { return nil }
        return message
    }
}

// MARK: ShelfMessage wire form (C3 "ShelfMessage JSON")

private struct AnyKey: CodingKey {
    let stringValue: String
    var intValue: Int? { nil }
    init?(stringValue: String) { self.stringValue = stringValue }
    init?(intValue: Int) { nil }
}

private extension Decoder {
    /// Reject any key outside `allowed`: the wire contract has no extras.
    func strictContainer(allowed: Set<String>) throws -> KeyedDecodingContainer<AnyKey> {
        let container = try self.container(keyedBy: AnyKey.self)
        guard Set(container.allKeys.map(\.stringValue)).isSubset(of: allowed) else {
            throw DecodingError.dataCorrupted(.init(codingPath: codingPath, debugDescription: "unknown key"))
        }
        return container
    }
}

extension ShelfMessage: Codable {
    private struct WireSpan: Decodable {
        let text: String
        let adjust: DialState?
        init(from decoder: Decoder) throws {
            let c = try decoder.strictContainer(allowed: ["text", "adjust"])
            text = try c.decode(String.self, forKey: AnyKey(stringValue: "text")!)
            adjust = try c.decodeIfPresent(DialWire.self, forKey: AnyKey(stringValue: "adjust")!)?.state
        }
    }

    private struct DialWire: Decodable {
        let state: DialState
        init(from decoder: Decoder) throws {
            let c = try decoder.strictContainer(allowed: ["ref", "view", "value", "min", "max"])
            func key(_ name: String) -> AnyKey { AnyKey(stringValue: name)! }
            let ref = try c.decode(String.self, forKey: key("ref"))
            let view = try c.decode(UInt64.self, forKey: key("view"))
            let value = try c.decode(Double.self, forKey: key("value"))
            let lower = try c.decode(Double.self, forKey: key("min"))
            let upper = try c.decode(Double.self, forKey: key("max"))
            let refOK = ref.wholeMatch(of: /e[1-9][0-9]{0,3}/) != nil
            guard refOK, view >= 1, value.isFinite, lower.isFinite, upper.isFinite,
                  lower < upper, (lower...upper).contains(value) else {
                throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "bad dial"))
            }
            state = DialState(ref: ref, view: view, value: value, min: lower, max: upper)
        }
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.strictContainer(allowed: ["kind", "spans", "cue"])
        func key(_ name: String) -> AnyKey { AnyKey(stringValue: name)! }
        guard let kind = ShelfKind(rawValue: try c.decode(String.self, forKey: key("kind"))) else {
            throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "kind"))
        }
        let wire = try c.decode([WireSpan].self, forKey: key("spans"))
        let cue = try c.decodeIfPresent(String.self, forKey: key("cue"))
        var spans: [ShelfSpan] = []
        var dials: [String: DialState] = [:]
        for span in wire {
            if let dial = span.adjust {
                let id = "\(dial.view):\(dial.ref)"
                spans.append(.adjustable(id: id, text: span.text))
                dials[id] = dial
            } else {
                spans.append(.text(span.text))
            }
        }
        self.init(kind, spans, cue: cue, dials: dials)
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: AnyKey.self)
        try c.encode(kind.rawValue, forKey: AnyKey(stringValue: "kind")!)
        try c.encode(cue, forKey: AnyKey(stringValue: "cue")!)
        var list = c.nestedUnkeyedContainer(forKey: AnyKey(stringValue: "spans")!)
        for span in spans {
            var item = list.nestedContainer(keyedBy: AnyKey.self)
            try item.encode(span.words, forKey: AnyKey(stringValue: "text")!)
            if case .adjustable(let id, _) = span, let dial = dials[id] {
                var a = item.nestedContainer(keyedBy: AnyKey.self, forKey: AnyKey(stringValue: "adjust")!)
                try a.encode(dial.ref, forKey: AnyKey(stringValue: "ref")!)
                try a.encode(dial.view, forKey: AnyKey(stringValue: "view")!)
                try a.encode(dial.value, forKey: AnyKey(stringValue: "value")!)
                try a.encode(dial.min, forKey: AnyKey(stringValue: "min")!)
                try a.encode(dial.max, forKey: AnyKey(stringValue: "max")!)
            }
        }
    }
}

/// Counts events we could not use. Debug output is counts only (spec rule 6).
final class EventTally: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    var ignored: Int { lock.withLock { count } }
    func ignore() { lock.withLock { count += 1 } }
}

/// Voice route choice carried by `consent.voice` and the menu.
enum VoiceMode: String, Sendable, CaseIterable {
    case off, local, cloud, live
}

/// Island frame (AppKit, bottom-left origin) → global top-left points for the
/// helper's takeover exemption. Rounded outward so edge pixels stay exempt.
enum IslandRects {
    static func global(frame: CGRect, primaryScreenHeight: CGFloat) -> [Int] {
        let x = Int(frame.minX.rounded(.down))
        let y = Int((primaryScreenHeight - frame.maxY).rounded(.down))
        let w = Int(frame.maxX.rounded(.up)) - x
        let h = Int((primaryScreenHeight - frame.minY).rounded(.up)) - y
        return [x, y, max(w, 1), max(h, 1)]
    }
}
