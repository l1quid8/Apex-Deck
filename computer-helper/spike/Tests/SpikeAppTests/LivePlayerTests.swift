#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore
import XCTest
@testable import SpikeApp

final class LivePlayerTests: XCTestCase {
  typealias Player = LivePlayer<Int>
  private let box = CGRect(x:10,y:50,width:80,height:40)
  private func node(_ role: String, _ label: String, _ handle: Int) -> LiveNode<Int> {
    LiveNode(role:role,label:label,frame:box,actions:["AXPress"],handle:handle)
  }
  func testOnlyOneVisibleActionablePauseAndOneSeekBar() {
    let button = node("AXButton","Pause (z)",1), seek = node("AXSlider","Seek slider",2)
    let bounds = CGRect(x:0,y:0,width:100,height:100)
    func valid(_ nodes: [LiveNode<Int>]) -> Bool { Player.controls(nodes,in:bounds,pause:true) != nil }
    XCTAssertTrue(valid([button,seek]))
    for other in [node("AXLink","pause",3),node("AXButton","PLAY",3),seek,button] {
      XCTAssertFalse(valid([button,seek,other]))
    }
    XCTAssertFalse(valid([button]))
    XCTAssertFalse(valid([button,node("AXSlider","Volume",2)]))
    for name in ["Play (z)","Pause all","Pause (go)","Pause keyboard shortcut a b","Pause ad"] {
      XCTAssertFalse(valid([node("AXButton",name,1),seek]))
    }
    var changed = button
    changed.enabledRead = nil
    XCTAssertFalse(valid([changed,seek]))
    changed = button
    changed.actions = []
    XCTAssertFalse(valid([changed,seek]))
    changed = button
    changed.frame = box.offsetBy(dx:21,dy:0)
    XCTAssertFalse(valid([changed,seek]))
  }

  func testSamePlayerAndTimeAreRequiredAcrossRefreshAndAfterPress() {
    func sample(time: Double = 10, end: Double = 60, epoch: UInt64 = 1, slider: Int = 2,
      focus: Int = 8, path: [Int] = [3,4], revision: UInt32 = 1, shifted: Bool = false) -> Player {
      let page = LiveWebProof.Page(URL(string:"https://example.org/video"),revision:revision)!
      return Player(window:5,frame:box,document:6,page:page,bounds:box,focus:focus,epoch:epoch,
        button:1,buttonFrame:shifted ? box.offsetBy(dx:1,dy:0) : box,slider:slider,sliderFrame:box,
        groups:path,playerFrame:box,playerName:[65],duration:end,position:time)
    }
    let initial = sample()
    XCTAssertNotNil(initial.paused(since:10,open:{true},read:{initial},wait:{ _ in }))
    XCTAssertNil(initial.paused(since:9,open:{true},read:{initial},wait:{ _ in }))
    for fault in ["control","advanced","closed","lost"] {
      var waiting = false
      XCTAssertNil(initial.paused(since:10,open:{ !(waiting && fault == "closed") },read:{
        guard waiting else { return initial }
        switch fault {
        case "control": return sample(slider:3)
        case "advanced": return sample(time:10.5)
        case "lost": return nil
        default: return initial
        }
      },wait:{ _ in waiting = true }),fault)
    }
    for pause in [true,false] {
      for mode in ["ok","wrongMotion","lost","switched","cancelled","restart","end","changedFocus","stalledRead"] {
        var clock = 0.0, count = 0
        let ok = initial.confirmed(pause:pause,open:{ mode != "cancelled" || count < 2 },opposite:{
          count += 1
          if count == 1 { return sample(focus:1) }
          if mode == "lost" { return nil }
          if mode == "stalledRead" { clock += 3 }
          if mode == "changedFocus" { return sample(time:pause ? 10 : 11,focus:8) }
          if mode == "switched" { return sample(time:pause ? 10 : 11,slider:4,focus:1) }
          if mode == "restart" { return sample(time:1,focus:1) }
          if mode == "end" { return sample(time:60,focus:1) }
          let moving = pause == (mode == "wrongMotion")
          return sample(time:moving && clock >= 0.4 ? 11 : 10,focus:1)
        },now:{clock},wait:{ clock += $0 })
        XCTAssertEqual(ok,mode=="ok","\(pause) \(mode)")
        if ok { XCTAssertGreaterThanOrEqual(clock,pause ? 1.1 : 0.4) }
      }
    }
    for fault in ["late","lost","changed","interrupted","static"] {
      var elapsed = 0.0, reads = 0
      let result = initial.waitForMotion(since:10,open:{ fault != "interrupted" || reads < 2 },
        read:{
          reads += 1
          if reads == 2 && fault == "lost" { return nil }
          if reads == 2 && fault == "changed" { return sample(shifted:true) }
          return sample(time:elapsed >= 0.2 && fault != "static" ? 11 : 10)
        },now:{ elapsed },wait:{ elapsed += $0 })
      XCTAssertEqual(result != nil,fault == "late",fault)
      XCTAssertLessThanOrEqual(elapsed,1.5)
      if fault != "late" && fault != "static" { XCTAssertEqual(reads,2) }
    }
    XCTAssertFalse(initial.matches(initial,advance:true))
    XCTAssertTrue(initial.matches(initial,advance:false))
    XCTAssertTrue(initial.matches(sample(time:11),advance:true))
    for other in [sample(time:9), sample(time:60), sample(time:.nan), sample(end:80), sample(epoch:2),
      sample(slider:9),sample(focus:7),sample(path:[4]),sample(revision:2),sample(shifted:true)] {
      XCTAssertFalse(initial.matches(other,advance:false))
    }
    XCTAssertFalse(initial.matches(sample(focus:1),advance:false))
    XCTAssertTrue(initial.matches(sample(focus:1),advance:false,afterPress:true))
    XCTAssertFalse(initial.matches(sample(focus:7),advance:false,afterPress:true))
  }
}
#endif
