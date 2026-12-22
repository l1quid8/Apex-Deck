#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore
import XCTest
@testable import SpikeApp

final class LiveNativePointerTests: XCTestCase {
  typealias Row = LiveClickAt.WindowRow
  let point = CGPoint(x:123,y:456)
  let display = CGRect(x:0,y:0,width:1300,height:800)
  let target = Row(number:59,pid:100,layer:0,alpha:1,frame:CGRect(x:30,y:120,width:800,height:550))
  var surface: Row { Row(number:91,pid:102,layer:23,alpha:1,frame:display) }
  var dock: Row { Row(number:43,pid:101,layer:20,alpha:1,frame:display,passesThrough:true) }

  func accepts(_ rows: [Row], again: [Row]? = nil, appKit: [Int?] = [59,59],
    ax: [Bool] = [true,true], verified: Bool = true, onTime: Bool = true) -> Bool {
    var hits = appKit, owners = ax
    return LiveNativePointer.prove(point:point,display:display,target:target,rows:rows,
      authenticated:{ $0 == self.surface || $0 == self.dock },
      first:{ list in verified ? LiveClickAt.frontWindow(at:self.point,rows:list) : nil },
      recipient:{ p in
        XCTAssertEqual(p,CGPoint(x:123,y:344))
        return hits.isEmpty ? nil : hits.removeFirst()
      },ax:{ !owners.isEmpty && owners.removeFirst() },resample:{ again ?? rows },
      onTime:{ onTime })
  }

  func testRequiresBothRoutesAndAnUnchangedSignedStack() {
    let rows = [surface,dock,target]
    XCTAssertTrue(accepts(rows))
    XCTAssertTrue(accepts([surface,target]))
    XCTAssertFalse(accepts(rows,verified:false))
    XCTAssertFalse(accepts(rows,onTime:false))
    for bad: Int? in [nil,0,17,91] {
      XCTAssertFalse(accepts(rows,appKit:[bad,59]))
      XCTAssertFalse(accepts(rows,appKit:[59,bad]))
    }
    XCTAssertFalse(accepts(rows,ax:[false,true]))
    XCTAssertFalse(accepts(rows,ax:[true,false]))
    XCTAssertFalse(accepts(rows,again:[surface,target]))
    XCTAssertFalse(accepts(rows,again:[target]))
    XCTAssertFalse(accepts([target]))
    XCTAssertFalse(accepts([surface,dock]))
    XCTAssertFalse(accepts([surface,surface,target]))
    XCTAssertFalse(accepts([surface,dock,dock,target]))
    // A second window of the same process is an obstruction too.
    var extra = target
    extra.number += 1
    XCTAssertFalse(accepts([surface,dock,extra,target]))
    XCTAssertFalse(accepts(rows,again:[surface,dock,extra,target]))
    XCTAssertFalse(accepts([extra,surface,dock,target]))
    extra = dock
    extra.pid += 4
    XCTAssertFalse(accepts([surface,extra,target]))
    var moved = target
    moved.frame.origin.x += 1
    XCTAssertFalse(accepts([surface,moved]))
    for change: (inout Row) -> Void in [
      { $0.pid += 1 }, { $0.number = 0 }, { $0.layer += 1 }, { $0.alpha = 0.5 },
      { $0.frame.size.width -= 1 }, { $0.passesThrough = true }, { $0.isOverlay = true }
    ] {
      var wrong = surface
      change(&wrong)
      XCTAssertFalse(accepts([wrong,dock,target]))
      XCTAssertFalse(accepts(rows,again:[wrong,dock,target]))
    }
  }

