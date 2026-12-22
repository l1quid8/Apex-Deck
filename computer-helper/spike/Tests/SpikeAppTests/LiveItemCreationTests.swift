#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation
import XCTest
@testable import SpikeApp

final class LiveItemCreationTests: XCTestCase {
  private func operation(_ name: String = "Cedar", parent: String = "Work") -> LiveItemRequest? {
    LiveItemRequest(["action":"create_folder","name":name,"source":"folder","parent":parent])
  }

  func testCreationOnlyAcceptsASingleNameInsideAnExplicitCurrentFolder() throws {
    XCTAssertNotNil(operation())
    XCTAssertNotNil(operation("Spring Plan-3"))
    for name in ["","..","X/Y","/tmp/Docs","A:B","A\\B",".hidden","B.app","C "," C","A  B","A…","\u{2066}C","a\nb",
                 "folder.txt",String(repeating:"x",count:101)] {
      XCTAssertNil(operation(name))
    }
    XCTAssertNil(operation("Cedar",parent:"../Old"))
    for proposal in [
      ["action":"create_folder","name":"Cedar"],
      ["action":"create_folder","name":"Cedar","parent":"Work"],
      ["action":"create_folder","name":"Cedar","source":"similar_files"],
      ["action":"create_folder","name":"Cedar","source":"folder","parent":"Work","path":"/tmp"],
      ["action":"create_folder","name":"Cedar","source":"folder","parent":"Work","overwrite":"true"]
    ] { XCTAssertNil(LiveItemRequest(proposal)) }
  }
  private typealias Menu = LiveItemList<Int>
  private let fm = FileManager.default
  private var area: URL!
  private var work: URL { area.appendingPathComponent("Work",isDirectory:true) }
  private var leaf: URL { work.appendingPathComponent("Cedar",isDirectory:true) }

