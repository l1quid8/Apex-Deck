#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore
import XCTest
@testable import SpikeApp

final class LiveItemTests: XCTestCase {
  func testFinderPublicationSeparatesMissingEvidenceFromConflict() {
    func state(_ active: Int? = 2, _ control: Int? = 22, _ owner: Int? = 2,
      _ role: String? = "AXOutline", _ name: String? = "Hill", _ id: CGWindowID? = 24,
      _ frame: CGRect? = CGRect(x:1,y:2,width:300,height:240)) -> LiveItemReader.Publication {
      LiveItemReader.publication(source:1,outline:11,sourceID:23,destination:2,
        active:active,control:control,owner:owner,role:role,expected:Array("Hill".utf16),
        title:name,id:id,frame:frame)
    }
    XCTAssertEqual(state(),.ready)
    XCTAssertEqual(state(1,11,1),.pending)
    XCTAssertEqual(state(nil,nil,nil,nil,nil,nil,nil),.pending)
    XCTAssertEqual(state(2,22,2,"AXOutline",nil),.pending)
    XCTAssertEqual(state(2,22,2,"AXOutline","Hill",nil),.pending)
    XCTAssertEqual(state(2,22,2,"AXOutline","Hill",24,nil),.pending)
    XCTAssertEqual(state(2,22,2,"AXTextField",nil,nil,nil),.conflict)
    XCTAssertEqual(state(1,12,1),.conflict)
    XCTAssertEqual(state(2,11,1),.conflict)
    XCTAssertEqual(state(3,22,2),.conflict)
    XCTAssertEqual(state(2,22,3),.conflict)
    XCTAssertEqual(state(2,22,2,"AXOutline","Hill",23),.conflict)
    XCTAssertEqual(state(nil,nil,nil,nil,"Other"),.conflict)
    XCTAssertTrue(LiveItemReader.held(41,source:[41],destination:[]))
    XCTAssertFalse(LiveItemReader.held(41,source:[42],destination:[]))
    XCTAssertFalse(LiveItemReader.held(41,source:[41],destination:[9]))
    XCTAssertFalse(LiveItemReader.held(41,source:nil,destination:[]))
  }

  func testAnUnknownRoleInsideTheWindowCannotBeTheCollapsedStatusStrip() {
    let window = CGRect(x:12,y:32,width:640,height:410)
    let box = CGRect(x:12,y:442,width:640,height:28)
    let child = CGRect(x:250,y:446,width:122,height:16)
    XCTAssertTrue(LiveItemReader.collapsed(box,child:child,window:window))
    for changed in [box.offsetBy(dx:0,dy:-1),box.offsetBy(dx:0,dy:1),box.insetBy(dx:1,dy:0),
      CGRect(x:12,y:442,width:640,height:400)] {
      XCTAssertFalse(LiveItemReader.collapsed(changed,child:child,window:window))
    }
    XCTAssertFalse(LiveItemReader.collapsed(box,child:child.offsetBy(dx:0,dy:-16),window:window))
  }

  func testOnlyOneLiteralAndOneOperation() {
    for action in ["select","open_folder"] {
      for name in ["Travel file.txt","My Notes","Été","Map_v2 (2).pdf"] {
        XCTAssertNotNil(LiveItemRequest(["name":name,"action":action]))
      }
      for name in ["",".","/tmp","../test","notes/old","file:one","x\\y","..","end."," foo","two\nthree",
                   "folder…","notes\u{202e}pdf","x\u{0000}","one;open","../Users","~user",
                   String(repeating:"a",count:101)] {
        XCTAssertNil(LiveItemRequest(["name":name,"action":action]))
      }
      XCTAssertNil(LiveItemRequest(["name":"book","action":action,"path":"/tmp"]))
    }
    XCTAssertNil(LiveItemRequest(["name":"book","action":"open"]))
    XCTAssertNotEqual(LiveItemRequest(["action":"select","name":"Cafe\u{301}"]),
                      LiveItemRequest(["action":"select","name":"Café"]))
  }

  func testNoOpaqueRedirectedOrUnrelatedLocations() {
    for address in ["file://host/Users/a","file:///Users/a?b","file:///Users/a#fragment",
       "file:///Users/x/%2E%2E/a","file:///Users/x%2fy","file:///Users//x","file:///Volumes/Other/x",
       "file:///Users/a/Library/CloudStorage/Books", "file:///Users/.tmp", "https://site.test/Users/a"] {
      XCTAssertNil(LiveItemLocation.localPath(URL(string:address)!),address)
    }
  }

