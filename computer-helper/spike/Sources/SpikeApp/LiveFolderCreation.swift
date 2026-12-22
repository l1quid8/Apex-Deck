#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation
import Darwin

/// Require support for the local filesystem's write generation and
/// directory entry count. No estimate from timestamps or visible rows.
struct LiveDirectoryRevision: Equatable {
  let generation, entries: UInt32

  var addingOne: Self? {
    guard generation > 0, generation < .max, entries < .max else { return nil }
    return Self(generation:generation+1,entries:entries+1)
  }
}

/// Short-lived handle to the directory proved by a foreground local
/// list. No path comes from the caller, and no file contents are read.
private final class LiveDirectory {
  let fd: CInt
  private static let flags = O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC

  private init?(_ fd: CInt) {
    guard fd >= 0 else { return nil }
    self.fd = fd
  }
  deinit { close(fd) }

  func child(_ name: String) -> LiveDirectory? {
    guard LiveItemRequest.leaf(name) else { return nil }
    return LiveDirectory(openat(fd,name,Self.flags))
  }

  private func noACL() -> Bool {
    if let acl = acl_get_fd_np(fd,ACL_TYPE_EXTENDED) {
      acl_free(UnsafeMutableRawPointer(acl))
      return false
    }
    return errno == ENOENT
  }

  private func pathIs(_ path: [UInt8]) -> Bool {
    var bytes = [CChar](repeating:0,count:Int(MAXPATHLEN))
    guard fcntl(fd,F_GETPATH,&bytes) == 0 else { return false }
    return bytes.prefix(while:{ $0 != 0 }).map { UInt8(bitPattern:$0) } == path
  }

  private func status() -> stat? {
    var info = stat()
    guard fstat(fd,&info) == 0, info.st_mode & S_IFMT == S_IFDIR,
      info.st_flags & UInt32(SF_DATALESS | UF_IMMUTABLE | SF_IMMUTABLE) == 0, noACL()
      else { return nil }
    return info
  }

  private static func identity(_ info: stat) -> LiveItemLocation.Identity {
    .init(volume:info.st_dev,inode:info.st_ino,birth:info.st_birthtimespec.tv_sec,nanos:info.st_birthtimespec.tv_nsec)
  }

  private static func owned(_ info: stat) -> Bool {
    info.st_uid == geteuid() && info.st_mode & 0o7777 == 0o700
      && info.st_flags & UInt32(UF_HIDDEN) == 0
  }

  static func openParent(_ parent: LiveItemLocation) -> LiveDirectory? {
    guard parent.directory, let components = LiveItemLocation.localPath(parent.url),
      components.count == parent.chain.count, components.map({ Array($0.utf16) }) == parent.parts,
      LiveItemLocation.read(parent.url) == parent, let root = LiveDirectory(open("/",flags))
    else { return nil }
    var current = root
    for (i,name) in components.enumerated() {
      guard let next = current.child(name), let info = next.status(), identity(info) == parent.chain[i]
        else { return nil }
      if i == components.count-1 {
        guard owned(info), next.pathIs(parent.path) else { return nil }
      } else {
        // The sole writable system ancestor is the root-owned sticky
        // temporary directory. No ACL or shared subdirectory below it.
        let temporary = i == 1 && components.starts(with:["private","tmp"])
          && info.st_uid == 0 && info.st_mode & S_ISVTX != 0
        guard (info.st_uid == 0 || info.st_uid == geteuid()),
          temporary || info.st_mode & 0o022 == 0 else { return nil }
      }
      current = next
    }
    return current
  }

  func absent(_ name: String) -> Bool {
    var info = stat()
    return fstatat(fd,name,&info,AT_SYMLINK_NOFOLLOW) == -1 && errno == ENOENT
  }

  func sameParent(_ parent: LiveItemLocation) -> Bool {
    guard let info = status(), Self.owned(info), Self.identity(info) == parent.chain.last,
      let latest = Self.openParent(parent), latest.pathIs(parent.path) else { return false }
    return pathIs(parent.path)
  }

  /// Descriptor metadata only. Never enumerate the containing directory.
  func revision() -> LiveDirectoryRevision? {
    var request = attrlist()
    request.bitmapcount = UInt16(ATTR_BIT_MAP_COUNT)
    request.commonattr = attrgroup_t(ATTR_CMN_GEN_COUNT)
    request.dirattr = attrgroup_t(ATTR_DIR_ENTRYCOUNT)
    var record = (UInt32(0),UInt32.max,UInt32.max)
    let result = withUnsafeMutableBytes(of:&record) { bytes in
      fgetattrlist(fd,&request,bytes.baseAddress!,bytes.count,UInt32(FSOPT_ATTR_CMN_EXTENDED))
    }
    guard result == 0, record.0 == 12, record.1 != 0 else { return nil }
    return LiveDirectoryRevision(generation:record.1,entries:record.2)
  }

  /// Last descriptor-only read, after routing checks. A final identity
  /// match binds the operation to the approved inode even if its path
  /// were renamed concurrently with the syscall.
  func ready(_ parent: LiveItemLocation, name: String, expected: LiveDirectoryRevision) -> Bool {
    guard let info = status(), Self.owned(info), Self.identity(info) == parent.chain.last,
      absent(name), revision() == expected else { return false }
    return pathIs(parent.path)
  }

