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

    @Test func adjustableSpansReadAsTextForNow() {
        let message = ShelfMessage(.status, [.text("Made it "), .adjustable(id: "warmth", text: "a little warmer"), .text(".")])
        #expect(message.words == "Made it a little warmer.")
        #expect(!message.hasCodeyText)
    }
}
