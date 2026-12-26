import Foundation
import Testing
@testable import ApexDriverApp

/// Every sentence the shell can put in the shelf, checked for pixel values,
/// coordinates and raw identifiers. This is the copy lint from the spec.
struct ShelfCopyTests {
    private func live() -> IslandModel {
        var model = IslandModel()
        _ = model.reveal()
        _ = model.reserved()
        _ = model.consentGiven()
        model.consentAccepted()
        return model
    }

    private func states() -> [IslandModel] {
        var all: [IslandModel] = [IslandModel()]
        var revealed = IslandModel()
        _ = revealed.reveal()
        all.append(revealed)
        var reserved = revealed
        _ = reserved.reserved()
        all.append(reserved)
        var ready = live()
        all.append(ready)
        ready.acknowledged(.mute)
        all.append(ready)
        ready.acknowledged(.pause)
        all.append(ready)
        var typing = live()
        _ = typing.openText()
        all.append(typing)
        typing.updateDraft("a little higher")
        all.append(typing)
        var review = live()
        _ = review.review(.confirm("Click Export CSV in Safari"))
        all.append(review)
        var steer = live()
        steer.showSteer("Actually, put it on the right")
        all.append(steer)
        var warned = live()
        warned.showWarning("Target window moved · holding next step")
        all.append(warned)
        var details = live()
        details.setTarget("Safari")
        details.showDetails([.text("Safari · Speech stays on this Mac · Listening")])
        all.append(details)
        var lost = live()
        _ = lost.lost(IslandModel.recovery)
        all.append(lost)
        var notice = IslandModel()
        notice.showNotice("⌥Space is already in use")
        all.append(notice)
        return all
    }

    @Test func noStateIsCodey() {
        for model in states() {
            if let shelf = model.shelf {
                #expect(!shelf.hasCodeyText, "codey shelf: \(shelf.words)")
                #expect(shelf.isValid, "invalid shelf: \(shelf.words)")
            }
        }
    }

    @Test func onlyConfirmsCarryACue() {
        for model in states() {
            guard let shelf = model.shelf else { continue }
            #expect((shelf.kind == .confirm) == (shelf.cue != nil))
        }
    }

    @Test(arguments: [
        "Y 175 px",
        "Size 1280 × 720",
        "1280x720",
        "Clicked at 480, 312",
        "Moved to X 128",
        "Fill #ffcc00",
        "Muted for 12% of the time",
        "Session a1b2c3d4e5f6a7b8",
        "Moved it to 0.4 opacity"
    ])
    func codeyExamplesAreCaught(_ words: String) {
        #expect(ShelfMessage(.status, words).hasCodeyText)
    }

    @Test(arguments: [
        "Listening",
        "Mic muted · Use Stop or Esc",
        "Moved the title a little higher",
        "Paused",
        "Type a correction",
        "Speech stays on this Mac",
        "Approved once",
        "Preview only. The microphone is off.",
        "Ready to preview. Waiting for consent.",
        "Looking for the Mac runtime…",
        "Open at Login and ⌥Space are on.",
        "ApexDriver will open at login.",
        "ApexDriver won’t open at login.",
        "Approve ApexDriver in Login Items settings.",
        "Couldn’t turn on Open at Login. Reinstall ApexDriver.",
        "Couldn’t turn off Open at Login.",
        "Install ApexDriver in Applications to open at login."
    ])
    func plainSentencesPass(_ words: String) {
        #expect(!ShelfMessage(.status, words).hasCodeyText)
    }

    @Test func validityRules() {
        #expect(!ShelfMessage(.status, "   ").isValid)
        #expect(!ShelfMessage(.status, String(repeating: "a", count: 200)).isValid)
        #expect(!ShelfMessage(.confirm, "Click Export").isValid)
        #expect(ShelfMessage.confirm("Click Export").isValid)
        let spans = (0..<13).map { ShelfSpan.text("\($0)") }
        #expect(!ShelfMessage(.status, spans).isValid)
        #expect(ShelfMessage(.status, "Listening").spoken == "Listening")
        #expect(ShelfMessage.confirm("Click Export").spoken.hasSuffix(ShelfMessage.confirmCue))
    }

