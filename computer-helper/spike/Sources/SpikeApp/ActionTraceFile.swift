import Foundation
import SpikeCore

/// The helper's only real trace sink: appends one `ActionTrace.jsonLine()` per tool call to
/// `Wire.root/action-trace.jsonl`. Dev channel only (`APEX_DEV_HMR`); stable and nightly builds
/// compile no sink and `sinkIfEnabled()` returns nil. Even in Dev it is off unless the marker
/// `Wire.root/trace-on` exists when the helper starts. Lines hold times and fixed words only
/// (see computer-helper/bench/baseline/SCHEMA.md).
enum ActionTraceFile {
  static func sinkIfEnabled() -> ActionTraceSink? {
    #if APEX_DEV_HMR && !APEX_NIGHTLY
    return FileSink.open()
    #else
    return nil
    #endif
  }
}

#if APEX_DEV_HMR && !APEX_NIGHTLY
private final class FileSink: ActionTraceSink {
  static let limit: Int64 = 16 * 1024 * 1024

  /// Checked once, at helper start. Refuses anything that isn't ours or could redirect the write.
  static func open() -> FileSink? {
    let uid = getuid()
    var info = stat()
    // The folder itself: a real directory owned by this user, never a symlink.
    guard lstat(Wire.root.path, &info) == 0, info.st_mode & S_IFMT == S_IFDIR, info.st_uid == uid else { return nil }
    let marker = Wire.root.appendingPathComponent("trace-on").path
    guard lstat(marker, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_uid == uid else { return nil }
    let path = Wire.root.appendingPathComponent("action-trace.jsonl").path
    let fd = Darwin.open(path, O_WRONLY | O_APPEND | O_CREAT | O_NOFOLLOW | O_CLOEXEC, 0o600)
    guard fd >= 0 else { return nil }
    guard fstat(fd, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_uid == uid, fchmod(fd, 0o600) == 0,
      Int64(info.st_size) < limit else { close(fd); return nil }
    return FileSink(fd: fd, size: Int64(info.st_size))
  }

  private let queue = DispatchQueue(label: "dev.apexdeck.action-trace-file", qos: .utility)
  // Only touched on `queue`.
  private var fd: Int32
  private var size: Int64

  private init(fd: Int32, size: Int64) { self.fd = fd; self.size = size }

  deinit { if fd >= 0 { close(fd) } }

  func write(_ trace: ActionTrace) {
    queue.async { [self] in
      guard fd >= 0 else { return }
      var line = trace.jsonLine()
      line.append(10)
      guard size + Int64(line.count) <= Self.limit, writeAll(line) else { return stop() }
      size += Int64(line.count)
    }
  }

  /// One write(2) per line; only a partial write or EINTR loops.
  private func writeAll(_ data: Data) -> Bool {
    data.withUnsafeBytes { raw -> Bool in
      guard var base = raw.baseAddress else { return true }
      var left = raw.count
      while left > 0 {
        let n = Darwin.write(fd, base, left)
        if n < 0 { if errno == EINTR { continue }; return false }
        if n == 0 { return false }
        left -= n
        base = base.advanced(by: n)
      }
      return true
    }
  }

  /// Off for the rest of the process. The file is left as it is: no rotation, no delete.
  private func stop() { close(fd); fd = -1 }
}
#endif