  func testOneExactItemAndTwoMatchingResultsWithoutReplay() throws {
    typealias List = LiveItemList<Int>
    let volume = try XCTUnwrap(URL(fileURLWithPath:"/").resourceValues(forKeys:[.volumeNameKey]).volumeName)
    func location(_ names: [String], _ directory: Bool, last: Int = 0) -> LiveItemLocation {
      let chain = names.indices.map { i in
        LiveItemLocation.Identity(volume:1,inode:ino_t(i+1+(i==names.count-1 ? last : 0)),birth:5,nanos:6)
      }
      return LiveItemLocation(path:Array(("/"+names.joined(separator:"/")).utf8),
        parts:names.map{Array($0.utf16)},chain:chain,directory:directory)
    }
    let parts = ["Users","Owner","Places"]
    let parent = location(parts,true)
    let label = "Coast"
    let pick = try XCTUnwrap(LiveItemRequest(["action":"select","name":label]))
    let open = try XCTUnwrap(LiveItemRequest(["action":"open_folder","name":label]))
    let folder = location(parts+[label],true,last:21)
    let text = location(parts+["Coast.txt"],false,last:22)
    let frame = CGRect(x:40,y:10,width:460,height:340)
    func row(_ id: Int, _ name: String, _ file: LiveItemLocation, y: CGFloat) -> List.Row {
      List.Row(row:id,cell:id+1,label:id+2,name:Array(name.utf16),location:file,
        box:CGRect(x:41,y:y,width:458,height:20),field:CGRect(x:65,y:y+1,width:98,height:18))
    }
    let first = row(41,label,folder,y:75), second = row(51,"Coast.txt",text,y:95)
    func read(_ rows: [List.Row], selected: [Int] = [], all: [Int] = [41,51], visible: [Int] = [41,51],
      window: Int = 1, outline: Int = 2, path: [String]? = nil) -> List? {
      List(window:window,outline:outline,frame:frame,parent:parent,path:path ?? [volume]+parts,
        rows:rows,all:all,visible:visible,selected:selected)
    }
    let main = [first,second]
    let before = try XCTUnwrap(read(main))
    let result = try XCTUnwrap(read(main,selected:[41],path:[volume]+parts+[label]))
    let file = try XCTUnwrap(LiveItemRequest(["action":"open_folder","name":"Coast.txt"]))
    XCTAssertNil(before.target(file))
    XCTAssertEqual(before.target(open),0)
    XCTAssertNil(result.target(pick))
    XCTAssertNil(read(main,selected:[41,51]))
    XCTAssertNil(read(main,selected:[61]))
    XCTAssertNil(read(main,all:[41,51,61]))
    XCTAssertNil(read(main,visible:[41]))
    XCTAssertNil(read(main,path:[volume,"Users","Other","Places"]))
    XCTAssertNil(read([first,row(51,"Coast",text,y:95)]))
    XCTAssertNil(read([first,row(51,"Coast.txt",location(["Users","Other","Places","Coast.txt"],false,last:22),y:95)]))
    XCTAssertNil(read([first,row(51,"coast",location(parts+["coast"],false,last:22),y:95)]))
    XCTAssertNil(read([first,row(51,"Coast.txt",text,y:87)]))
    let rebound = row(41,label,location(parts+[label],true,last:25),y:75)
    for wrong in [read(main,selected:[51]),read(main,selected:[41],window:4),read(main,selected:[41],outline:3),
        read([rebound,second],selected:[41])] {
      XCTAssertFalse(before.matches(try XCTUnwrap(wrong),for:pick))
    }
    let opened = try XCTUnwrap(List(window:1,outline:4,frame:frame,parent:folder,path:[volume]+parts+[label],
      rows:[],all:[],visible:[],selected:[]))
    XCTAssertTrue(before.matches(opened,for:open))
    XCTAssertFalse(before.matches(result,for:open))
    XCTAssertFalse(before.matches(opened,for:pick))

    let other = try XCTUnwrap(List(window:8,outline:9,frame:frame,parent:folder,path:[volume]+parts+[label],
      rows:[],all:[],visible:[],selected:[]))
    let replaced = try XCTUnwrap(List(window:8,outline:9,frame:frame,parent:rebound.location,
      path:[volume]+parts+[label],rows:[],all:[],visible:[],selected:[]))
    let wrongRow = try XCTUnwrap(read(main,selected:[51]))
    let newSource = try XCTUnwrap(read([rebound,second],selected:[41]))
    typealias Effect = List.Effect
    let desired = Effect.pair(source:result,destination:other,id:11)
    func verify(_ inputs: [Effect?], _ reply: AXError = .attributeUnsupported,
      _ request: LiveItemRequest? = nil) -> Bool {
      var reads = inputs
      return before.confirmEffect(request ?? open,sourceID:10,reply:reply,check:{},
        read:{ reads.isEmpty ? nil : reads.removeFirst() },wait:{})
    }
    XCTAssertTrue(verify([.single(before),nil,.single(result),desired,desired]))
    XCTAssertTrue(verify([desired,desired],.success))
    XCTAssertTrue(verify([.single(opened),.single(opened)],.success))
    XCTAssertFalse(verify([.single(opened),.single(opened)]))
    XCTAssertFalse(verify([desired,desired],.attributeUnsupported,pick))
    XCTAssertFalse(verify([.single(result),.single(result)],.attributeUnsupported,pick))
    for status: AXError in [.actionUnsupported,.apiDisabled,.cannotComplete,.illegalArgument,.failure,.invalidUIElement] {
      XCTAssertFalse(verify([desired,desired],status))
    }
    for wrong: Effect in [
      .conflict, .pair(source:result,destination:opened,id:11),
      .pair(source:result,destination:other,id:10), .pair(source:result,destination:other,id:0),
      .pair(source:result,destination:replaced,id:11), .pair(source:wrongRow,destination:other,id:11),
      .pair(source:before,destination:other,id:11), .pair(source:newSource,destination:other,id:11)
    ] {
      XCTAssertFalse(verify([wrong,desired,desired]))
      XCTAssertFalse(verify([wrong,wrong],.success))
    }
    XCTAssertFalse(verify([desired,nil,desired,desired]))
    XCTAssertFalse(verify([desired,.pair(source:result,destination:other,id:12)]))
    XCTAssertFalse(verify([desired]))
    var stopped = 0
    XCTAssertThrowsError(try before.confirmEffect(open,sourceID:10,reply:.attributeUnsupported,check:{
      stopped += 1
      if stopped == 4 { throw Refusal("stop") }
    },read:{ desired },wait:{}))
    let attempt = LiveItemAttempt()
    var sent = 0
    XCTAssertEqual(try attempt.invoke(check:{},{ sent += 1; return .attributeUnsupported }),.attributeUnsupported)
    XCTAssertTrue(attempt.sent)
    XCTAssertThrowsError(try attempt.invoke(check:{},{ sent += 1; return .success }))
    XCTAssertEqual(sent,1)
    let early = LiveItemAttempt()
    XCTAssertThrowsError(try early.invoke(check:{ throw Refusal("stop") },{ sent += 1; return .success }))
    XCTAssertFalse(early.sent)
    XCTAssertEqual(sent,1)
    var series: [List?] = [before,nil,result,result]
    func next() -> List? { series.isEmpty ? nil : series.removeFirst() }
    func sample() -> Effect? { next().map(Effect.single) }
    XCTAssertTrue(before.confirmEffect(pick,sourceID:10,reply:.success,check:{},read:sample,wait:{}))
    series = [result,nil,result]
    XCTAssertFalse(before.confirmEffect(pick,sourceID:10,reply:.success,check:{},read:sample,wait:{}))
    series = [opened,opened]
    XCTAssertTrue(before.confirmEffect(open,sourceID:10,reply:.success,check:{},read:sample,wait:{}))
    series = [result,result]
    var checks = 0
    XCTAssertThrowsError(try before.confirmEffect(pick,sourceID:10,reply:.success,check:{
      checks += 1
      if checks == 4 { throw Refusal("cancelled") }
    },read:sample,wait:{}))
    var clock = 0.0
    XCTAssertFalse(before.confirmEffect(pick,sourceID:10,reply:.success,check:{},
      read:{ clock += 0.85; return .single(result) },now:{ clock },wait:{}))
  }