    private static let mustBeSeen: [(ShelfKind, String?)] = [(.confirm, ShelfMessage.confirmCue), (.steer, nil), (.warn, nil)]

    @Test func whatMustBeSeenIsCutBetweenWordsToFit() throws {
        let limit = ShelfMessage.maxWords
        for (kind, cue) in Self.mustBeSeen where kind != .confirm {
            func shown(_ words: String) throws -> String {
                let message = try #require(ShelfMessage(kind, words, cue: cue).shown)
                #expect(message.isValid && message.kind == kind && message.cue == cue && message.shown == message)
                return message.words
            }
            let words = String(repeating: "four ", count: 80)
            #expect(try shown(String(words.prefix(limit - 1)) + "?") == String(words.prefix(limit - 1)) + "?", "it fits")
            #expect(try shown(words) == String(repeating: "four ", count: 31) + "four…")
            #expect(try shown("a " + words) == "a " + String(repeating: "four ", count: 30) + "four…", "never inside a word")
            // One long address has no place to cut: what is asked must still show.
            #expect(try shown("Open " + String(repeating: "x", count: 400)) == "Open " + String(repeating: "x", count: limit - 6) + "…")
            #expect(try shown(String(repeating: "字", count: 400)).count == limit)
            // Too many pieces for one row are one sentence.
            let pieces = ShelfMessage(kind, (0..<13).map { ShelfSpan.text("\($0) ") }, cue: cue)
            #expect(pieces.shown?.words == "0 1 2 3 4 5 6 7 8 9 10 11 12")
        }
    }

    /// Approving covers all of it, so all of it shows, or none of it can be approved.
    @Test func aStepToApproveIsNeverShortened() throws {
        let long = "Replace “" + String(repeating: "four ", count: 40) + "” with “five” in “Plan”?"
        #expect(long.count > ShelfMessage.maxWords)
        let shown = try #require(ShelfMessage.confirm(long).shown)
        #expect(shown.words == long && shown.approvable && shown.isValid)
        let pieces = ShelfMessage(.confirm, (0..<13).map { ShelfSpan.text("\($0) ") }, cue: ShelfMessage.confirmCue)
        #expect(pieces.shown?.words == "0 1 2 3 4 5 6 7 8 9 10 11 12" && pieces.shown?.approvable == true)
        let tooLong = try #require(ShelfMessage.confirm(String(repeating: "x", count: ShelfMessage.maxConfirm + 1)).shown)
        #expect(tooLong == .tooLong && !tooLong.approvable && tooLong.isValid && tooLong.shown == tooLong)
        #expect(!tooLong.spoken.contains("⌘"))
        #expect(!ShelfMessage(.confirm, "Send it?", cue: ShelfMessage.escCue).isValid, "only for that sentence")
    }

    @Test func aMalformedMessageIsRefusedHoweverMuchItMatters() {
        for words in ["Click Export?", String(repeating: "four ", count: 80)] {
            #expect(ShelfMessage(.confirm, words).shown == nil, "no cue")
            #expect(ShelfMessage(.steer, words, cue: ShelfMessage.confirmCue).shown == nil)
            #expect(ShelfMessage(.warn, words, cue: ShelfMessage.confirmCue).shown == nil)
        }
        for (kind, cue) in Self.mustBeSeen {
            for blank in ["", "  \n", String(repeating: " ", count: 400)] { #expect(ShelfMessage(kind, blank, cue: cue).shown == nil) }
        }
        for kind in [ShelfKind.status, .text] {
            #expect(ShelfMessage(kind, String(repeating: "four ", count: 80)).shown == nil)
            #expect(ShelfMessage(kind, "Moved it to 0.4 opacity").shown == nil)
            #expect(ShelfMessage(kind, "Listening").shown == ShelfMessage(kind, "Listening"))
        }
    }

    @Test func adjustableSpansReadAsTextForNow() {
        let message = ShelfMessage(.status, [.text("Made it "), .adjustable(id: "warmth", text: "a little warmer"), .text(".")])
        #expect(message.words == "Made it a little warmer.")
        #expect(!message.hasCodeyText)
    }
}
