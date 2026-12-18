import XCTest
@testable import ApexDriverApp

final class AudioGateTests: XCTestCase {
    private func samples(_ v: Float = 0.1) -> [Float] { Array(repeating: v, count: AudioGate.frameSamples) }

    func testFramesCarryEpochAndIncreasingSeq() {
        let g = AudioGate()
        XCTAssertEqual(g.push(samples: samples(), hostTime: 7), .queued)
        XCTAssertEqual(g.push(samples: samples(), hostTime: 8), .queued)
        let a = g.pop(), b = g.pop()
        XCTAssertEqual(a?.seq, 0); XCTAssertEqual(b?.seq, 1)
        XCTAssertEqual(a?.epoch, 0); XCTAssertEqual(b?.hostTime, 8)
        XCTAssertNil(g.pop())
    }

    func testMuteBumpsEpochAndDropsFramesBeforeAnyRoute() {
        let g = AudioGate()
        _ = g.push(samples: samples(), hostTime: 1)
        XCTAssertEqual(g.setMuted(true), 1)
        XCTAssertNil(g.pop(), "queued frames of the muted-away epoch must not leak")
        XCTAssertEqual(g.push(samples: samples(), hostTime: 2), .dropped(muted: true))
        XCTAssertEqual(g.queuedCount, 0)
        XCTAssertEqual(g.setMuted(true), 1, "muting twice does not bump again")
    }

    func testUnmuteResumesInNewEpochWithoutBumpingAgain() {
        let g = AudioGate()
        g.setMuted(true)
        XCTAssertEqual(g.setMuted(false), 1)
        XCTAssertEqual(g.push(samples: samples(), hostTime: 3), .queued)
        XCTAssertEqual(g.pop()?.epoch, 1)
        XCTAssertEqual(g.pop()?.seq, nil)
    }

    func testStartMutedDropsUntilUnmute() {
        let g = AudioGate(startMuted: true)
        XCTAssertEqual(g.push(samples: samples(), hostTime: 1), .dropped(muted: true))
        g.setMuted(false)
        XCTAssertEqual(g.push(samples: samples(), hostTime: 2), .queued)
    }

    func testDeviceChangeBumpsEpochDropsQueueAndRestartsSeq() {
        let g = AudioGate()
        _ = g.push(samples: samples(), hostTime: 1)
        XCTAssertEqual(g.deviceChanged(), 1)
        XCTAssertNil(g.pop())
        _ = g.push(samples: samples(), hostTime: 2)
        let f = g.pop()
        XCTAssertEqual(f?.epoch, 1); XCTAssertEqual(f?.seq, 0)
    }

    func testUtteranceIDsIncreaseWithinAnEpochAndRestartPerEpoch() {
        let g = AudioGate()
        XCTAssertEqual(g.nextUtterance(), 1)
        XCTAssertEqual(g.nextUtterance(), 2)
        g.deviceChanged()
        XCTAssertEqual(g.nextUtterance(), 1)
    }

    func testQueueBoundedAt64FramesAndOverflowDiscardsWholeUtterance() {
        let g = AudioGate()
        for i in 0..<64 { XCTAssertEqual(g.push(samples: samples(), hostTime: UInt64(i)), .queued) }
        XCTAssertEqual(g.queuedCount, 64)
        XCTAssertEqual(g.push(samples: samples(), hostTime: 99), .overflow(epoch: 1))
        XCTAssertEqual(g.queuedCount, 0)
        XCTAssertNil(g.pop())
        XCTAssertEqual(g.epoch, 1)
        XCTAssertEqual(g.push(samples: samples(), hostTime: 100), .queued, "recovers after overflow")
        XCTAssertEqual(g.pop()?.epoch, 1)
    }

    func testPoppingFreesRoomSoSteadyConsumerNeverOverflows() {
        let g = AudioGate(capacity: 4)
        for i in 0..<100 {
            XCTAssertEqual(g.push(samples: samples(), hostTime: UInt64(i)), .queued)
            XCTAssertNotNil(g.pop())
        }
        XCTAssertEqual(g.epoch, 0)
    }

    func testResetStartsCleanAndUnmuted() {
        let g = AudioGate()
        g.setMuted(true)
        g.reset()
        XCTAssertFalse(g.isMuted)
        XCTAssertEqual(g.push(samples: samples(), hostTime: 1), .queued)
    }

    func testChunkerEmitsExact512FramesAndCarriesRemainder() {
        var c = FrameChunker()
        XCTAssertTrue(c.append(Array(repeating: 0, count: 300)).isEmpty)
        let out = c.append(Array(repeating: 1, count: 800)) // 1100 total
        XCTAssertEqual(out.count, 2)
        XCTAssertTrue(out.allSatisfy { $0.count == 512 })
        XCTAssertEqual(out[0][299], 0); XCTAssertEqual(out[0][300], 1)
        XCTAssertEqual(c.append(Array(repeating: 1, count: 435)).count, 0) // 76 left + 435 = 511
        XCTAssertEqual(c.append([1]).count, 1)
    }

    func testChunkerResetDropsPartialFrame() {
        var c = FrameChunker()
        _ = c.append(Array(repeating: 1, count: 500))
        c.reset()
        XCTAssertTrue(c.append(Array(repeating: 1, count: 20)).isEmpty)
    }
}