  func testScopedSelectionRequiresTheSameVisibleMatchingFileAndUniqueTarget() throws {
    typealias List = LiveItemList<Int>
    let volume = try XCTUnwrap(URL(fileURLWithPath:"/").resourceValues(forKeys:[.volumeNameKey]).volumeName)
    let parts = ["Users","Owner","Tides"]
    func location(_ names: [String], _ directory: Bool, id: Int) -> LiveItemLocation {
      LiveItemLocation(path:Array(("/"+names.joined(separator:"/")).utf8),parts:names.map { Array($0.utf16) },
        chain:names.indices.map { LiveItemLocation.Identity(volume:1,
          inode:ino_t($0 == names.count-1 ? id : $0+1),birth:4,nanos:6) },directory:directory)
    }
    let base = location(parts,true,id:3)
    func read(_ name: String, _ other: String, peerID: Int = 7, folder: Bool = false, hidden: Bool = false,
      selected: [Int] = []) -> List? {
      func row(_ key: Int, _ text: String, _ directory: Bool, _ inode: Int, _ y: Int) -> List.Row {
        List.Row(row:key,cell:key+1,label:key+2,name:Array(text.utf16),
          location:location(parts+[text],directory,id:inode),box:CGRect(x:40,y:y,width:400,height:20),
          field:CGRect(x:60,y:y+1,width:265,height:18))
      }
      return List(window:1,outline:2,frame:CGRect(x:0,y:0,width:500,height:400),
        parent:base,path:[volume]+parts+(selected.isEmpty ? [] : [name]),
        rows:[row(41,name,false,6,80),row(51,other,folder,peerID,101)],
        all:[41,51],visible:hidden ? [41] : [41,51],selected:selected)
    }
    let name = "Lake Map.pdf", peer = "Lake Map Copy.pdf"
    let exact = try XCTUnwrap(LiveItemRequest(["action":"select","name":name,"source":"similar_files"]))
    let named = try XCTUnwrap(LiveItemRequest(["action":"select","name":name,"source":"folder","parent":"Tides"]))
    let other = try XCTUnwrap(LiveItemRequest(["action":"select","name":name,"source":"folder","parent":"tides"]))
    let list = try XCTUnwrap(read(name,peer))
    XCTAssertEqual(list.target(named),0)
    XCTAssertNil(list.target(other))
    XCTAssertEqual(list.target(exact),0)
    for fault in ["none","changed","swapped","missing","covered","newpeer","hidden"] {
      let current: List?
      switch fault {
      case "changed": current = read(name,peer,peerID:334)
      case "swapped": current = read(peer,name)
      case "missing": current = nil
      case "newpeer": current = read(name,"Lake.pdf")
      default: current = list
      }
      let exempt = fault == "covered" ? [list.rows[1].field] : []
      var inspected = [Int]()
      var state = list as List?
      let ready = list.sourceHolds(exact,exempt:exempt,visible:{ witness in
        inspected.append(witness.row)
        // The peer handle survives a rename while the second hit is pending.
        if witness.row == 41 { state = current }
        return fault != "hidden"
      },resolve:{ row in state?.rows.first(where:{ $0.row == row.row }) })
      XCTAssertEqual(ready,fault == "none",fault)
      XCTAssertEqual(inspected,fault == "covered" ? [] : fault == "hidden" ? [51] : [51,41],fault)
    }
    XCTAssertNil(read(peer,"Lake.pdf")?.target(exact))
    XCTAssertNil(read(name,peer,peerID:6))
    XCTAssertNil(read(name,peer,hidden:true))
    XCTAssertNil(read(name,peer,folder:true)?.target(exact))
    XCTAssertEqual(read(name,"Lake.pdf")?.target(exact),0)
    for wrong in ["Lake Map","Lake Maps.PDF","Lake Map.txt","New Lake Map.pdf","Archive.pdf","Lake…pdf",
                  "lake Map Copy.pdf","Lake Map.pdf.zip","Lake Mapﬁle.docx","Lake Map… .pdf"] {
      XCTAssertNil(read(name,wrong)?.target(exact),wrong)
    }
    XCTAssertTrue(list.matches(try XCTUnwrap(read(name,peer,selected:[41])),for:exact))
    XCTAssertFalse(list.matches(try XCTUnwrap(read(name,peer,peerID:9,selected:[41])),for:exact))
    XCTAssertFalse(list.matches(try XCTUnwrap(read(name,"Lake.pdf",selected:[41])),for:exact))
    let unicode = try XCTUnwrap(LiveItemRequest(["action":"select","name":"Café.pdf","source":"similar_files"]))
    XCTAssertNil(read("Café.pdf","Cafe\u{301} News.pdf")?.target(unicode))
    for wire in [
      ["action":"select","name":name,"source":"folder"],
      ["action":"open_folder","name":"Docs","source":"similar_files"],
      ["action":"select","name":name,"source":"similar_files","parent":"Tides"],
      ["action":"select","name":name,"source":"folder","parent":"../Tides"],
      ["action":"select","name":name,"source":"folder","parent":"Tides","path":"/"],
      ["action":"select","name":name,"source":"results"],
      ["action":"open_document","name":"Sea.txt","source":"folder","application":"Writer"],
    ] { XCTAssertNil(LiveItemRequest(wire)) }
  }

