#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation
import Darwin

/// Process-local proof for a visible file-list item. No file contents or
/// directory enumeration. Each component must be on the local data disk.
struct LiveItemLocation: Equatable {
  struct Identity: Equatable {
    let volume: dev_t
    let inode: ino_t
    let birth, nanos: Int
  }
  let path: [UInt8]
  let parts: [[UInt16]]
  let chain: [Identity]
  let directory: Bool
  var url: URL { URL(fileURLWithPath:String(decoding:path,as:UTF8.self),isDirectory:directory) }

  func child(of parent: Self) -> Bool {
    parent.directory && chain.count == parent.chain.count + 1
      && chain.dropLast().elementsEqual(parent.chain) && parts.dropLast().elementsEqual(parent.parts)
  }

  static func localPath(_ url: URL) -> [String]? {
    guard url.baseURL == nil, url.isFileURL, url.user == nil, url.password == nil,
      url.port == nil, url.host?.isEmpty != false, url.fragment == nil, url.query == nil,
      let components = URLComponents(url:url,resolvingAgainstBaseURL:false),
      !components.percentEncodedPath.lowercased().contains("%2f"),
      components.path.hasPrefix("/"), !components.path.contains("//")
    else { return nil }
    let names = components.path.split(separator:"/").map(String.init)
    guard (2...24).contains(names.count), names.allSatisfy(LiveItemRequest.leaf),
      names.first == "Users" || names.starts(with:["private","tmp"]) || names.starts(with:["private","var","folders"]),
      !names.contains(where:{ $0.caseInsensitiveCompare("Library") == .orderedSame }),
      ("/" + names.joined(separator:"/")).utf8.elementsEqual(url.path.utf8)
    else { return nil }
    return names
  }

  static func read(_ url: URL) -> Self? {
    guard let names = localPath(url) else { return nil }
    var reference = stat()
    guard lstat("/Users",&reference) == 0 else { return nil }
    var chain = [Identity](), path = ""
    for (i,name) in names.enumerated() {
      path += "/" + name
      var info = stat()
      // /private itself is hidden on macOS. The leading system component
      // is never a candidate, every descendant must be visible and local.
      guard lstat(path,&info) == 0, info.st_dev == reference.st_dev,
        info.st_flags & UInt32(SF_DATALESS) == 0,
        i == 0 || info.st_flags & UInt32(UF_HIDDEN) == 0 else { return nil }
      let last = i == names.count-1, directory = (info.st_mode & S_IFMT) == S_IFDIR
      guard directory || (last && (info.st_mode & S_IFMT) == S_IFREG && info.st_nlink == 1),
        !last || (info.st_uid == geteuid() && (!url.hasDirectoryPath || directory))
      else { return nil }
      let current = URL(fileURLWithPath:path,isDirectory:directory)
      guard let meta = try? current.resourceValues(forKeys:[.volumeIsLocalKey,.isAliasFileKey,.isSymbolicLinkKey,
          .isPackageKey,.isUbiquitousItemKey]),
        meta.volumeIsLocal == true, meta.isAliasFile == false, meta.isSymbolicLink == false,
        meta.isPackage == false, meta.isUbiquitousItem != true,
        !FileManager.default.isUbiquitousItem(at:current) else { return nil }
      chain.append(Identity(volume:info.st_dev,inode:info.st_ino,
        birth:info.st_birthtimespec.tv_sec,nanos:info.st_birthtimespec.tv_nsec))
      if last {
        return Self(path:Array(path.utf8),parts:names.map { Array($0.utf16) },chain:chain,directory:directory)
      }
    }
    return nil
  }

  /// The volume label is localized. The remaining components must match
  /// independently, with at most the verified selected item appended.
  func shows(_ labels: [String], selected: [UInt16]? = nil) -> Bool {
    guard directory, let first = labels.first,
      ["/","/Users"].contains(where:{ path in
        let root = URL(fileURLWithPath:path,isDirectory:true)
        return (try? root.resourceValues(forKeys:[.volumeNameKey]).volumeName)?.utf16.elementsEqual(first.utf16) == true
      }) else { return false }
    let crumbs = labels.dropFirst().map { Array($0.utf16) }
    return crumbs == parts || (selected.map { crumbs == parts + [$0] } ?? false)
  }
}
#endif
