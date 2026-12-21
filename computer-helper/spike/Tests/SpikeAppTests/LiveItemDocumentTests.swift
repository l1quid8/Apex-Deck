#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore
import XCTest
@testable import SpikeApp

final class LiveItemDocumentTests: XCTestCase {
  let valid = ["action":"open_document","name":"Road Notes.txt","application":"Writer"]

  func testInPlaceChangesDuringRoutingAndSourceReadsPreventDocumentDelivery() throws {
    let fm = FileManager.default
    let root = URL(fileURLWithPath:"/private/tmp",isDirectory:true)
      .appendingPathComponent(UUID().uuidString,isDirectory:true)
    try fm.createDirectory(at:root,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
    defer { try? fm.removeItem(at:root) }
    for phase in ["edit","mode","editor","source","late","newWindow","lostFocus","valid"] {
      let path = root.appendingPathComponent(phase+".txt",isDirectory:false)
      try Data([65]).write(to:path,options:.withoutOverwriting)
      try fm.setAttributes([.posixPermissions:0o600],ofItemAtPath:path.path)
      let location = try XCTUnwrap(LiveItemLocation.read(path))
      let file = try XCTUnwrap(LiveItemFile(location))
      let reference = try XCTUnwrap(file.reference())
      let latch = Latch()
      latch.start()
      latch.setTap(true)
      let epoch = latch.state().0
      latch.beginAction("handoff")
      defer { latch.endAction("handoff") }
      var empty = true, sent = false
      let permit = LiveNativePointer.Permit(number:7,onTime:{ true },recipient:{
        if phase == "edit" {
          do { try Data([65,66]).write(to:path) }
          catch { XCTFail("The test file could not be edited") }
        }
        if phase == "mode" { XCTAssertEqual(chmod(path.path,0o400),0) }
        if phase == "editor" { empty = false }
        XCTAssertEqual(LiveItemLocation.read(path),location)
        return 7
      })
      do {
        try LiveHelperBackend.finalRecipient(permit,id:"handoff",latch:latch,epoch:epoch,
          open:{},front:{true},source:{
            LiveItemOpening.stillReady(file,reference:reference,editor:{empty},source:{
              if phase == "late" { XCTAssertEqual(chmod(path.path,0o400),0) }
              if phase == "newWindow" { empty = false }
              return phase != "source" && LiveItemLocation.read(path) == location
            },focus:{phase != "lostFocus"})
          })
        sent = true
      } catch { XCTAssertNotEqual(phase,"valid") }
      XCTAssertEqual(sent,phase == "valid",phase)
    }
  }

  func testSourceMustHoldAfterBlockingWindowLookupAndBeforeTheFinalUserFence() throws {
    for phase in ["recipient","source","expiry","idle","ok"] {
      let latch = Latch()
      latch.start()
      latch.setTap(true)
      let epoch = latch.state().0
      latch.beginAction("item")
      defer { latch.endAction("item") }
      var events = [String]()
      var ready = true, expires = false, sent = false
      let permit = LiveNativePointer.Permit(number:9,onTime:{ !expires },recipient:{
        events.append("recipient")
        if phase == "recipient" { ready = false }
        return 9
      })
      do {
        try LiveHelperBackend.finalRecipient(permit,id:"item",latch:latch,epoch:epoch,
          open:{},front:{ events.append("front"); return true },source:{
            events.append("source")
            if phase == "source" { latch.invalidate() }
            if phase == "expiry" { expires = true }
            return ready
          },idle:{ events.append("idle"); return phase != "idle" })
        sent = true
      } catch { XCTAssertNotEqual(phase,"ok") }
      XCTAssertEqual(sent,phase == "ok",phase)
      XCTAssertEqual(Array(events.prefix(2)),["recipient","source"],phase)
      if phase == "recipient" { XCTAssertFalse(events.contains("idle")) }
      if phase == "ok" { XCTAssertEqual(events,["recipient","source","idle","front"]) }
    }
  }

  func testNoOtherWindowTransferOrReplayedCompletionCanRecover() {
    let success=LiveItemTransition(source:5,target:8)
    XCTAssertEqual(success.observe(5),.waiting)
    XCTAssertTrue(success.begin())
    XCTAssertFalse(success.begin())
    XCTAssertEqual(success.observe(8),.waiting)
    success.complete(matched:true)
    XCTAssertEqual(success.observe(8),.arrived)
    XCTAssertEqual(success.observe(5),.conflict)
    XCTAssertEqual(success.observe(8),.conflict)
    for pid: pid_t? in [nil,7,8] {
      let early=LiveItemTransition(source:5,target:8)
      XCTAssertEqual(early.observe(pid),.conflict)
      XCTAssertFalse(early.begin())
    }
    let background=LiveItemTransition(source:5,target:8)
    XCTAssertTrue(background.begin())
    background.complete(matched:true)
    XCTAssertEqual(background.observe(5),.waiting)
    XCTAssertEqual(background.observe(7),.conflict)
    XCTAssertEqual(background.observe(8),.conflict)
    for results in [[false],[false,true],[true,true]] {
      let wrong=LiveItemTransition(source:5,target:8)
      XCTAssertTrue(wrong.begin())
      for result in results { wrong.complete(matched:result) }
      XCTAssertEqual(wrong.observe(8),.conflict)
    }
  }

  func testExplicitDestinationAndNoAmbientAuthority() throws {
    let request = try XCTUnwrap(LiveItemRequest(valid))
    XCTAssertEqual(request.application,"Writer")
    XCTAssertEqual(request.action,.openDocument)
    for patch in [["action":"select"],["name":"file:///Books.txt"],["name":"Readme.command"],
      ["name":"Readme.txt.app"],["name":"Readme.rtf"],["name":".env.txt"],["application":""],
      ["application":"Application.app"],["application":"../Editor"],["application":"Editor\n"],
      ["application":"Editor or Writer"],["bundle":"com.example.Editor"],["path":"private/tmp"]] {
      XCTAssertNil(LiveItemRequest(valid.merging(patch){ _,x in x }))
    }
    XCTAssertNil(LiveItemRequest(["action":"open_document","name":"Book.txt"]))
    XCTAssertNil(LiveItemRequest(["action":"open_document","application":"Editor"]))
    XCTAssertNotEqual(request,LiveItemRequest(valid.merging(["application":"Other"]){ _,x in x }))
  }

  func testOnlyExplicitlyRegisteredLocalSystemEditor() {
    let editor:[String:Any] = ["CFBundleTypeRole":"Editor","LSItemContentTypes":["public.plain-text"],
      "LSIsAppleDefaultForType":true,"NSDocumentClass":"Document"]
    XCTAssertTrue(LiveItemEditor.handles([editor]))
    for patch:[String:Any] in [["CFBundleTypeRole":"Viewer"],["LSItemContentTypes":["public.data"]],
        ["LSIsAppleDefaultForType":false],["LSIsAppleDefaultForType":1],["NSDocumentClass":""]] {
      XCTAssertFalse(LiveItemEditor.handles([editor.merging(patch){ _,x in x }]))
    }
    XCTAssertFalse(LiveItemEditor.handles(nil))
    XCTAssertFalse(LiveItemEditor.handles([editor,editor]))
  }

  func testFileReferenceSurvivesRenameButAdmissionRejectsReplacementAndInPlaceChanges() throws {
    let fm = FileManager.default
    let base = URL(fileURLWithPath:"/private/tmp",isDirectory:true).appendingPathComponent(UUID().uuidString,isDirectory:true)
    try fm.createDirectory(at:base,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
    defer { try? fm.removeItem(at:base) }
    let file = base.appendingPathComponent("Reading.txt",isDirectory:false)
    let other = base.appendingPathComponent("Moved.txt",isDirectory:false)
    try Data([65,66,67]).write(to:file,options:.withoutOverwriting)
    try fm.setAttributes([.posixPermissions:0o600],ofItemAtPath:file.path)
    let original = try XCTUnwrap(LiveItemLocation.read(file))
    let binding = try XCTUnwrap(LiveItemFile(original))
    for observed in [other,nil,file.appendingPathComponent("another")] {
      XCTAssertFalse(binding.stillOpen(file,read:{ observed },focused:{ XCTFail(); return true }))
    }
    XCTAssertTrue(binding.stillOpen(file,read:{ file },focused:{ true }))
    XCTAssertFalse(binding.stillOpen(file,read:{ file },focused:{ false }))
    let reference = try XCTUnwrap(binding.reference())
    let bridged = try XCTUnwrap(([reference] as NSArray).firstObject as? NSURL)
    XCTAssertTrue(bridged.isFileReferenceURL())
    XCTAssertEqual(bridged.filePathURL?.path,file.path)
    try fm.moveItem(at:file,to:other)
    try Data([88,89,90]).write(to:file,options:.withoutOverwriting)
    XCTAssertEqual(bridged.filePathURL?.path,other.path)
    XCTAssertFalse(binding.stillOpen(file,read:{ file },focused:{ true }))
    XCTAssertNil(binding.reference())
    XCTAssertNil(LiveItemFile(original))
    let replacement = try XCTUnwrap(LiveItemLocation.read(file))
    let current = try XCTUnwrap(LiveItemFile(replacement))
    try Data([70,71,72,73]).write(to:file)
    XCTAssertNil(current.reference())
    try fm.setAttributes([.posixPermissions:0o700],ofItemAtPath:file.path)
    XCTAssertNil(LiveItemFile(replacement))
    try fm.setAttributes([.posixPermissions:0o600],ofItemAtPath:file.path)
    try fm.setAttributes([.posixPermissions:0o777],ofItemAtPath:base.path)
    XCTAssertNil(LiveItemFile(replacement))
    XCTAssertNil(LiveItemFile(try XCTUnwrap(LiveItemLocation.read(base))))
  }

  func testOnlyOneHandoffAndTwoMatchingTerminalReads() throws {
    typealias T = LiveItemTransfer<Int>
    func run(_ sequence:[T.Reading], interrupt:Int? = nil) throws -> Bool {
      let t=T()
      var inputs=sequence, checks=0, calls=0
      let done=try t.apply(check:{
        checks+=1
        if checks==interrupt {throw Refusal("stopped")}
      },invoke:{calls+=1},read:{inputs.isEmpty ? .pending : inputs.removeFirst()},wait:{})
      XCTAssertTrue(t.sent)
      XCTAssertFalse(t.apply(check:{},invoke:{calls+=1},read:{.verified(1)},wait:{}))
      XCTAssertEqual(calls,1)
      return done
    }
    XCTAssertTrue(try run([.pending,.verified(1),.verified(1)]))
    XCTAssertFalse(try run([]))
    for sequence:[T.Reading] in [[.verified(1)], [.verified(1),.verified(2),.verified(2)],
      [.verified(1),.pending,.verified(1)], [.conflict,.verified(1),.verified(1)]] {
      XCTAssertFalse(try run(sequence))
    }
    XCTAssertThrowsError(try run([.verified(1),.verified(1)],interrupt:5))
    let denied=T()
    XCTAssertThrowsError(try denied.apply(check:{throw Refusal("stopped")},invoke:{XCTFail()},read:{.verified(1)},wait:{}))
    XCTAssertFalse(denied.sent)
    var clock=0.0
    XCTAssertFalse(denied.apply(check:{},invoke:{clock+=4},read:{.verified(1)},now:{clock},wait:{}))
  }
}
#endif
