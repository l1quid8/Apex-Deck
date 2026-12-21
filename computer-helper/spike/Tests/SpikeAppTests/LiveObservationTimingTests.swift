#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
@testable import SpikeApp

final class LiveObservationTimingTests: XCTestCase {
  func testWindowAgeBoundariesAreDistinctFromDisplayTime() {
    var timing = LiveObservationTiming()
    timing.record(.window(request:1.25, completion:1.5), view:1, hasImage:true, withheld:false, now:2)
    let result = timing.fields(for:1)
    XCTAssertEqual(result?["request_age_ms"] as? Int, 750)
    XCTAssertEqual(result?["completion_age_ms"] as? Int, 500)
    XCTAssertEqual(result?["source"] as? String, "one_shot")
    XCTAssertEqual(result?.count, 4)
    XCTAssertNil(timing.fields(for:2))
    timing.record(.window(request:2.5, completion:3), view:2, hasImage:true, withheld:false, now:3)
    XCTAssertEqual(timing.fields(for:2)?["completion_age_ms"] as? Int, 0)
    XCTAssertNil(timing.fields(for:1))
  }

  func testVisualTimingNeverInventsAnAgeOrReturnsAWithheldCapture() {
    for (begin, end, now) in [(2.0, 1.0, 3.0), (1, 2, 1), (-1, 2, 2), (0, 1, 601),
      (.nan, 2, 3), (0, .infinity, 3), (1, 2, .nan)] {
      var timing = LiveObservationTiming()
      timing.record(.window(request:begin, completion:end), view:1, hasImage:true, withheld:false, now:now)
      XCTAssertNil(timing.fields(for:1))
    }
    var timing = LiveObservationTiming()
    for (image, rejected) in [(false, false), (true, true), (false, true)] {
      timing.record(.window(request:1,completion:2), view:1, hasImage:image, withheld:rejected, now:3)
      XCTAssertNil(timing.fields(for:1))
    }
    timing.record(nil, view:2, hasImage:false, withheld:false, now:4)
    XCTAssertNil(timing.fields(for:2))
  }

  func testSkippedTimedOutOrFilteredOCRDoesNotContributeAVisualObservation() {
    let frame = LiveObservationTiming.Frame(generation:1, continuity:1, sample:9, displayed:2)
    var timing = LiveObservationTiming()
    timing.record(.ocr(frame), view:1, hasImage:false, withheld:false, now:3)
    XCTAssertNil(timing.fields(for:1))
    timing.record(.ocr(frame), view:2, hasImage:false, withheld:false, projectedOCR:true, now:3)
    XCTAssertEqual(timing.fields(for:2)?["reused"] as? Bool, false)
    timing.record(.ocr(frame), view:3, hasImage:false, withheld:false, projectedOCR:false, now:3)
    timing.record(.ocr(frame), view:4, hasImage:false, withheld:false, projectedOCR:true, now:3)
    XCTAssertEqual(timing.fields(for:4)?["reused"] as? Bool, false)
  }

  func testLocalOCRReuseRequiresAnAdjacentViewOfTheExactSameStreamSample() {
    var timing = LiveObservationTiming()
    func read(_ view: UInt64, _ generation: UInt64, _ continuity: UInt64, _ sample: UInt64,
      image: Bool = false, withheld: Bool = false) -> Bool? {
      let frame = LiveObservationTiming.Frame(generation:generation, continuity:continuity, sample:sample, displayed:1.5)
      timing.record(.ocr(frame), view:view, hasImage:image, withheld:withheld, projectedOCR:true, now:2.25)
      guard let fields = timing.fields(for:view) else { return nil }
      XCTAssertEqual(fields.count, 4)
      XCTAssertEqual(fields["display_age_ms"] as? Int, 750)
      XCTAssertEqual(fields["source"] as? String, "stream_ocr")
      return fields["reused"] as? Bool
    }
    XCTAssertEqual(read(1,1,0,8),false)
    XCTAssertEqual(read(2,1,0,8),true)
    XCTAssertEqual(read(3,1,0,9),false)
    XCTAssertEqual(read(4,2,0,9),false)
    XCTAssertEqual(read(5,2,1,9),false)
    XCTAssertEqual(read(7,2,1,9),false)
    XCTAssertNil(read(8,2,1,9,withheld:true))
    XCTAssertEqual(read(9,2,1,9),false)
    XCTAssertNil(read(10,2,1,9,image:true))
    XCTAssertEqual(read(11,2,1,9),false)
    timing.record(nil, view:12, hasImage:false, withheld:false, now:2.25)
    XCTAssertEqual(read(13,2,1,9),false)
  }
}
#endif
