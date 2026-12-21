#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore
import XCTest
@testable import SpikeApp

final class LiveItemTests: XCTestCase {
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
    var series: [List?] = [before,nil,result,result]
    func next() -> List? { series.isEmpty ? nil : series.removeFirst() }
    XCTAssertTrue(before.confirm(pick,check:{},read:next,wait:{}))
    series = [result,nil,result]
    XCTAssertFalse(before.confirm(pick,check:{},read:next,wait:{}))
    series = [opened,opened]
    XCTAssertTrue(before.confirm(open,check:{},read:next,wait:{}))
    series = [result,result]
    var checks = 0
    XCTAssertThrowsError(try before.confirm(pick,check:{
      checks += 1
      if checks == 4 { throw Refusal("cancelled") }
    },read:next,wait:{}))
    var clock = 0.0
    XCTAssertFalse(before.confirm(pick,check:{},read:{ clock += 0.85; return result },now:{ clock },wait:{}))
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
