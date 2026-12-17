import Foundation

/// Finds the spoken hard-stop words in a transcript. Pure.
///
/// Matches the whole words stop / abort / cancel, case-insensitive, with
/// punctuation stripped. Words inside a closed pair of quotes ("stop", “stop”)
/// are ignored because the person is quoting, not commanding. Everything else
/// counts, deliberately including "don't stop", "non-stop" and "stop motion":
/// a false stop costs one repeated sentence, a missed stop costs control.
struct StopSpotter {
    static let words: Set<String> = ["stop", "abort", "cancel"]

    private var firedForUtterance: Set<UInt64> = []

    init() {}

    static func containsStop(_ text: String) -> Bool {
        let unquoted = strippingClosedQuotes(text)
        let tokens = unquoted.lowercased().split(whereSeparator: { !$0.isLetter })
        return tokens.contains { words.contains(String($0)) }
    }

    /// Checks one transcript; returns `.hardStop` at most once per utterance so
    /// a stream of partials cannot spam the controller. Transcripts from any
    /// epoch other than `currentEpoch` are ignored.
    mutating func ingest(_ text: String, epoch: UInt64, utterance: UInt64,
                         currentEpoch: UInt64) -> VoiceEvent? {
        guard epoch == currentEpoch, Self.containsStop(text) else { return nil }
        guard firedForUtterance.insert(utterance).inserted else { return nil }
        return .hardStop(epoch: epoch)
    }

    mutating func resetUtterances() { firedForUtterance.removeAll() }

    /// Removes text between a matching pair of quotes. An opening quote with no
    /// closer is left alone, so the words after it still count.
    static func strippingClosedQuotes(_ text: String) -> String {
        var result = ""
        var chars = Array(text)[...]
        while let c = chars.first {
            let closer: Character?
            switch c {
            case "\u{201C}": closer = "\u{201D}"
            case "\"": closer = "\""
            default: closer = nil
            }
            if let closer, let end = chars.dropFirst().firstIndex(of: closer) {
                result.append(" ")
                chars = chars[(end + 1)...]
            } else {
                result.append(c)
                chars = chars.dropFirst()
            }
        }
        return result
    }
}
