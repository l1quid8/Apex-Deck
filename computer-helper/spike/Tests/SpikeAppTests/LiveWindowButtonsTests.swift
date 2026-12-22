#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
@testable import SpikeApp

final class LiveWindowButtonsTests: XCTestCase {
  func testOnlyNativeWindowControlsCanExplainTheMenuProxy() throws {
    typealias Group = LiveWindowButtons<Int>
    let window = CGRect(x:180,y:176,width:754,height:526)
    let group = CGRect(x:185,y:181,width:68,height:22)
    let disabled = CGRect(x:309,y:183,width:12,height:18)
    let pane = CGRect(x:180,y:216,width:754,height:439)
    let frames = [188,211,234].map { CGRect(x:$0,y:184,width:16,height:16) }
    func proof(menu: CGRect? = nil, base: CGRect? = nil, content: CGRect? = nil, controls: [Int] = [7,8,9],
      boxes: [CGRect]? = nil, children: [Int] = [2,3,4,5,6], idle: Bool = true) -> Group? {
      Group(window:1,bounds:window,children:children,ordinary:3,disabled:base ?? disabled,
        proxy:6,group:menu ?? group,buttons:controls,frames:boxes ?? frames,
        outline:content ?? pane,bar:CGRect(x:180,y:670,width:754,height:20),unobstructed:idle)
    }
    let first = try XCTUnwrap(proof())
    XCTAssertEqual(proof(),first)
    XCTAssertNil(proof(menu:group.offsetBy(dx:2,dy:0)))
    XCTAssertNil(proof(menu:group.offsetBy(dx:0,dy:40)))
    XCTAssertNil(proof(base:group))
    XCTAssertNil(proof(content:pane.offsetBy(dx:0,dy:-35)))
    XCTAssertNil(proof(controls:[7,7,9]))
    XCTAssertNil(proof(controls:[1,8,9]))
    XCTAssertNil(proof(controls:[6,8,9]))
    XCTAssertNil(proof(boxes:Array(frames.reversed())))
    XCTAssertNil(proof(boxes:[frames[0],frames[1].offsetBy(dx:0,dy:5),frames[2]]))
    XCTAssertNil(proof(children:[2,3,4,5]))
    XCTAssertNil(proof(children:[2,3,4,5,6,6]))
    XCTAssertNil(proof(children:[2,4,5,6]))
    XCTAssertNil(proof(idle:false))
    XCTAssertNotEqual(proof(controls:[7,8,10]),first)
    XCTAssertNotEqual(proof(children:[2,3,5,4,6]),first)
  }

  func testPositiveWindowReferencesAndNoOverlappingSurfaces() {
    typealias Group = LiveWindowButtons<Int>
    XCTAssertTrue(Group.attached(to:12,owner:12,top:12,parent:12))
    for owner in [nil,13] as [Int?] {
      XCTAssertFalse(Group.attached(to:12,owner:owner,top:12,parent:12))
      XCTAssertFalse(Group.attached(to:12,owner:12,top:owner,parent:12))
      XCTAssertFalse(Group.attached(to:12,owner:12,top:12,parent:owner))
    }
    let frame = CGRect(x:24,y:80,width:600,height:480)
    func clear(_ rows: [LiveListSurface]) -> Bool {
      LiveListSurface.clear(rows,window:48,frame:frame)
    }
    let own = LiveListSurface(id:48,layer:0,frame:frame)
    XCTAssertTrue(clear([own]))
    XCTAssertFalse(clear([]))
    XCTAssertFalse(clear([own,own]))
    XCTAssertFalse(clear([.init(id:48,layer:5,frame:frame)]))
    XCTAssertFalse(clear([.init(id:48,layer:0,frame:frame.offsetBy(dx:1,dy:0))]))
    for layer in [-1,0,1,101] {
      XCTAssertFalse(clear([own,.init(id:49,layer:layer,frame:frame.insetBy(dx:50,dy:88))]))
      XCTAssertFalse(clear([own,.init(id:49,layer:layer,frame:.null)]))
      XCTAssertTrue(clear([own,.init(id:49,layer:layer,frame:frame.offsetBy(dx:700,dy:0))]))
    }
  }

  func testOnlyOneWindowControlSurfaceAheadOfTheExactWindow() throws {
    let window = CGRect(x:50,y:54,width:754,height:526)
    let frame = CGRect(x:55,y:59,width:68,height:22)
    let own = LiveListSurface(id:27,layer:0,frame:window)
    let expected = frame.insetBy(dx:1,dy:1)
    let panel = LiveListSurface(id:34,layer:0,frame:expected)
    func read(_ rows: [LiveListSurface]) -> LiveListSurface? {
      LiveListSurface.control(rows,window:27,frame:window,proxy:frame)
    }
    XCTAssertEqual(try XCTUnwrap(read([panel,own])),panel)
    XCTAssertNil(read([own,panel]))
    XCTAssertNil(read([panel,own,panel]))
    XCTAssertNil(read([own]))
    XCTAssertNil(read([panel]))
    XCTAssertNil(read([.init(id:34,layer:1,frame:expected),own]))
    XCTAssertNil(read([.init(id:34,layer:0,frame:expected,alpha:0.5),own]))
    XCTAssertNil(read([.init(id:34,layer:0,frame:expected.offsetBy(dx:0,dy:1)),own]))
    XCTAssertNil(read([.init(id:35,layer:0,frame:window),panel,own]))
    XCTAssertNotEqual(read([.init(id:36,layer:0,frame:expected),own]),panel)
  }

  func testDirectoryHitCanOnlyConfirmOneExactNativePathComponent() throws {
    let bar = CGRect(x:10,y:70,width:130,height:23)
    let boxes = [10,40,82].map { CGRect(x:$0,y:70,width:30,height:23) }
    func anchor(_ hit: Int, boxes b: [CGRect]? = nil, nodes: [Int] = [2,3,4]) -> LiveDirectoryHit<Int>? {
      LiveDirectoryHit(bar:1,bounds:bar,children:nodes,frames:b ?? boxes,leaf:4,field:boxes[2],hit:hit)
    }
    let pin = try XCTUnwrap(anchor(1))
    XCTAssertNotNil(anchor(4))
    XCTAssertNil(anchor(2))
    XCTAssertNil(anchor(9))
    XCTAssertNil(anchor(1,boxes:Array(boxes.prefix(2))))
    XCTAssertNil(anchor(1,boxes:[boxes[0],boxes[2],boxes[2]]))
    XCTAssertNil(anchor(1,boxes:[.null,boxes[1],boxes[2]]))
    XCTAssertNil(anchor(1,nodes:[2,3,7]))
    XCTAssertNil(anchor(1,nodes:[2,4,4]))
    XCTAssertNotEqual(anchor(4),pin)
    XCTAssertNotEqual(anchor(1,nodes:[2,7,4]),pin)
    XCTAssertTrue(pin.stillMatches(children:[2,3,4],bounds:bar,frames:boxes))
    XCTAssertFalse(pin.stillMatches(children:[2,3,4],bounds:bar,frames:[boxes[0],boxes[2],boxes[2]]))
    XCTAssertFalse(pin.stillMatches(children:[2,3,4],bounds:bar,frames:[boxes[0],nil,boxes[2]]))
    XCTAssertFalse(pin.stillMatches(children:[2,8,4],bounds:bar,frames:boxes))
  }
}
#endif