  func testFullLocalIdentityAndPathBarRequired() throws {
    let fm = FileManager.default
    let dir = URL(fileURLWithPath:"/private/tmp",isDirectory:true).appendingPathComponent(UUID().uuidString,isDirectory:true)
    try fm.createDirectory(at:dir,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
    defer { try? fm.removeItem(at:dir) }
    let folder = dir.appendingPathComponent("Maps",isDirectory:true)
    let source = dir.appendingPathComponent("Cliff.txt",isDirectory:false)
    try fm.createDirectory(at:folder,withIntermediateDirectories:false)
    try Data().write(to:source)
    let parent = try XCTUnwrap(LiveItemLocation.read(dir))
    let child = try XCTUnwrap(LiveItemLocation.read(source))
    let destination = try XCTUnwrap(LiveItemLocation.read(folder))
    XCTAssertTrue(child.child(of:parent))
    XCTAssertTrue(destination.child(of:parent))
    XCTAssertFalse(child.child(of:destination))
    XCTAssertFalse(child.directory)
    XCTAssertTrue(destination.directory)
    let nested = folder.appendingPathComponent("Maps",isDirectory:true)
    try fm.createDirectory(at:nested,withIntermediateDirectories:false)
    let selectedFolder = try XCTUnwrap(LiveItemLocation.read(nested))
    XCTAssertTrue(LiveItemReader.includesSelection("Maps",lastItem:selectedFolder,selection:selectedFolder))
    XCTAssertFalse(LiveItemReader.includesSelection("Maps",lastItem:destination,selection:selectedFolder))
    XCTAssertFalse(LiveItemReader.includesSelection("Coast",lastItem:destination,selection:selectedFolder))
    XCTAssertFalse(LiveItemReader.includesSelection("Coast",lastItem:selectedFolder,selection:selectedFolder))
    let volume = try XCTUnwrap(URL(fileURLWithPath:"/").resourceValues(forKeys:[.volumeNameKey]).volumeName)
    let labels = [volume,"private","tmp",dir.lastPathComponent]
    XCTAssertTrue(parent.shows(labels))
    XCTAssertTrue(parent.shows(labels+["Cliff.txt"],selected:Array("Cliff.txt".utf16)))
    XCTAssertFalse(parent.shows(labels+["Cliff.txt"]))
    XCTAssertFalse(parent.shows([volume,dir.lastPathComponent]))
    XCTAssertFalse(parent.shows(["Unknown"]+Array(labels.dropFirst())))
    XCTAssertFalse(destination.shows(labels))
    let alias = dir.appendingPathComponent("Alias",isDirectory:true)
    try fm.createSymbolicLink(at:alias,withDestinationURL:folder)
    XCTAssertNil(LiveItemLocation.read(alias))
    let second = dir.appendingPathComponent("Second.txt",isDirectory:false)
    try fm.linkItem(at:source,to:second)
    XCTAssertNil(LiveItemLocation.read(source))
    try fm.removeItem(at:source)
    try Data().write(to:source)
    XCTAssertNotEqual(child,try XCTUnwrap(LiveItemLocation.read(source)))
    let moved = dir.appendingPathComponent("Old",isDirectory:true)
    try fm.moveItem(at:folder,to:moved)
    try fm.createDirectory(at:folder,withIntermediateDirectories:false)
    XCTAssertNotEqual(destination,try XCTUnwrap(LiveItemLocation.read(folder)))
  }
}
#endif
