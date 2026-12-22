#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
@testable import SpikeApp

final class LiveTabWindowTests: XCTestCase {
  typealias Proof = LiveTabWindows<Int>
  typealias Node = Proof.Node
  let bounds = CGRect(x:10,y:30,width:940,height:600)
  let strip = CGRect(x:50,y:36,width:400,height:36)
  let footer = CGRect(x:9,y:609,width:320,height:22)
  var sample: [Node] {
    let roles = ["AXHelpTag","AXGroup","AXGroup","AXStaticText"]
    return roles.enumerated().map { i,role in
      Node(handle:i+2,owner:12,parent:i==0 ? 0 : i+1,window:i==0 ? nil : 2,role:role,
        subrole:i==0 ? "AXUnknown" : "",actions:i==0 ? ["AXRaise"] : (i==3 ? ["AXShowMenu"] : []),
        frame:i==3 ? footer.insetBy(dx:4,dy:1) : footer,
        children:i==3 ? [] : [i+3],value:i==3 ? Array("https://example.test/story".utf16) : [])
    }
  }
  func proof(_ windows: [Int] = [1,2], trusted: Bool = true, strip custom: CGRect? = nil,
    _ change: (inout [Node]) -> Void = { _ in }) -> Proof? {
    var nodes=sample
    change(&nodes)
    return Proof(windows:windows,app:0,main:1,owner:12,bounds:bounds,strip:custom ?? strip,
      allowHelp:trusted,read:{ key in nodes.first { $0.handle == key } })
  }

  func testOnlyOneStandardWindowAndOneStrictFooterCanQualify() {
    XCTAssertNotNil(proof([1],trusted:false))
    XCTAssertNotNil(proof([2,1]))
    XCTAssertNil(proof([]))
    XCTAssertNil(proof([2]))
    XCTAssertNil(proof([1,1]))
    XCTAssertNil(proof([1,2],trusted:false))
    XCTAssertNil(proof([1,2,3]))
    XCTAssertNil(proof([1,9]))
    XCTAssertNil(proof { $0[0].role="AXWindow" })
    XCTAssertNil(proof { $0[0].subrole="" })
    XCTAssertNil(proof { $0[0].parent=1 })
    XCTAssertNil(proof { $0[0].owner=99 })
    XCTAssertNil(proof { $0[1].window=1 })
    XCTAssertNil(proof { $0[2].owner=88 })
    XCTAssertNil(proof { $0[2].parent=2 })
    XCTAssertNil(proof { $0[1].children.append(8) })
    XCTAssertNil(proof { $0[2].children=[2] })
    XCTAssertNil(proof { $0[3].children=[5] })
    XCTAssertNil(proof { $0[3].role="AXTextField" })
    XCTAssertNil(proof { $0[1].role="AXWebArea" })
    XCTAssertNil(proof { $0[1].actions=["AXPress"] })
    XCTAssertNil(proof { $0[3].actions.append("AXPress") })
    XCTAssertNil(proof { $0[3].value=Array("help".utf16) })
    XCTAssertNil(proof { $0[3].frame.origin.y-=9 })
    XCTAssertNil(proof(strip:footer))
    XCTAssertNil(proof { for i in $0.indices { $0[i].frame.origin.y-=15 } })
  }

  func testProofCannotChangeAtDispatchAndMayOnlyVanishAfterPress() throws {
    let full=try XCTUnwrap(proof())
    let bare=try XCTUnwrap(proof([1]))
    let changed=try XCTUnwrap(proof { $0[3].value=Array("https://example.test/other".utf16) })
    let moved=try XCTUnwrap(proof { $0[3].frame.origin.x+=1 })
    XCTAssertTrue(full.matches(full,afterPress:false))
    XCTAssertFalse(full.matches(bare,afterPress:false))
    XCTAssertTrue(full.matches(bare,afterPress:true))
    for after in [false,true] {
      XCTAssertFalse(bare.matches(full,afterPress:after))
      XCTAssertFalse(full.matches(changed,afterPress:after))
      XCTAssertFalse(full.matches(moved,afterPress:after))
    }
  }
}
#endif
