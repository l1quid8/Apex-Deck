#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import XCTest
@testable import SpikeApp

final class LiveWebProofTests: XCTestCase {
  private let start = "https://example.org/results?q=old"
  private let destination = "https://example.org/movie?id=a&token=b"

  func testButtonChangeCannotStandInForTheBoundDestination() throws {
    let origin = try XCTUnwrap(LiveWebProof.Page(URL(string:start),revision:1))
    let link = try XCTUnwrap(LiveWebProof(origin:origin,link:URL(string:destination),title:"Blue"))
    let later = try XCTUnwrap(LiveWebProof.Page(URL(string:start),revision:3))
    XCTAssertFalse(link.stillAtOrigin(later))
    XCTAssertFalse(link.stillAtOrigin(nil))
    XCTAssertTrue(link.stillAtOrigin(origin))
    for generic in [true,false,nil] as [Bool?] {
      XCTAssertNil(link.verdict(generic,outcome:.title))
      XCTAssertNotEqual(link.verdict(generic,outcome:nil),true)
      XCTAssertNotEqual(link.verdict(generic,outcome:.results),true)
      XCTAssertTrue(link.verdict(generic,outcome:.address) == true)
    }
  }

  func testOnlyFullSameOriginAddressesCanProveNavigation() throws {
    func page(_ url: String, _ revision: UInt32) -> LiveWebProof.Page? {
      .init(URL(string:url),revision:revision)
    }
    let origin = try XCTUnwrap(page(start,1))
    let exact = try XCTUnwrap(page(destination,2))
    let shorter = try XCTUnwrap(page("https://example.org/movie?id=a",2))
    let link = try XCTUnwrap(LiveWebProof(origin:origin,link:URL(string:destination),title:"Blue"))
    XCTAssertEqual(link.result(exact,heading:nil,query:nil),.address)
    XCTAssertNil(link.result(shorter,heading:nil,query:nil))
    XCTAssertEqual(link.result(shorter,heading:"Blue",query:nil),.title)
    XCTAssertNil(link.result(shorter,heading:"Blue Sea",query:nil))
    for (url,revision) in [(start,1),(start,2),(destination,1),("https://sub.example.org/movie?id=a",2),
      ("https://example.org/other",2)] {
      let next = try XCTUnwrap(page(url,UInt32(revision)))
      XCTAssertNil(link.result(next,heading:"Blue",query:nil))
    }
    for url in [start,"https://other.test/a","http://example.org/a","https://example.org:444/a",
      "https://u@example.org/a","https://example.org/a#b"] {
      XCTAssertNil(LiveWebProof(origin:origin,link:URL(string:url),title:"Blue"))
    }
    XCTAssertNil(page(start,0))
  }

  func testSearchNeedsTheExactValueInBothFormAndChangedAddress() throws {
    let start = try XCTUnwrap(LiveWebProof.Page(URL(string:start),revision:1))
    let search = try XCTUnwrap(LiveWebProof(origin:start,query:"flute duet"))
    for (part,field,ok) in [("q=flute+duet","flute duet",true),("q=flute%20duet","flute duet",true),
      ("q=flute%2Bduet","flute duet",false),("q=flute+duet","flute",false),("q=old","flute duet",false),
      ("q=flute+duet&q=old","flute duet",false),("q=flute+duet&x=flute+duet","flute duet",false)] {
      let page = try XCTUnwrap(LiveWebProof.Page(URL(string:"https://example.org/find?"+part),revision:2))
      XCTAssertEqual(search.result(page,heading:nil,query:field) == .results,ok,part)
    }
  }

  func testConfirmationNeedsTwoStableFreshReadsAndMustStopOnInterruption() {
    typealias Sample = LiveWebProof.Sample
    let a = Sample(revision:2,outcome:.title)
    let b = Sample(revision:3,outcome:.title)
    for fault in ["none","cancel","moved","timeout","unclear","lost"] {
      var time=0.0, reads=0
      let result = LiveWebProof.confirm(open:{fault != "cancel" || reads<2},
        read:{
          reads += 1
          if fault=="timeout" {time+=5}
          if fault=="unclear" || fault=="lost" && reads>1 {return nil}
          return fault=="moved" && reads>1 ? b : a
        },now:{time},wait:{time+=$0})
      XCTAssertEqual(result == .title,fault=="none",fault)
      XCTAssertLessThanOrEqual(reads,30)
    }
  }
}
#endif
