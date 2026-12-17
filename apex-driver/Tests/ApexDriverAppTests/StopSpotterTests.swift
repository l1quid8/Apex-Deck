import Foundation
import Testing
@testable import ApexDriverApp

struct StopSpotterTests {
    @Test(arguments: ["stop", "Stop!", "ABORT", "please cancel that", "okay, stop.", "stop,", "wait... cancel"])
    func spotsTheWords(_ text: String) {
        #expect(StopSpotter.containsStop(text))
    }

    @Test(arguments: ["stopwatch", "unstoppable", "stops", "cancelled", "abortion", "hello there", "", "stopping"])
    func ignoresPartialWords(_ text: String) {
        #expect(!StopSpotter.containsStop(text))
    }

    @Test(arguments: ["say \"stop\" to end", "say “stop” to end", "he said \"abort\" twice"])
    func ignoresWordsInsideClosedQuotes(_ text: String) {
        #expect(!StopSpotter.containsStop(text))
    }

    @Test func wordsOutsideQuotesStillCount() {
        #expect(StopSpotter.containsStop("say \"hello\" then stop"))
    }

    @Test func anUnclosedQuoteDoesNotHideAStop() {
        #expect(StopSpotter.containsStop("he said \"stop"))
    }

    // Conservative false stops are allowed by design.
    @Test(arguments: ["don't stop", "non-stop", "stop motion"])
    func conservativeFalseStopsAreStillStops(_ text: String) {
        #expect(StopSpotter.containsStop(text))
    }

    @Test func ingestEmitsHardStopOncePerUtterance() {
        var spotter = StopSpotter()
        #expect(spotter.ingest("stop", epoch: 3, utterance: 1, currentEpoch: 3) == .hardStop(epoch: 3))
        #expect(spotter.ingest("stop it", epoch: 3, utterance: 1, currentEpoch: 3) == nil)
        #expect(spotter.ingest("stop", epoch: 3, utterance: 2, currentEpoch: 3) == .hardStop(epoch: 3))
    }

    @Test func ingestIgnoresOtherEpochs() {
        var spotter = StopSpotter()
        #expect(spotter.ingest("stop", epoch: 2, utterance: 1, currentEpoch: 3) == nil)
    }
}
