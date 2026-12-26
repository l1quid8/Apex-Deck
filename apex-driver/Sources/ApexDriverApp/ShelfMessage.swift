import Foundation

/// What the shelf is for. Exactly one reason at a time.
enum ShelfKind: String, CaseIterable, Sendable {
    case status, steer, warn, confirm, text
}

/// A span of the shelf sentence. PR 1 draws `adjustable` like any other text;
/// the slot exists so Phase 4 can make those words draggable.
enum ShelfSpan: Equatable, Sendable {
    case text(String)
    case adjustable(id: String, text: String)

    var words: String {
        switch self {
        case .text(let value), .adjustable(_, let value): return value
        }
    }
}

/// One shelf message, kept structured rather than pre-rendered.
struct ShelfMessage: Equatable, Sendable {
    enum Progress: String, Sendable { case thinking = "Thinking", working = "Working" }
    // Only locally rendered phase changes may use the compact display.
    // Host messages always retain their complete shelf, even with identical text.
    private(set) var progress: Progress?
    private(set) var panelID: String?

    init(progress: Progress) {
        self.init(.status, progress == .thinking ? "Thinking…" : "Working on it…")
        self.progress = progress
    }

    init?(actionProgress: ShelfMessage, panelID: String? = nil) {
        guard actionProgress.kind == .status, actionProgress.cue == nil, actionProgress.dials.isEmpty,
              actionProgress.spans.count == 1, case .text = actionProgress.spans[0] else { return nil }
        self = actionProgress
        progress = .working
        self.panelID = panelID
    }

    static let confirmCue = "⌘↵ · Esc"
    static let maxWords = 160
    /// A step to approve is shown whole or not at all, so the shelf grows for it. A typed instruction can't be longer.
    static let maxConfirm = 1200
    static let escCue = "Esc"
    /// In place of a step that can't be shown whole. It can't be approved, because what it does was never seen.
    static let tooLong = ShelfMessage(.confirm, "This is too long to show here. Press Esc to skip it.", cue: escCue)
    var approvable: Bool { kind == .confirm && cue == Self.confirmCue }
    static let maxSpans = 12

    let kind: ShelfKind
    let spans: [ShelfSpan]
    let cue: String?
    /// Dial positions for `adjustable` spans, keyed by span id (`<view>:<ref>`).
    /// Spans without an entry stay plain text.
    let dials: [String: DialState]

    init(_ kind: ShelfKind, _ spans: [ShelfSpan], cue: String? = nil, dials: [String: DialState] = [:]) {
        self.kind = kind
        self.spans = spans
        self.cue = cue
        self.dials = dials
    }

    init(_ kind: ShelfKind, _ words: String, cue: String? = nil) {
        self.init(kind, [.text(words)], cue: cue)
    }

    /// `⌘↵ approves once, Esc declines`. Only a confirm message carries a cue.
    static func confirm(_ words: String) -> ShelfMessage {
        ShelfMessage(.confirm, words, cue: confirmCue)
    }

    var words: String { spans.map(\.words).joined() }

    /// Used as the accessible label, so it reads as one sentence.
    var spoken: String { cue.map { "\(words). \($0)" } ?? words }

    /// A message is drawn only when it is worth a row.
    var isValid: Bool {
        let words = words.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !words.isEmpty, words.count <= (kind == .confirm ? Self.maxConfirm : Self.maxWords),
              spans.count <= Self.maxSpans else { return false }
        if kind == .confirm { return cue == Self.confirmCue || self == Self.tooLong }
        return cue == nil
    }

    /// What the shelf shows of this, or nil to refuse it. Something to answer or an ending to know about is never dropped
    /// for how it reads or how long it is: the helper may already be listening for the ⌘↵ of a step nobody saw.
    var shown: ShelfMessage? {
        switch kind {
        case .confirm:
            guard cue != nil else { return nil }
            let message = isValid ? self : ShelfMessage(kind, words.trimmingCharacters(in: .whitespacesAndNewlines), cue: cue)
            if message.isValid { return message }
            return cue == Self.confirmCue && message.words.count > Self.maxConfirm ? Self.tooLong : nil
        case .steer, .warn:
            let message = isValid ? self : ShelfMessage(kind, Self.shortened(words), cue: cue)
            return message.isValid ? message : nil
        case .status, .text: return isValid && !hasCodeyText ? self : nil
        }
    }

    /// Cut between words. A word as long as a line is cut itself: "Open…" would hide what is asked.
    private static func shortened(_ words: String) -> String {
        let words = words.trimmingCharacters(in: .whitespacesAndNewlines)
        guard words.count > maxWords else { return words }
        let head = words.prefix(maxWords - 1)
        let end = words[head.endIndex].isWhitespace ? head.endIndex
            : head.suffix(40).lastIndex(where: \.isWhitespace) ?? head.endIndex
        return "\(head[..<end])…"
    }

    /// Plain sentences only: no pixel values, coordinates or raw identifiers.
    var hasCodeyText: Bool {
        let text = words
        if text.contains(/\d\s?(?:px|pt)\b/) { return true }
        if text.contains(/\d+\s?[×x]\s?\d+/) { return true }
        if text.contains(/\b\d{1,3}\s*,\s*\d{1,3}\b/) { return true }
        // `X 128`, `Y 74`, `x=0`.
        if text.contains(/\b[XY]\s?\d/) || text.contains(/\b[xy]\s*=/) { return true }
        if text.contains(/#[0-9A-Fa-f]{3,8}\b/) { return true }
        if text.contains(/\b\d+(?:\.\d+)?\s?(?:%|deg\b)/) { return true }
        // A bare decimal is a readout too; whole numbers usually are not.
        if text.contains(/\b\d+\.\d+\b/) { return true }
        // A 64-character session id, or any 8+ run of hex with no spaces.
        if text.contains(/\b[0-9a-f]{8,}\b/) { return true }
        return false
    }
}
