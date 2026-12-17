import CoreGraphics
import XCTest
@testable import SpikeCore

final class LiveRevisionsTests: XCTestCase {
  // Catches a sample counter that skips or repeats: each complete frame is exactly one sample.
  func testEachCompleteFrameBumpsSampleOnce() {
    var r = LiveRevisions(startedAt: 0)
    r.noteFrame(at: 0.1, changed: true)
    r.noteFrame(at: 0.2, changed: true)
    XCTAssertEqual(r.snapshot(at: 0.2).sample, 2)
    XCTAssertEqual(r.snapshot(at: 0.2).state, .live)
  }

  // Catches idle reports refreshing the frame timestamp, which would hide a dead stream.
  func testIdleReportNeverRefreshesFrameTimestampOrSample() {
    var r = LiveRevisions(startedAt: 0)
    r.noteFrame(at: 1, changed: true)
    r.noteIdleReport(at: 5)
    let s = r.snapshot(at: 5.5)
    XCTAssertEqual(s.lastCompleteFrameAt, 1)
    XCTAssertEqual(s.sample, 1)
    XCTAssertEqual(s.state, .idle)
  }

  // Catches a frozen stream being called idle when nothing recent said so.
  func testNoFramesForOverTwoSecondsWhileVisibleIsFailed() {
    var r = LiveRevisions(startedAt: 0)
    r.noteFrame(at: 1, changed: true)
    XCTAssertEqual(r.snapshot(at: 3.0).state, .live)
    XCTAssertEqual(r.snapshot(at: 3.1).state, .failed)
  }

  // Catches a stale idle report excusing a stream that has gone quiet since.
  func testOldIdleReportDoesNotExcuseSilence() {
    var r = LiveRevisions(startedAt: 0)
    r.noteFrame(at: 1, changed: true)
    r.noteIdleReport(at: 1.5)
    XCTAssertEqual(r.snapshot(at: 3.1).state, .idle)
    XCTAssertEqual(r.snapshot(at: 3.6).state, .failed)
  }

  // Catches never-started capture staying "starting" forever, or failing too early.
  func testStartingThenFailedWhenNoFirstFrame() {
    let r = LiveRevisions(startedAt: 10)
    XCTAssertEqual(r.snapshot(at: 11.9).state, .starting)
    XCTAssertEqual(r.snapshot(at: 12.1).state, .failed)
  }

  // Catches identical frames never reaching idle, or a changed frame not leaving it.
  func testIdenticalFramesBecomeIdleAndChangeLeavesIdle() {
    var r = LiveRevisions(startedAt: 0)
    r.noteFrame(at: 0.1, changed: true)
    for i in 2...4 { r.noteFrame(at: Double(i) / 10, changed: false) }
    XCTAssertEqual(r.snapshot(at: 0.4).state, .idle)
    r.noteFrame(at: 0.5, changed: true)
    XCTAssertEqual(r.snapshot(at: 0.5).state, .live)
  }

  // Catches a hidden window being reported as failed (it legitimately sends nothing).
  func testHiddenWindowIsHiddenNotFailed() {
    var r = LiveRevisions(startedAt: 0)
    r.noteFrame(at: 1, changed: true)
    r.setVisible(false)
    XCTAssertEqual(r.snapshot(at: 30).state, .hidden)
    r.setVisible(true)
    XCTAssertEqual(r.snapshot(at: 30).state, .failed)
  }

  // Catches scene notes being swallowed, or bumping the sample counter.
  func testSceneBumpsPerNoteAndLeavesSampleAlone() {
    var r = LiveRevisions(startedAt: 0)
    r.noteFrame(at: 0.1, changed: true)
    for reason in [LiveRevisions.SceneReason.identity, .geometry, .permission, .focus, .axStructure] { r.noteScene(reason) }
    let s = r.snapshot(at: 0.1)
    XCTAssertEqual(s.scene, 5)
    XCTAssertEqual(s.sample, 1)
  }

  // Catches idle evidence from before a scene change still counting afterwards.
  func testSceneChangeResetsIdleEvidence() {
    var r = LiveRevisions(startedAt: 0)
    r.noteFrame(at: 0.1, changed: true)
    for i in 2...5 { r.noteFrame(at: Double(i) / 10, changed: false) }
    XCTAssertEqual(r.snapshot(at: 0.5).state, .idle)
    r.noteScene(.focus)
    XCTAssertEqual(r.snapshot(at: 0.5).state, .live)
  }

  func testFitSizeLongEdgeNeverUpscalesAndRejectsBadInput() throws {
    let big = try XCTUnwrap(LiveRevisions.fit(width: 2560, height: 1280))
    XCTAssertEqual(big.width, 1280); XCTAssertEqual(big.height, 640)
    let tall = try XCTUnwrap(LiveRevisions.fit(width: 100, height: 3000))
    XCTAssertEqual(tall.height, 1280); XCTAssertGreaterThanOrEqual(tall.width, 1)
    let small = try XCTUnwrap(LiveRevisions.fit(width: 300, height: 200))
    XCTAssertEqual(small.width, 300); XCTAssertEqual(small.height, 200)
    XCTAssertNil(LiveRevisions.fit(width: 0, height: 10))
    XCTAssertNil(LiveRevisions.fit(width: 10, height: -1))
  }

  // Catches a "copy" that is the same object, or one that exceeds the 1280 long edge.
  func testDownscaledCopyIsIndependentAndBounded() throws {
    let ctx = try XCTUnwrap(CGContext(data: nil, width: 2000, height: 1000, bitsPerComponent: 8, bytesPerRow: 0,
      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
    ctx.setFillColor(CGColor(red: 1, green: 0, blue: 0, alpha: 1))
    ctx.fill(CGRect(x: 0, y: 0, width: 2000, height: 1000))
    let source = try XCTUnwrap(ctx.makeImage())
    let copy = try XCTUnwrap(LiveRevisions.downscaledCopy(source))
    XCTAssertEqual(copy.width, 1280); XCTAssertEqual(copy.height, 640)
    XCTAssertFalse(copy === source)
    let small = try XCTUnwrap(LiveRevisions.downscaledCopy(try XCTUnwrap(ctx.makeImage()), maxEdge: 3000))
    XCTAssertEqual(small.width, 2000)
  }
}
