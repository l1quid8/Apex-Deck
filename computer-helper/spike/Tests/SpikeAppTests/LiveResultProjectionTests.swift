#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
import SpikeCore
@testable import SpikeApp

final class LiveResultProjectionTests: XCTestCase {
  func testPrivatePrefixSendsOnlyPairedRowsAndRejectsContradictions() throws {
    typealias Node = LiveNode<Int>
    let bounds = CGRect(x:0,y:0,width:800,height:500)
    let geometry = try LiveGeometry.virtual(windowFrame:bounds,generation:1)
    let first = CGRect(x:100,y:80,width:170,height:26)
    let lower = first.offsetBy(dx:12,dy:125)
    let base = [
      Node(role:"AXStaticText",label:"",value:"private value",frame:first.offsetBy(dx:210,dy:0),handle:1),
      Node(role:"AXHeading",label:"private name 1 minute",frame:first,handle:2),
      Node(role:"AXLink",label:"private name 1 minute",value:"https://example.org/path",frame:first,actions:["AXPress"],handle:3),
      Node(role:"AXHeading",label:"second title 1 minute",frame:lower,handle:4),
      Node(role:"AXLink",label:"second title 1 minute",frame:lower,actions:["AXPress"],handle:5),
      Node(role:"AXButton",label:"nearby button",frame:lower.offsetBy(dx:220,dy:0),actions:["AXPress"],handle:6)
    ]
    func make(_ nodes:[Node], _ position:UInt64=2, _ headings:[Int] = [2,4]) -> [String:Any]? {
      let (obs,entries) = LiveObservationBuilder.build(view:1,scene:4,app:"Browser",windowTitle:"",geometry:geometry,nodes:nodes,image:nil)
      return LiveResultProjection.privateRows(obs,entries:entries,links:[3,5],
        titles:[Array("private name".utf16),Array("second title".utf16)],
        headings:Array(headings.prefix(Int(position))),position:position)
    }
    let reply = try XCTUnwrap(make(base))
    let body = String(decoding:try JSONSerialization.data(withJSONObject:reply),as:UTF8.self)
    for detail in ["private","second title","example.org","nearby"] {
      XCTAssertFalse(body.contains(detail),"Leaked fixture content: \(detail)")
    }
    let pairs = try XCTUnwrap(reply["elements"] as? [[String:Any]])
    XCTAssertEqual(pairs.compactMap { $0["label"] as? String },["Result 1","Result 1","Result 2","Result 2"])
    XCTAssertTrue(pairs.allSatisfy { $0["value"] is NSNull })
    XCTAssertEqual((make(base,1)?["elements"] as? [[String:Any]])?.count,2)
    for text in ["Sponsored","Ad ·","Promoted: card","Visit site","Install"] {
      var ad = base
      ad[0].value = text
      XCTAssertNil(make(ad))
    }
    var plain = base
    plain[1].label = "private name"
    plain[3].label = "second title"
    XCTAssertNotNil(make(plain))
    XCTAssertNil(make(plain,2,[4,2]))
    XCTAssertNil(make(plain,2,[2]))
    plain[3].label = "second"
    XCTAssertNil(make(plain))
    var drift = base
    drift[3].label = "other"
    XCTAssertNil(make(drift))
    drift = base
    drift[4].frame = first
    XCTAssertNil(make(drift))
    drift = base
    drift[3].label = drift[1].label
    drift[4].label = drift[2].label
    XCTAssertNil(make(drift))
  }
}
#endif
