#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore
import XCTest
@testable import SpikeApp

final class LiveForegroundTests: XCTestCase {
  typealias Row = LiveClickAt.WindowRow
  let spot = CGPoint(x:48,y:671)
  let target = Row(number:50,pid:11,layer:0,alpha:1,frame:CGRect(x:0,y:30,width:1280,height:740))
  let cursor = Row(number:90,pid:19,layer:Int(CGWindowLevelForKey(.cursorWindow)),alpha:1,
    frame:CGRect(x:43,y:666,width:28,height:40))
  func top(_ rows: [Row], again: [Row]? = nil, authentic: Bool = true, moved: Bool = false) -> Int? {
    var calls = 0
    return LiveForeground.owner(at:spot,rows:rows,location:{
      calls += 1
      return moved && calls > 1 ? CGPoint(x:49,y:671) : self.spot
    },system:{ authentic && $0 == 19 },resample:{ again ?? rows })?.number
  }
  func testOnlyOneStationaryAuthenticatedCursorCanBeSkipped() {
    XCTAssertEqual(top([target]),50)
    XCTAssertEqual(top([cursor,target]),50)
    XCTAssertNotEqual(top([cursor,target],authentic:false),50)
    XCTAssertNotEqual(top([cursor,target],moved:true),50)
    XCTAssertNotEqual(top([cursor,cursor,target]),50)
    XCTAssertNotEqual(top([cursor,target],again:[target]),50)
    var wrong = cursor
    wrong.pid = 999
    XCTAssertNotEqual(top([wrong,target]),50)
    wrong = cursor
    wrong.layer -= 1
    XCTAssertNotEqual(top([wrong,target]),50)
    wrong = cursor
    wrong.number += 1
    XCTAssertNotEqual(top([cursor,target],again:[wrong,target]),50)
    wrong = cursor
    wrong.frame = target.frame
    XCTAssertNotEqual(top([wrong,target]),50)
    wrong.frame.size = CGSize(width:2,height:690)
    XCTAssertFalse(LiveForeground.isCandidate(wrong,at:spot))
    wrong.frame = .null
    XCTAssertFalse(LiveForeground.isCandidate(wrong,at:spot))
    XCTAssertFalse(LiveForeground.isCandidate(cursor,at:CGPoint(x:350,y:50)))
  }

  func testSeveralSystemSpritesCanExistButOnlyTheStationaryOneAtTheSpotIsSkipped() {
    let others = (0..<4).map { index in
      Row(number:110+index,pid:cursor.pid,layer:cursor.layer,alpha:1,
        frame:CGRect(x:index < 2 ? 720 : 805,y:55,width:28,height:28))
    }
    let rows = [cursor] + others + [target]
    XCTAssertEqual(top(rows),target.number)
    XCTAssertEqual(top(rows,again:others.reversed() + [cursor,target]),target.number)
    XCTAssertNotEqual(top(rows,authentic:false),target.number)
    XCTAssertNotEqual(top(rows,moved:true),target.number)
    XCTAssertNotEqual(top(rows,again:[cursor,target]),target.number)
    XCTAssertNotEqual(top([cursor,target],again:rows),target.number)
    for mode in ["duplicate","otherPID","moving","spoof","transparent","oversized","nan","intersects","underneath"] {
      var wrong = rows
      switch mode {
      case "duplicate": wrong[1].number = cursor.number
      case "otherPID": wrong[1].pid += 1
      case "moving": wrong[1].frame.origin.y += 1
      case "spoof": wrong[1].number = target.number
      case "transparent": wrong[1].alpha = 0
      case "oversized": wrong[1].frame.size.width = 90
      case "nan": wrong[1].frame.origin.y = .nan
      case "intersects": wrong[1].frame = cursor.frame.offsetBy(dx:16,dy:0)
      default: wrong[1].frame = cursor.frame
      }
      XCTAssertNotEqual(top(rows,again:wrong),target.number,mode)
      if mode != "moving" { XCTAssertNotEqual(top(wrong),target.number,mode) }
    }
    let cover = Row(number:99,pid:11,layer:10,alpha:1,frame:cursor.frame)
    XCTAssertNotEqual(top(rows,again:[cursor,cover]+others+[target]),target.number)
    XCTAssertNotEqual(top([cursor,cover]+others+[target]),target.number)
  }

  func testUnderlyingOverlayRemainsBlockingBeforeAndAfterIdentityCheck() {
    var overlay = target
    overlay.number = 59
    overlay.pid = cursor.pid
    overlay.frame = cursor.frame
    overlay.layer = 140
    XCTAssertNotEqual(top([cursor,overlay,target]),50)
    XCTAssertNotEqual(top([cursor,target],again:[cursor,overlay,target]),50)
    XCTAssertNotEqual(top([cursor,overlay,target],again:[cursor,target]),50)
    XCTAssertNotEqual(top([overlay,cursor,target]),50)
    XCTAssertNotEqual(top([cursor,target],again:[cursor,cursor,target]),50)
    XCTAssertNil(top([cursor]))
  }
}
#endif