  func testAnOverlayDuringTheLastAccessibilityReadBlocksThePixel() {
    var top: Int? = 59
    var current = true
    let proof = LiveNativePointer.Permit(number:59,onTime:{ current },recipient:{ top })
    XCTAssertTrue(LiveNativePointer.strictRecipient(proof,systemHit:{ true }))
    XCTAssertFalse(LiveNativePointer.strictRecipient(proof,systemHit:{ false }))
    XCTAssertFalse(LiveNativePointer.strictRecipient(proof,systemHit:{ top=60; return true }))
    top = 59
    XCTAssertFalse(LiveNativePointer.strictRecipient(proof,systemHit:{ top=nil; return true }))
    top = 59
    XCTAssertFalse(LiveNativePointer.strictRecipient(proof,systemHit:{ current=false; return true }))
  }

  func testARecipientFlipDuringFinalControlReadBlocksBeforePosting() throws {
    var window = 59, open = true
    let proof = LiveNativePointer.Permit(number:59,onTime:{ open },recipient:{ window })
    XCTAssertTrue(proof.holds())
    var sent = false
    func post(after check: () -> Void) {
      check()
      guard proof.holds() else { return }
      sent = true
    }
    post { window = 60 }
    XCTAssertFalse(sent)
    post { window = 59; open = false }
    XCTAssertFalse(sent)
    open = true
    let late = LiveNativePointer.Permit(number:59,onTime:{ open },recipient:{ open = false; return 59 })
    XCTAssertFalse(late.holds())
    open = true
    post {}
    XCTAssertTrue(sent)
  }

  func testEarlierOuterReadDeadlineWinsAndCannotBeRenewedByAnInnerCheck() {
    let now = DispatchTime(uptimeNanoseconds:1_000_000_000)
    let early = LiveNativePointer.expiry(start:now,uptime:10,outer:10.012)
    XCTAssertLessThanOrEqual(early,now + .milliseconds(13))
    XCTAssertEqual(LiveNativePointer.expiry(start:now,uptime:10,outer:9),now)
    XCTAssertEqual(LiveNativePointer.expiry(start:now,uptime:10,outer:nil),now + .milliseconds(120))
    XCTAssertEqual(LiveNativePointer.expiry(start:now,uptime:10,outer:12),now + .milliseconds(120))
  }

  func testLeaseOrTapChangeDuringRecipientCheckInvalidatesTheApprovedPress() throws {
    for phase in ["valid","recipient","front","tap","cancel"] {
      let latch = Latch()
      latch.start()
      latch.setTap(true)
      let epoch = latch.state().0
      latch.beginAction("post")
      defer { latch.endAction("post") }
      let proof = LiveNativePointer.Permit(number:59,onTime:{ true },recipient:{
        if phase == "recipient" { latch.invalidate() }
        if phase == "tap" { latch.setTap(false); latch.setTap(true) }
        if phase == "cancel" { latch.cancel("post") }
        return 59
      })
      var sent = false
      do {
        try LiveHelperBackend.finalRecipient(proof,id:"post",latch:latch,epoch:epoch,open:{},front:{
          if phase == "front" { latch.invalidate() }
          return true
        })
        sent = true
      } catch {
        XCTAssertEqual((error as? Refusal)?.code,phase == "cancel" ? "cancelled_or_stopped" : "observation_invalidated")
      }
      XCTAssertEqual(sent,phase == "valid",phase)
    }
  }

  func testIdleReadFollowsTheBlockingRecipientCheckAndPrecedesTheFinalEpochCheck() {
    let latch = Latch()
    latch.start()
    latch.setTap(true)
    var ready = true, seen = [String]()
    let proof = LiveNativePointer.Permit(number:59,onTime:{ true },recipient:{
      seen.append("recipient")
      ready = false
      return 59
    })
    XCTAssertThrowsError(try LiveHelperBackend.finalRecipient(proof,id:"pair",latch:latch,
      epoch:latch.state().0,open:{},front:{ true },idle:{ seen.append("idle"); return ready }))
    XCTAssertEqual(seen,["recipient","idle"])
    XCTAssertThrowsError(try LiveHelperBackend.finalRecipient(proof,id:"pair",latch:latch,
      epoch:latch.state().0,open:{},front:{ true },idle:{ latch.invalidate(); return true }))
  }
}
#endif
