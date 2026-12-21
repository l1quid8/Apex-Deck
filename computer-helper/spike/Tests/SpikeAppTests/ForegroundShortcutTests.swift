import XCTest
import AppKit
import SpikeCore
@testable import SpikeApp

final class ForegroundShortcutTests: XCTestCase {
  #if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
  func testDocumentReturnOnlyCommitsOneUnmodifiedPairAfterAuthenticationAndPassiveProof() throws {
    let source = try XCTUnwrap(CGEventSource(stateID:.privateState))
    for fault in ["preheld","front","auth","focus","late","modifier","responder","stop","ok"] {
      var front = fault != "front", idle = fault != "preheld"
      var trace = [String]()
      do {
        try Input.sendDocumentReturn(93,source:source,idle:{ code in
          XCTAssertEqual(code,36)
          return idle
        },front:{ front },verify:{
          trace.append("verify")
          if fault == "focus" { throw Refusal("target_changed") }
          if fault == "late" { front = false }
          if fault == "modifier" { idle = false }
        },recipient:{
          trace.append("recipient")
          return fault != "responder"
        },commit:{
          if fault == "stop" { throw Refusal("fence_closed") }
          trace.append("commit")
        },pair:{ pid,down,up,gate in
          trace.append("auth")
          if fault == "auth" { throw Refusal("background_keyboard_auth_unavailable") }
          try SkyLight.deliverPair(pid,down:down,up:up,check:gate,post:{ recipient,event in
            XCTAssertEqual(recipient,93)
            XCTAssertEqual(event.getIntegerValueField(.keyboardEventKeycode),36)
            XCTAssertTrue(event.flags.isEmpty)
            trace.append(event.type == .keyDown ? "down" : "up")
          },hold:{ front = false })
        })
        XCTAssertEqual(fault,"ok")
      } catch { XCTAssertNotEqual(fault,"ok") }
      switch fault {
      case "preheld","front": XCTAssertTrue(trace.isEmpty)
      case "auth": XCTAssertEqual(trace,["auth"])
      case "ok": XCTAssertEqual(trace,["auth","verify","recipient","commit","down","up"])
      case "responder","stop": XCTAssertEqual(trace,["auth","verify","recipient"])
      default: XCTAssertEqual(trace,["auth","verify"],fault)
      }
    }
  }
  #endif

  func testPreheldModifierOrPrimaryKeyAtEitherSourcePreventsTheShortcut() {
    let code = CGKeyCode(17)
    let modifiers: [CGEventFlags] = [.maskShift,.maskAlternate,.maskControl,.maskCommand,.maskSecondaryFn]
    for source: CGEventSourceStateID in [.combinedSessionState,.hidSystemState] {
      for flag in modifiers {
        XCTAssertFalse(Input.keyboardIdle(code,flags:{ $0 == source ? flag : [] },down:{ _,_ in false }))
      }
      XCTAssertFalse(Input.keyboardIdle(code,flags:{ _ in [] },down:{ $0 == source && $1 == code }))
    }
    XCTAssertTrue(Input.keyboardIdle(code,flags:{ _ in .maskAlphaShift },down:{ _,_ in false }))
  }

  func testModifiedKeyStaysWithOneRecipientAndEndsOnItsOwnRelease() throws {
    let source = try XCTUnwrap(CGEventSource(stateID:.privateState))
    let (down,up) = try Input.keyPair(code:17,flags:.maskCommand,source:source,mode:.foreground)
    for stop in ["auth","preheld","focus","fence","late","switched","last","between","none"] {
      var trace = [String]()
      var idle = stop != "preheld"
      var foreground = stop != "focus"
      func record(_ pid: pid_t, _ event: CGEvent) {
        XCTAssertEqual(pid,77)
        if event === down { trace.append("down") }
        else {
          XCTAssertTrue(event === up)
          XCTAssertTrue(event.flags.isEmpty)
          trace.append("up")
        }
      }
      func check(_ step: String) throws {
        if stop == step { throw Refusal("interrupted") }
      }
      do {
        try Input.shortcut(77,down:down,up:up,idle:{ idle },front:{ foreground },beforePost:{
          try check("fence")
          if stop == "late" { idle = false }
          if stop == "switched" { foreground = false }
        },finalCheck:{ try check("last") },pair:{ pid,d,u,gate in
          try check("auth")
          try SkyLight.deliverPair(pid,down:d,up:u,check:gate,post:record,hold:{
            idle = false
            try check("between")
          })
        })
        XCTAssertEqual(stop,"none")
      } catch { XCTAssertNotEqual(stop,"none") }
      XCTAssertEqual(trace,["none","between"].contains(stop) ? ["down","up"] : [],stop)
    }
  }

  func testKeyUpNeverCarriesTheForegroundChord() throws {
    let source = try XCTUnwrap(CGEventSource(stateID:.privateState))
    for shortcut in ["Cmd-T","Cmd-Shift-T","Alt-Right","Control-A","Cmd-LeftBracket","Shift-Return","Fn-F2","Return"] {
      let (code,bits) = try InputRequest.key(shortcut)
      let flags = CGEventFlags(rawValue:bits)
      let (down,up) = try Input.keyPair(code:code,flags:flags,source:source,mode:.foreground)
      XCTAssertEqual(down.type,.keyDown)
      XCTAssertEqual(up.type,.keyUp)
      XCTAssertEqual(down.getIntegerValueField(.keyboardEventKeycode),Int64(code))
      XCTAssertEqual(up.getIntegerValueField(.keyboardEventKeycode),Int64(code))
      XCTAssertEqual(down.flags,flags)
      XCTAssertTrue(up.flags.isEmpty,shortcut)
      let (_,background) = try Input.keyPair(code:code,flags:flags,source:source,mode:.background)
      XCTAssertEqual(background.flags,flags.subtracting(.maskCommand))
    }
  }
}
