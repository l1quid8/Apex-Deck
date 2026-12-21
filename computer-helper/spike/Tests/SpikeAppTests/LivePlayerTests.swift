#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore
import XCTest
@testable import SpikeApp

final class LivePlayerTests: XCTestCase {
  typealias Player = LivePlayer<Int>
  private let box = CGRect(x:10,y:50,width:80,height:40)
  private func button(_ text: String, description: String? = nil, title: String? = nil,
    value: String? = "", enabled: Bool? = true, role: String = "AXButton", subrole: String = "",
    actions: [String] = ["AXPress"]) -> LivePlayerButton {
    LivePlayerButton(exact:LiveExact(role:role,subrole:subrole,label:text,value:value,enabled:enabled,
      title:title ?? text,description:description ?? text),actions:actions)
  }

  func testOnlyOwnHoverMayExpandTheExactSamePlayerShortcutOnce() {
    for pause in [true,false] {
      let name = pause ? "Pause" : "Play"
      let small = name + " (q)", full = name + " keyboard shortcut q"
      let original = button(small), changed = button(full)
      let state: [String?] = ["AXButton",nil,full,full,"","1"]
      XCTAssertEqual(changed.pressBaseline(state),state)
      XCTAssertNil(original.pressBaseline(state))
      XCTAssertNil(changed.pressBaseline(nil))
      XCTAssertNil(changed.pressBaseline(Array(state.dropLast())))
      for i in state.indices {
        var next = state
        next[i] = i == 1 ? "AXSecureTextField" : nil
        XCTAssertNil(changed.pressBaseline(next))
      }
      XCTAssertTrue(original.holds(original,pause:pause,afterHover:false))
      XCTAssertFalse(original.holds(changed,pause:pause,afterHover:false))
      XCTAssertTrue(original.holds(changed,pause:pause,afterHover:true))
      XCTAssertFalse(original.holds(changed,pause:!pause,afterHover:true))
      XCTAssertFalse(changed.holds(original,pause:pause,afterHover:true))
      XCTAssertFalse(changed.holds(original,pause:pause,afterHover:false))
      for unexpected in [button(full,description:small),button(full,title:small),button(full,title:""),
        button(full,value:"other"),button(full,value:nil),button(full,enabled:false),button(full,enabled:nil),
        button(full,role:"AXLink"),button(full,subrole:"AXSecureTextField"),
        button(full,actions:[]),button(full,actions:["AXPress","AXShowMenu"]),
        button(name + " keyboard shortcut p"),button(full + " "),button(full.uppercased()),button(full + "\n"),
        button(name + "  keyboard shortcut q"),button(name + " keyboard shortcut ɋ")] {
        XCTAssertFalse(original.holds(unexpected,pause:pause,afterHover:true))
      }
      XCTAssertFalse(button(small,title:"").holds(changed,pause:pause,afterHover:true))
      XCTAssertFalse(button(name + " (1)").holds(button(name + " keyboard shortcut 1"),pause:pause,afterHover:true))
      XCTAssertFalse(button(name + " (Q)").holds(button(name + " keyboard shortcut Q"),pause:pause,afterHover:true))
    }
  }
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
      focus: Int = 8, path: [Int] = [3,4], revision: UInt32 = 1, shifted: Bool = false,
      control: LivePlayerButton? = nil) -> Player {
      let page = LiveWebProof.Page(URL(string:"https://example.org/video"),revision:revision)!
      return Player(window:5,frame:box,document:6,page:page,bounds:box,focus:focus,epoch:epoch,
        button:1,buttonFrame:shifted ? box.offsetBy(dx:1,dy:0) : box,control:control ?? button("Play (q)"),
        slider:slider,sliderFrame:box,
        groups:path,playerFrame:box,playerName:[65],duration:end,position:time)
    }
    for fault in ["ok","frozen","rewind","seek","stale","identity","duration","stop","late","lost","pause"] {
      var clock = 0.0, count = 0
      let motion = Player.confirmPlayback(expected:60,open:{ fault != "stop" || count < 2 },read:{
        count += 1
        if fault == "late" { clock += 6 }
        if fault == "lost" && count == 2 { return nil }
        let time = fault == "frozen" ? 4.0 : fault == "rewind" ? Double(50-count) :
          fault == "seek" ? Double(count*4) : Double(count)*0.20
        return sample(time:time,end:fault=="duration" ? 42 : 60,
          epoch:fault=="stale" && count>1 ? 3 : 1,slider:fault=="identity" && count>1 ? 7 : 2,
          control:button(fault=="pause" ? "Play (q)" : "Pause (q)"))
      },now:{ clock },wait:{ clock += $0 })
      XCTAssertEqual(motion,fault=="ok",fault)
    }
    let initial = sample()
    let expanded = button("Play keyboard shortcut q")
    // The hidden reading cannot authorize a click or prove motion. A
    // separate move can expose a fresh clock for a later, new approval.
    XCTAssertTrue(initial.needsReveal)
    XCTAssertFalse(sample(time:10.5).needsReveal)
    XCTAssertFalse(sample(control:expanded).needsReveal)
    XCTAssertFalse(sample(control:button("Pause (q)")).needsReveal)
    for fault in ["ok","same","noHint","fraction","rewind","seek","expired","closed","lost","late",
      "newAction","newSlider","focus","moved","epoch","hint","page","duration","player"] {
      var time=0.0, count=0
      let exposed = initial.revealed(open:{ fault != "closed" || time < 0.35 },read:{
        count += 1
        switch fault {
        case "expired": time += 3
        case "lost": return nil
        case "same": return initial
        case "noHint": return sample(time:21)
        case "fraction": return sample(time:21.1,control:expanded)
        case "rewind": return sample(time:8,control:expanded)
        default: break
        }
        if count > 1 {
          switch fault {
          case "seek": return sample(time:22,control:expanded)
          case "late": time += 3
          case "newAction": return sample(time:21,control:button("Play keyboard shortcut q",actions:["AXPress","AXOpen"]))
          case "newSlider": return sample(time:21,slider:4,control:expanded)
          case "focus": return sample(time:21,focus:7,control:expanded)
          case "moved": return sample(time:21,shifted:true,control:expanded)
          case "epoch": return sample(time:21,epoch:2,control:expanded)
          case "hint": return sample(time:21,control:button("Play keyboard shortcut r"))
          case "page": return sample(time:21,revision:2,control:expanded)
          case "duration": return sample(time:21,end:61,control:expanded)
          case "player": return sample(time:21,path:[3,5],control:expanded)
          default: break
          }
        }
        return sample(time:21,control:expanded)
      },now:{ time },wait:{ time += $0 })
      XCTAssertEqual(exposed != nil,["ok","same"].contains(fault),fault)
      if let exposed {
        XCTAssertGreaterThanOrEqual(time,1.1)
        XCTAssertGreaterThanOrEqual(count,3)
        XCTAssertTrue(exposed.stationary(exposed))
        XCTAssertFalse(exposed.stationary(sample(time:22,control:expanded)))
        XCTAssertFalse(exposed.stationary(sample(time:21,control:button("Play (x)"))))
      }
    }
    for failure in ["none","static","noHint","large","fraction","rewind","seek","expiry","cancel",
      "revert","newAction","newSlider","focus","shift","newEpoch"] {
      var elapsed = 0.0, reads = 0
      let landed = initial.paused(since:10,open:{ failure != "cancel" || elapsed < 0.4 },read:{
        reads += 1
        if failure == "expiry" { elapsed += 3 }
        if failure == "noHint" { return sample(time:11) }
        if failure == "large" { return sample(time:17,control:expanded) }
        if failure == "fraction" { return sample(time:10.5,control:expanded) }
        if failure == "rewind" { return sample(time:9,control:expanded) }
        if failure == "static" { return sample(control:expanded) }
        if reads >= 2 {
          switch failure {
          case "seek": return sample(time:12,control:expanded)
          case "revert": return sample(time:11)
          case "newAction": return sample(time:11,control:button("Play keyboard shortcut q",actions:["AXPress","AXOpen"]))
          case "newSlider": return sample(time:11,slider:9,control:expanded)
          case "focus": return sample(time:11,focus:1,control:expanded)
          case "shift": return sample(time:11,shifted:true,control:expanded)
          case "newEpoch": return sample(time:11,epoch:2,control:expanded)
          default: break
          }
        }
        return sample(time:11,control:expanded)
      },now:{ elapsed },wait:{ elapsed += $0 })
      XCTAssertEqual(landed != nil,["none","static"].contains(failure),failure)
      if failure == "none" {
        XCTAssertGreaterThanOrEqual(elapsed,1.1)
        XCTAssertGreaterThanOrEqual(reads,3)
        XCTAssertEqual(landed?.position,11)
      }
    }
    var time = 0.0
    XCTAssertNotNil(initial.paused(since:10,open:{true},read:{initial},now:{time},wait:{ time += $0 }))
    XCTAssertGreaterThanOrEqual(time,1.1)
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
      for mode in ["ok","wrongMotion","lost","switched","cancelled","restart","end","changedFocus","stalledRead",
        "oneJump","renamed"] {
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
          if mode == "oneJump" { return sample(time:11,focus:1) }
          if mode == "renamed" { return sample(time:pause ? 10 : Double(10+count),focus:1,control:button("Play (h)")) }
          let moving = pause == (mode == "wrongMotion")
          return sample(time:moving && clock >= 0.4 ? (clock >= 1.4 ? 12 : 11) : 10,focus:1)
        },now:{clock},wait:{ clock += $0 })
        XCTAssertEqual(ok,mode=="ok","\(pause) \(mode)")
        if ok { XCTAssertGreaterThanOrEqual(clock,pause ? 1.1 : 0.4) }
      }
    }
    for mode in ["advances","firstJumpOnly","withdrawn","differentKey","lost","rewind"] {
      let hidden = sample(control:button("Pause (j)"))
      var clock = 0.0, reads = 0
      let result = hidden.waitForMotion(since:10,open:{true},read:{
        reads += 1
        if reads > 1 {
          if mode == "lost" { return nil }
          if mode == "withdrawn" { return sample(time:17,control:hidden.control) }
          if mode == "differentKey" { return sample(time:17,control:button("Pause keyboard shortcut l")) }
          if mode == "rewind" { return sample(time:14,control:button("Pause keyboard shortcut j")) }
        }
        return sample(time:mode == "advances" && clock >= 0.4 ? 17 : 16,control:button("Pause keyboard shortcut j"))
      },now:{clock},wait:{ clock += $0 })
      XCTAssertEqual(result != nil,mode == "advances",mode)
      if mode == "advances" { XCTAssertEqual(result?.position,17) }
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
