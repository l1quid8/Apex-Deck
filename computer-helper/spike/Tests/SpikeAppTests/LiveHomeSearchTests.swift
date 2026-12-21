#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
@testable import SpikeApp

final class LiveHomeSearchTests: XCTestCase {
  typealias Page = LiveWebProof.Page
  func page(_ path: String, _ rev: UInt32 = 2, host: String = "example.org") throws -> Page {
    try XCTUnwrap(Page(URL(string:"https://" + host + path),revision:rev))
  }

  func testHomeRequiresAnExactOriginAndAChangedPositiveResult() throws {
    let home = try page("/",1)
    XCTAssertTrue(LiveHomeSubmission.root(home))
    let doc = try page("/r?q=green+tea")
    let proof = try XCTUnwrap(LiveWebProof(origin:home,query:"green tea"))
    func pinned(_ request: LiveWebProof, _ current: Page, _ value: String = "green tea",
      view: UInt64 = 2, now: Double = 123) -> LiveHomeSubmission? {
      LiveHomeSubmission(view:view,proof:request,value:value,results:current,now:now)
    }
    let handoff = try XCTUnwrap(pinned(proof,doc))
    let units = Array("green tea".utf16)
    XCTAssertTrue(handoff.matches(view:2,page:doc,value:units,now:124))
    XCTAssertFalse(handoff.matches(view:3,page:doc,value:units,now:124))
    XCTAssertFalse(handoff.matches(view:2,page:doc,value:units,now:122))
    XCTAssertFalse(handoff.matches(view:2,page:doc,value:units,now:153))
    XCTAssertFalse(handoff.matches(view:2,page:doc,value:nil,now:124))
    XCTAssertFalse(handoff.matches(view:2,page:doc,value:Array("green Tea".utf16),now:124))
    XCTAssertFalse(handoff.matches(view:2,page:try page("/r?q=green+tea",3),value:units,now:124))
    XCTAssertFalse(handoff.matches(view:2,page:try page("/r?b=1&q=green+tea"),value:units,now:124))
    XCTAssertNil(pinned(proof,doc,"Green tea"))
    XCTAssertNil(pinned(proof,doc,view:0))
    XCTAssertNil(pinned(proof,doc,now:.nan))
    XCTAssertNil(pinned(proof,try page("/r?q=green+tea",1)))
    XCTAssertNil(pinned(proof,try page("/r?q=green+tea",host:"other.org")))
    for source in ["/?","/?a=b","//","/content"] {
      let prior = try page(source,1)
      XCTAssertFalse(LiveHomeSubmission.root(prior))
      XCTAssertNil(pinned(try XCTUnwrap(LiveWebProof(origin:prior,query:"green tea")),doc))
    }
    for path in ["/","/r","/r?q=tea","/r?q=green+tea&q=other","/r?a=green+tea&b=green+tea"] {
      XCTAssertNil(pinned(proof,try page(path)))
    }
    XCTAssertNil(pinned(try XCTUnwrap(LiveWebProof(origin:home,link:URL(string:doc.address),title:nil)),doc))
  }
}
#endif
