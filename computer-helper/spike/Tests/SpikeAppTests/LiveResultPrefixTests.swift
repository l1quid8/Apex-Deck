#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
@testable import SpikeApp

final class LiveResultPrefixTests: XCTestCase {
  typealias Prefix = LiveResultPrefix<Int>
  typealias Member = Prefix.Member
  func read(_ fault: String = "", position: UInt64 = 2) -> Prefix? {
    let children = fault == "before" ? [7,10,20] : (fault == "between" ? [10,15,20] : [10,20,30])
    let parents = [12:11,11:10,22:21,21:20,10:60,20:60,60:99]
    guard let list = LiveResultList(rows:[12,22],area:99,parent:{parents[$0]},read:{ _ in children }) else { return nil }
    return Prefix(list:list,links:[12,22],position:position) { node in
      switch node {
      case 10,20:
        return Member(handle:node,role:"AXGroup",subrole:"",identifier:"",
          children:fault == "inner" && node == 10 ? [8,11] : [node+1])
      case 11,21,8:
        return Member(handle:node,role:"AXHeading",subrole:"",identifier:"",children:[node+1])
      case 12,22:
        let marker: String
        switch fault {
        case "article": marker = "articleHeading"
        case "forged": marker = "article-video"
        case "podcast": marker = "audio-title"
        case "substring": marker = "videogame"
        case "unmarked": marker = ""
        case "ambiguous": marker = "video-audio"
        case "native": marker = ""
        default: marker = "card-Video_3"
        }
        return Member(handle:node,role:"AXLink",subrole:["native","","replace","before","between","inner","cycle"].contains(fault) ? "AXVideo" : "",identifier:marker,
          children:fault == "cycle" ? [10] : (fault == "replace" ? [31] :
            (["descendant","audio"].contains(fault) ? [node+30] : [])))
      case 42,52: return Member(handle:node,role:fault == "audio" ? "AXAudio" : "AXVideo",subrole:"",
        identifier:"video",children:[])
      case 31: return Member(handle:node,role:"AXStaticText",subrole:"",identifier:"",children:[])
      default: return nil
      }
    }
  }

  func testMustAccountForWholeNativePrefixAndIndependentMediaType() throws {
    let original = try XCTUnwrap(read())
    XCTAssertEqual(original,read())
    XCTAssertNotNil(read("native"))
    XCTAssertNotNil(read("descendant"))
    XCTAssertNil(read("audio"))
    XCTAssertNotNil(read("between",position:1))
    XCTAssertNil(read(position:3))
    XCTAssertNil(read(position:0))
    XCTAssertNil(read(position:UInt64.max))
    for fault in ["before","between","inner","unmarked","article","forged","podcast","substring","ambiguous","cycle"] {
      XCTAssertNil(read(fault),fault)
    }
    XCTAssertNotEqual(original,read("replace"))
    XCTAssertTrue(original.holds { node in original.members.first { $0.handle == node } })
    XCTAssertFalse(original.holds { node in
      if node == 10 { return Member(handle:10,role:"AXGroup",subrole:"",identifier:"",children:[7,11]) }
      return original.members.first { $0.handle == node }
    })
    XCTAssertFalse(original.holds { node in node == 12 ? nil : original.members.first { $0.handle == node } })
  }
}
#endif
