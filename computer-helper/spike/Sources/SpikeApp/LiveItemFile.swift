#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import Darwin

/// Identity and metadata only. Resolve the user's visible leaf from the
/// native list. Never accept a path or file reference from the coordinator.
struct LiveItemFile: Equatable {
  let location: LiveItemLocation
  private let length: off_t
  private let modified, nanos: Int
  private let mode: mode_t

  init?(_ source: LiveItemLocation) {
    let url = source.url
    guard !source.directory, ["txt","text"].contains(url.pathExtension.lowercased()),
      LiveItemLocation.read(url) == source else { return nil }
    var path = ""
    for component in source.parts.dropLast() {
      path += "/" + String(decoding:component,as:UTF16.self)
      var parent = stat()
      guard lstat(path,&parent) == 0, parent.st_mode & S_IFMT == S_IFDIR,
        parent.st_uid == geteuid() || parent.st_uid == 0,
        parent.st_mode & 0o022 == 0 || (path == "/private/tmp" && parent.st_uid == 0 &&
          parent.st_mode & S_ISVTX != 0) else { return nil }
    }
    var dir = stat(), file = stat()
    guard lstat(path,&dir) == 0, dir.st_uid == geteuid(), dir.st_mode & 0o022 == 0,
      lstat(url.path,&file) == 0, file.st_uid == geteuid(), file.st_mode & S_IFMT == S_IFREG,
      file.st_nlink == 1, file.st_mode & 0o7133 == 0, file.st_mode & S_IRUSR != 0,
      file.st_size >= 0, file.st_size <= 1_048_576, let id = source.chain.last,
      file.st_dev == id.volume, file.st_ino == id.inode, file.st_birthtimespec.tv_sec == id.birth,
      file.st_birthtimespec.tv_nsec == id.nanos, LiveItemLocation.read(url) == source
    else { return nil }
    location = source
    length = file.st_size
    modified = file.st_mtimespec.tv_sec
    nanos = file.st_mtimespec.tv_nsec
    mode = file.st_mode
  }

  /// Swift's normal CFURL → URL conversion can eagerly resolve a file
  /// reference to a path. Preserve the exact system-issued representation.
  /// Verify both its Objective-C bridge and its live filesystem resolution.
  func reference() -> URL? {
    guard Self(location) == self,
      let ref = CFURLCreateFileReferenceURL(nil,location.url as CFURL,nil)?.takeRetainedValue(),
      CFURLIsFileReferenceURL(ref), let address = CFURLGetString(ref) as String?,
      let parts = URLComponents(string:address) else { return nil }
    let path = parts.path as NSString
    let url = URL(fileURLWithPath:path.deletingLastPathComponent,isDirectory:true)
      .appendingPathComponent(path.lastPathComponent,isDirectory:false)
    guard url.absoluteString == address, resolves(url), Self(location) == self else { return nil }
    return url
  }

  func resolves(_ url: URL) -> Bool {
    guard CFURLIsFileReferenceURL(url as CFURL),
      let bridged = ([url] as NSArray).firstObject as? NSURL, bridged.isFileReferenceURL(),
      let path = bridged.filePathURL, path.path.utf8.elementsEqual(location.path),
      LiveItemLocation.read(path) == location else { return false }
    return true
  }

  func stillOpen(_ initial: URL, read: () -> URL?, focused: () -> Bool) -> Bool {
    guard let latest = read(), latest.absoluteString.utf8.elementsEqual(initial.absoluteString.utf8),
      matches(latest) else { return false }
    return focused()
  }

  func matches(_ url: URL) -> Bool {
    guard url.isFileURL, url.baseURL == nil, url.host?.isEmpty != false,
      url.user == nil, url.password == nil, url.port == nil, url.query == nil, url.fragment == nil,
      let parsed = URLComponents(url:url,resolvingAgainstBaseURL:false),
      parsed.path.utf8.elementsEqual(url.path.utf8),
      !parsed.percentEncodedPath.lowercased().contains("%2f") else { return false }
    // The native editor can present macOS's /tmp alias for /private/tmp.
    if url.path.hasPrefix("/tmp/") {
      guard ("/private" + url.path).utf8.elementsEqual(location.path),
        url.resolvingSymlinksInPath().path.utf8.elementsEqual(location.path) else { return false }
      return Self(location) == self
    }
    return LiveItemLocation.read(url) == location && Self(location) == self
  }
}
#endif