  override func setUpWithError() throws {
    area = URL(fileURLWithPath:"/private/tmp",isDirectory:true)
      .appendingPathComponent(UUID().uuidString,isDirectory:true)
    try fm.createDirectory(at:area,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
    try fm.createDirectory(at:work,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
    try Data("seed".utf8).write(to:work.appendingPathComponent("Index.txt"))
  }

  override func tearDownWithError() throws {
    if let area { try fm.removeItem(at:area) }
  }

  private func sample(_ names: [String] = ["Index.txt"], selection: [Int] = [], win: Int = 1) -> Menu? {
    guard let parent = LiveItemLocation.read(work),
      let volume = try? work.resourceValues(forKeys:[.volumeNameKey]).volumeName else { return nil }
    let frame = CGRect(x:10,y:10,width:420,height:230)
    var rows = [Menu.Row]()
    for (i,name) in names.enumerated() {
      let id = 10*i + 5
      guard let entry = LiveItemLocation.read(work.appendingPathComponent(name,isDirectory:name != "Index.txt"))
        else { return nil }
      let box = CGRect(x:24,y:40+30*i,width:250,height:24)
      rows.append(Menu.Row(row:id,cell:id+1,label:id+2,name:Array(name.utf16),location:entry,
        box:box,field:box.insetBy(dx:4,dy:3)))
    }
    let keys = rows.map(\.row)
    let crumbs = [volume,"private","tmp",area.lastPathComponent,"Work"]
    return Menu(window:win,outline:2,frame:frame,parent:parent,path:crumbs,rows:rows,
      all:keys,visible:keys,selected:selection)
  }

  func testTheOnlyEffectIsOneNewPrivateEmptyDirectory() throws {
    let request = try XCTUnwrap(operation())
    let list = try XCTUnwrap(sample())
    let attempt = LiveFolderCreation(approved:try XCTUnwrap(LiveFolderCreation.proof(request,in:list)))
    XCTAssertNotNil(LiveFolderCreation.proof(request,in:list))
    XCTAssertNil(list.target(request))
    var reads = 0
    let ok = try attempt.perform(request,in:list,authorize:{ XCTAssertTrue($0()) },check:{},seal:{},read:{
      reads += 1
      return reads == 1 ? list : self.sample(["Cedar","Index.txt"])
    },wait:{})
    XCTAssertTrue(ok)
    XCTAssertTrue(attempt.sent)
    XCTAssertEqual(reads,3)
    XCTAssertEqual(try fm.contentsOfDirectory(atPath:work.path).sorted(),["Cedar","Index.txt"])
    XCTAssertEqual(try fm.contentsOfDirectory(atPath:leaf.path),[])
    let attrs = try fm.attributesOfItem(atPath:leaf.path)
    XCTAssertEqual((attrs[.posixPermissions] as? NSNumber)?.intValue,0o700)
    XCTAssertNil(LiveFolderCreation.proof(request,in:list))
    XCTAssertFalse(try XCTUnwrap(sample(["Cedar","Index.txt"])).permitsCreation(XCTUnwrap(operation("cedar"))))
    XCTAssertThrowsError(try attempt.perform(request,in:list,authorize:{ _ in XCTFail() },check:{},seal:{},read:{ nil }))
  }

  func testChangeOfDirectoryIdentityParentOwnerModeOrSelectionPreventsCreation() throws {
    let request = try XCTUnwrap(operation())
    let list = try XCTUnwrap(sample())
    XCTAssertFalse(list.permitsCreation(try XCTUnwrap(operation(parent:"work"))))
    XCTAssertFalse(try XCTUnwrap(sample(selection:[5])).permitsCreation(request))
    try fm.setAttributes([.posixPermissions:0o755],ofItemAtPath:work.path)
    XCTAssertNil(LiveFolderCreation.proof(request,in:list))
    try fm.setAttributes([.posixPermissions:0o700],ofItemAtPath:work.path)
    try fm.setAttributes([.posixPermissions:0o770],ofItemAtPath:area.path)
    XCTAssertNil(LiveFolderCreation.proof(request,in:list))
    try fm.setAttributes([.posixPermissions:0o700],ofItemAtPath:area.path)
    let prior = area.appendingPathComponent("Original",isDirectory:true)
    let attempt = LiveFolderCreation(approved:try XCTUnwrap(LiveFolderCreation.proof(request,in:list)))
    XCTAssertThrowsError(try attempt.perform(request,in:list,authorize:{ current in
      try self.fm.moveItem(at:self.work,to:prior)
      try self.fm.createDirectory(at:self.work,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
      XCTAssertFalse(current())
    },check:{},seal:{},read:{ nil }))
    XCTAssertFalse(attempt.sent)
    XCTAssertFalse(fm.fileExists(atPath:leaf.path))
    XCTAssertFalse(fm.fileExists(atPath:prior.appendingPathComponent("Cedar").path))
    try fm.removeItem(at:work)
    try fm.createSymbolicLink(at:work,withDestinationURL:prior)
    XCTAssertNil(LiveFolderCreation.proof(request,in:list))
  }

  func testStopBeforeDispatchAndExistingLeafNeverAdoptOrOverwrite() throws {
    struct Stop: Error {}
    let request = try XCTUnwrap(operation())
    let list = try XCTUnwrap(sample())
    let stopped = LiveFolderCreation(approved:try XCTUnwrap(LiveFolderCreation.proof(request,in:list)))
    XCTAssertThrowsError(try stopped.perform(request,in:list,authorize:{ current in
      XCTAssertTrue(current())
      throw Stop()
    },check:{},seal:{},read:{ nil }))
    XCTAssertFalse(stopped.sent)
    XCTAssertFalse(fm.fileExists(atPath:leaf.path))
    let raced = LiveFolderCreation(approved:try XCTUnwrap(LiveFolderCreation.proof(request,in:list)))
    var original: LiveItemLocation?
    XCTAssertThrowsError(try raced.perform(request,in:list,authorize:{ current in
      XCTAssertTrue(current())
      try self.fm.createDirectory(at:self.leaf,withIntermediateDirectories:false)
      original = LiveItemLocation.read(self.leaf)
    },check:{},seal:{},read:{ XCTFail(); return nil }))
    XCTAssertNotNil(original)
    XCTAssertEqual(LiveItemLocation.read(leaf),original)
    XCTAssertFalse(raced.sent)
    try fm.removeItem(at:leaf)
    try fm.createSymbolicLink(at:leaf,withDestinationURL:area)
    XCTAssertNil(LiveFolderCreation.proof(request,in:list))
  }

  func testUncertainResultsAreKeptAndNeverRetried() throws {
    struct Stop: Error {}
    let request = try XCTUnwrap(operation())
    let list = try XCTUnwrap(sample())
    for mode in ["stop","different","moved","replaced","occupied","selection","timeout","lost"] {
      let attempt = LiveFolderCreation(approved:try XCTUnwrap(LiveFolderCreation.proof(request,in:list)))
      var reads = 0
      var mutationError: Error?
      let result: Bool
      do {
        result = try attempt.perform(request,in:list,authorize:{ XCTAssertTrue($0()) },check:{
          if mode == "stop" && attempt.sent { throw Stop() }
        },seal:{},read:{
          reads += 1
          if mode == "timeout" { return list }
          if mode == "different" { return self.sample(["Cedar"]) }
          if mode == "moved" { return self.sample(["Cedar","Index.txt"],win:17) }
          if mode == "selection" { return self.sample(["Cedar","Index.txt"],selection:[5]) }
          if mode == "lost" && reads > 1 { return nil }
          let current = self.sample(["Cedar","Index.txt"])
          if reads == 2 {
            do {
              if mode == "replaced" {
                try self.fm.moveItem(at:self.leaf,to:self.area.appendingPathComponent("Elsewhere"))
                try self.fm.createDirectory(at:self.leaf,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
              }
              if mode == "occupied" { try Data("x".utf8).write(to:self.leaf.appendingPathComponent("file")) }
            } catch { mutationError = error }
          }
          return current
        },wait:{})
      } catch is Stop {
        XCTAssertEqual(mode,"stop")
        result = false
      }
      XCTAssertNil(mutationError)
      XCTAssertFalse(result,mode)
      XCTAssertTrue(attempt.sent,mode)
      XCTAssertTrue(fm.fileExists(atPath:leaf.path),mode)
      XCTAssertThrowsError(try attempt.perform(request,in:list,authorize:{ _ in XCTFail() },check:{},seal:{},read:{ nil }))
      try fm.removeItem(at:leaf)
    }
  }

  func testParentMovedAfterTheRoutingCheckPreventsCreation() throws {
    let request = try XCTUnwrap(operation())
    let list = try XCTUnwrap(sample())
    let prior = area.appendingPathComponent("Original",isDirectory:true)
    let attempt = LiveFolderCreation(approved:try XCTUnwrap(LiveFolderCreation.proof(request,in:list)))
    XCTAssertThrowsError(try attempt.perform(request,in:list,authorize:{ current in
      XCTAssertTrue(current())
      try self.fm.moveItem(at:self.work,to:prior)
      try self.fm.createDirectory(at:self.work,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
    },check:{},seal:{},read:{ nil },wait:{}))
    XCTAssertFalse(attempt.sent)
    XCTAssertFalse(fm.fileExists(atPath:leaf.path))
    XCTAssertFalse(fm.fileExists(atPath:prior.appendingPathComponent("Cedar").path))
  }

  func testAnInterveningNamespaceChangeIsNotOneCreation() throws {
    let request = try XCTUnwrap(operation())
    let list = try XCTUnwrap(sample())
    let attempt = LiveFolderCreation(approved:try XCTUnwrap(LiveFolderCreation.proof(request,in:list)))
    var hiddenChange = false
    let ok = try attempt.perform(request,in:list,authorize:{ current in
      XCTAssertTrue(current())
    },check:{
      if attempt.sent && !hiddenChange {
        let other = self.work.appendingPathComponent("Other",isDirectory:true)
        try self.fm.createDirectory(at:other,withIntermediateDirectories:false)
        try self.fm.removeItem(at:other)
        hiddenChange = true
      }
    },seal:{},read:{ self.sample(["Cedar","Index.txt"]) },wait:{})
    XCTAssertTrue(hiddenChange)
    XCTAssertTrue(attempt.sent)
    XCTAssertFalse(ok)
    XCTAssertTrue(fm.fileExists(atPath:leaf.path))
  }

  func testUnchangedListCannotReuseOldDirectoryGenerationAndStopWinsAtTheFinalGate() throws {
    struct Stop: Error {}
    let request = try XCTUnwrap(operation())
    let list = try XCTUnwrap(sample())
    let initial = try XCTUnwrap(LiveFolderCreation.proof(request,in:list))
    let stopped = LiveFolderCreation(approved:initial)
    XCTAssertThrowsError(try stopped.perform(request,in:list,authorize:{ XCTAssertTrue($0()) },
      check:{},seal:{ throw Stop() },read:{ XCTFail(); return nil }))
    XCTAssertFalse(stopped.sent)
    XCTAssertFalse(fm.fileExists(atPath:leaf.path))
    let intermediate = work.appendingPathComponent("Elsewhere",isDirectory:true)
    try fm.createDirectory(at:leaf,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
    try fm.moveItem(at:leaf,to:intermediate)
    try fm.createDirectory(at:leaf,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
    try fm.removeItem(at:intermediate)
    let next = try XCTUnwrap(LiveFolderCreation.proof(try XCTUnwrap(operation("New")),in:list))
    XCTAssertEqual(next.entries,initial.entries+1)
    XCTAssertNotEqual(next,initial.addingOne)
    try fm.removeItem(at:leaf)
    XCTAssertEqual(sample(),list)
    let stale = LiveFolderCreation(approved:initial)
    XCTAssertThrowsError(try stale.perform(request,in:list,authorize:{ _ in XCTFail() },
      check:{},seal:{ XCTFail() },read:{ XCTFail(); return nil }))
    XCTAssertFalse(stale.sent)
    XCTAssertFalse(fm.fileExists(atPath:leaf.path))
    XCTAssertNil(LiveDirectoryRevision(generation:.max,entries:1).addingOne)
    XCTAssertNil(LiveDirectoryRevision(generation:1,entries:.max).addingOne)
  }
}
#endif