  func verifiedChild(of parent: LiveItemLocation, name: String, started: timespec) -> LiveItemLocation? {
    let path = parent.path + [47] + Array(name.utf8)
    guard let info = status(), Self.owned(info), info.st_dev == parent.chain.last?.volume,
      (info.st_birthtimespec.tv_sec,info.st_birthtimespec.tv_nsec) >= (started.tv_sec,started.tv_nsec),
      pathIs(path), revision() == LiveDirectoryRevision(generation:1,entries:0), let entry = LiveItemLocation.read(parent.url.appendingPathComponent(name,isDirectory:true)),
      entry.directory, entry.child(of:parent), entry.path == path, entry.chain.last == Self.identity(info)
      else { return nil }
    return entry
  }
}

/// An empty slot has its own authority. It never reuses the reference for
/// a highlighted file, a typed name, or another pane.
extension LiveItemList {
  func permitsCreation(_ request: LiveItemRequest) -> Bool {
    guard request.action == .createFolder, request.source == .folder,
      selected == nil, rows.count < 32, let name = request.parent,
      parent.directory, parent.parts.last == name else { return false }
    let leaf = String(decoding:request.name,as:UTF16.self)
    return rows.allSatisfy {
      String(decoding:$0.name,as:UTF16.self).caseInsensitiveCompare(leaf) != .orderedSame
    }
  }

  /// An insertion can move existing rows. Require their original order,
  /// names and filesystem identities, as well as the one new identity.
  func added(_ result: Self, request: LiveItemRequest, child: LiveItemLocation) -> Bool {
    guard permitsCreation(request), result.parent == parent, result.window == window, result.frame == frame,
      result.outline == outline, result.selected == nil, result.rows.count == rows.count + 1,
      child.directory, child.child(of:parent), child.parts.last == request.name,
      let i = result.rows.firstIndex(where:{ $0.name == request.name && $0.location == child })
      else { return false }
    var remaining = result.rows
    remaining.remove(at:i)
    return remaining.map(\.location) == rows.map(\.location)
  }
}

final class LiveFolderCreation {
  private(set) var sent = false
  private var used = false
  private let approved: LiveDirectoryRevision

  init(approved: LiveDirectoryRevision) {
    self.approved = approved
  }

  /// No lookup by name outside the selected folder. A conflicting leaf
  /// (including a symlink) fails the preflight and the exclusive syscall.
  static func proof<H>(_ request: LiveItemRequest, in list: LiveItemList<H>) -> LiveDirectoryRevision? {
    guard list.permitsCreation(request), let directory = LiveDirectory.openParent(list.parent),
      let initial = directory.revision(), initial.addingOne != nil,
      directory.ready(list.parent,name:String(decoding:request.name,as:UTF16.self),expected:initial)
      else { return nil }
    return initial
  }

  func perform<H>(_ request: LiveItemRequest, in list: LiveItemList<H>,
    authorize: (_ locationCurrent: () -> Bool) throws -> Void,
    check: () throws -> Void, seal: () throws -> Void, read: () -> LiveItemList<H>?,
    now: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime },
    wait: () -> Void = { Thread.sleep(forTimeInterval:0.060) }) throws -> Bool {
    guard !used else { throw LiveNotDelivered(code:"action_replayed") }
    used = true
    try check()
    guard list.permitsCreation(request), let directory = LiveDirectory.openParent(list.parent),
      let after = approved.addingOne, directory.revision() == approved
    else { throw LiveNotDelivered(code:"target_changed") }
    let name = String(decoding:request.name,as:UTF16.self)
    var verified = false
    try authorize {
      verified = directory.sameParent(list.parent) && directory.absent(name)
      return verified
    }
    var started = timespec()
    guard verified, directory.ready(list.parent,name:name,expected:approved),
      clock_gettime(CLOCK_REALTIME,&started) == 0 else { throw LiveNotDelivered(code:"target_changed") }
    try seal()
    // The descriptor, not a reconstructed pathname, selects the parent.
    // Once issued, never try another name and never delete on uncertainty.
    sent = true
    guard mkdirat(directory.fd,name,0o700) == 0 else {
      if errno == EEXIST {
        sent = false
        throw LiveNotDelivered(code:"target_changed")
      }
      return false
    }
    guard let child = directory.child(name) else { return false }
    try check()
    guard directory.revision() == after,
      let created = child.verifiedChild(of:list.parent,name:name,started:started) else { return false }
    let end = now() + 2.0
    var proof: LiveItemList<H>?
    for _ in 0..<23 {
      try check()
      guard now() < end, directory.sameParent(list.parent),
        child.verifiedChild(of:list.parent,name:name,started:started) == created,
        directory.revision() == after else { return false }
      try check()
      let observation = read()
      try check()
      guard now() < end else { return false }
      if let next = observation, next != list {
        guard list.added(next,request:request,child:created) else { return false }
        if let proof {
          guard proof == next, directory.sameParent(list.parent),
            child.verifiedChild(of:list.parent,name:name,started:started) == created,
            directory.revision() == after else { return false }
          try check()
          return now() < end
        }
        proof = next
      } else if proof != nil { return false }
      wait()
    }
    return false
  }
}
#endif
