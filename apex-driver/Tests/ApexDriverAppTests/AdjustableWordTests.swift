import Foundation
import Testing
@testable import ApexDriverApp

private let dial = DialState(ref: "e3", view: 21, value: 0.5, min: 0, max: 1)

struct AdjustableWordTests {
    @Test func dragMapsOneWordWidthToTheFullRange() {
        let g = DialGesture(state: dial, wordWidth: 100)
        #expect(g.value(forTranslation: 0) == 0.5)
        #expect(g.value(forTranslation: 25) == 0.75)
        #expect(g.value(forTranslation: 500) == 1)   // clamped
        #expect(g.value(forTranslation: -500) == 0)
        let slow = DialGesture(state: dial, wordWidth: 100, sensitivity: 0.5)
        #expect(slow.value(forTranslation: 50) == 0.75)
    }

    @Test func beginSetEndWithCoalescing() {
        var g = DialGesture(state: dial, wordWidth: 100)
        #expect(g.start() == [.begin])
        #expect(g.start().isEmpty)
        #expect(g.move(translation: 10, at: 0) == [.set(0.6)])
        // Inside the 1/12 s window: held back, not sent.
        #expect(g.move(translation: 20, at: 0.05).isEmpty)
        #expect(g.move(translation: 20, at: 0.09) == [.set(0.7)])
        // Release inside flushes the pending value before end.
        #expect(g.move(translation: 30, at: 0.10).isEmpty)
        g.track(translation: 30)
        #expect(g.finish(insidePanel: true) == [.set(0.8), .end])
        #expect(!g.isActive)
    }

    @Test func releaseAtTheStartingPositionFlushesAPendingReturn() {
        var g = DialGesture(state: dial, wordWidth: 100)
        _ = g.start()
        #expect(g.move(translation: 20, at: 0) == [.set(0.7)])
        #expect(g.move(translation: 0, at: 0.01).isEmpty)
        #expect(g.finish(insidePanel: true) == [.set(0.5), .end])
    }

    @Test func releaseOutsideThePanelReverts() {
        var g = DialGesture(state: dial, wordWidth: 100)
        _ = g.start()
        _ = g.move(translation: 30, at: 0)
        #expect(g.finish(insidePanel: false) == [.revert])
        #expect(g.finish(insidePanel: false).isEmpty)
    }

    @Test func cancelRevertsOnceAndNeverWithoutBegin() {
        var g = DialGesture(state: dial, wordWidth: 100)
        #expect(g.cancel().isEmpty)          // nothing to revert
        #expect(g.move(translation: 10, at: 0).isEmpty) // no set before begin
        _ = g.start()
        #expect(g.cancel() == [.revert])
        #expect(g.cancel().isEmpty)
    }

    @Test func releaseWithoutMovementSendsOnlyEnd() {
        var g = DialGesture(state: dial, wordWidth: 100)
        _ = g.start()
        #expect(g.finish(insidePanel: true) == [.end])
    }

    @Test func fractionIsBoundedAndNeverANumberOnScreen() {
        #expect(DialGesture.fraction(0.25, in: dial) == 0.25)
        #expect(DialGesture.fraction(9, in: dial) == 1)
        let flat = DialState(ref: "e1", view: 1, value: 0, min: 0, max: 0.0001)
        #expect(DialGesture.fraction(5, in: flat) == 1)
    }

    @Test func spansWithoutAdjustStayPlainAndPeekIsPhaseGated() {
        let plain = ShelfMessage(.status, [.text("Making it "), .adjustable(id: "x", text: "warmer")])
        #expect(plain.dials.isEmpty)
        var m = IslandModel()
        _ = m.reveal(); _ = m.reserved(); _ = m.consentGiven(); m.consentAccepted()
        #expect(m.canPeek && m.canAdjust)
        m.driverPhase(.acting)
        #expect(!m.canPeek && !m.canAdjust)
        m.driverPhase(.paused)
        #expect(m.canPeek && m.canAdjust)
    }
}
