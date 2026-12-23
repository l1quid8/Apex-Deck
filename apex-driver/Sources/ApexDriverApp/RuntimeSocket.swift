import Darwin
import Foundation

/// Each instance owns one descriptor. Only the session queue reads replies.
/// Stop can interrupt that queue with shutdown without closing/reusing the fd.
final class RuntimeSocket: @unchecked Sendable {
    typealias Failure = InstalledRuntime.Failure
    let fd: Int32
    /// Bytes read past the last full line. Only the session queue touches this.
    private let bufferLock = NSLock()
    private var buffer: [UInt8] = []

    init(taking fd: Int32) throws {
        var yes: Int32 = 1
        guard fd >= 0,
              fcntl(fd, F_SETFD, FD_CLOEXEC) == 0,
              fcntl(fd, F_SETFL, O_NONBLOCK) == 0,
              setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &yes, socklen_t(MemoryLayout<Int32>.size)) == 0
        else {
            if fd >= 0 { close(fd) }
            throw Failure.unavailable
        }
        self.fd = fd
    }

    deinit { close(fd) }
    func interrupt() { shutdown(fd, SHUT_RDWR) }

    static func connect(_ url: URL, to peer: InstalledRuntime.Peer) throws -> RuntimeSocket {
        try connect(url) { try InstalledRuntime.verify($0, as: peer) }
    }

    static func connect(_ url: URL, verify: (Int32) throws -> Void) throws -> RuntimeSocket {
        var address = sockaddr_un()
        let path = Array(url.path.utf8) + [UInt8(0)]
        guard path.count <= MemoryLayout.size(ofValue: address.sun_path) else { throw Failure.unavailable }
        address.sun_family = sa_family_t(AF_UNIX)
        address.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: path) }
        let channel = try RuntimeSocket(taking: socket(AF_UNIX, SOCK_STREAM, 0))
        let status = withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(channel.fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        if status != 0 {
            guard errno == EINPROGRESS else { throw Failure.unavailable }
            do { try channel.wait(for: POLLOUT, until: .now + .milliseconds(250)) }
            catch { throw Failure.unavailable }
            var error: Int32 = 0
            var length = socklen_t(MemoryLayout<Int32>.size)
            guard getsockopt(channel.fd, SOL_SOCKET, SO_ERROR, &error, &length) == 0, error == 0
            else { throw Failure.unavailable }
        }
        try verify(channel.fd)
        return channel
    }

    private func wait(for event: Int32, until deadline: ContinuousClock.Instant) throws {
        var descriptor = pollfd(fd: fd, events: Int16(event), revents: 0)
        while true {
            let remaining = ContinuousClock.now.duration(to: deadline)
            guard remaining > .zero else { throw Failure.disconnected }
            let (seconds, attoseconds) = remaining.components
            let ms = seconds * 1000 + (attoseconds + 999_999_999_999_999) / 1_000_000_000_000_000
            let result = poll(&descriptor, 1, Int32(clamping: ms))
            if result < 0 && errno == EINTR { continue }
            guard result == 1, descriptor.revents & Int16(event) != 0 else { throw Failure.disconnected }
            return
        }
    }

    /// Single bounded write. Partial frames are a fatal transport error.
    func sendLine(_ line: Data) throws {
        guard line.count <= 8192, line.last == 10,
              line.withUnsafeBytes({ Darwin.send(fd, $0.baseAddress, $0.count, 0) }) == line.count
        else { throw Failure.disconnected }
    }

    func reply(timeout: Duration) throws -> Data {
        let deadline = ContinuousClock.now + timeout
        var bytes = [UInt8](repeating: 0, count: 4096)
        var count = 0
        while count < bytes.count {
            try wait(for: POLLIN, until: deadline)
            let n = bytes.withUnsafeMutableBytes { buffer in
                recv(fd, buffer.baseAddress!.advanced(by: count), buffer.count - count, 0)
            }
            if n < 0 && errno == EINTR { continue }
            guard n > 0 else { throw Failure.disconnected }
            let end = count + n
            if let newline = bytes[count..<end].firstIndex(of: 10) {
                guard newline == end - 1 else { throw Failure.invalidReply }
                return Data(bytes.prefix(newline))
            }
            count = end
        }
        throw Failure.invalidReply
    }

    func hasPendingInput() -> Bool {
        var item = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
        // This probe can run under the Stop gate. Bound retries even in a
        // signal storm and treat persistent errors as a reason to revoke.
        for _ in 0..<3 {
            let result = poll(&item, 1, 0)
            if result >= 0 || errno != EINTR { return result != 0 }
        }
        return true
    }

    // MARK: Line stream (post-reserve: replies and events interleave)

    private static let maxStreamLine = RuntimeEvent.maxLine

    /// Read whatever is available without blocking. Throws on EOF or a line
    /// over the bound; returns every complete line.
    func drainLines() throws -> [Data] {
        try bufferLock.withLock {
            try fill(wait: nil)
            return try takeLines()
        }
    }

    /// Next complete line, blocking until `timeout`. Classifies nothing.
    func nextLine(timeout: Duration) throws -> Data {
        let deadline = ContinuousClock.now + timeout
        return try bufferLock.withLock {
            while true {
                if let line = try takeLines(limit: 1).first { return line }
                try fill(wait: deadline)
            }
        }
    }

    /// Peer closed? (recv peek returns 0.) Data pending is not closure.
    func isClosedByPeer() -> Bool {
        var byte: UInt8 = 0
        let n = recv(fd, &byte, 1, MSG_PEEK | MSG_DONTWAIT)
        if n == 0 { return true }
        return n < 0 && errno != EAGAIN && errno != EWOULDBLOCK && errno != EINTR
    }

    private func fill(wait deadline: ContinuousClock.Instant?) throws {
        var chunk = [UInt8](repeating: 0, count: 4096)
        while true {
            if let deadline, !buffer.contains(10) { try wait(for: POLLIN, until: deadline) }
            let n = chunk.withUnsafeMutableBytes { recv(fd, $0.baseAddress, $0.count, 0) }
            if n < 0 && errno == EINTR { continue }
            if n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK) {
                if deadline != nil && !buffer.contains(10) { continue }
                return
            }
            guard n > 0 else { throw Failure.disconnected }
            buffer.append(contentsOf: chunk.prefix(n))
            if buffer.count > Self.maxStreamLine * 2 { throw Failure.invalidReply }
            if deadline != nil || n < chunk.count { return }
        }
    }

    private func takeLines(limit: Int = .max) throws -> [Data] {
        var lines: [Data] = []
        while lines.count < limit, let newline = buffer.firstIndex(of: 10) {
            guard newline <= Self.maxStreamLine else { throw Failure.invalidReply }
            lines.append(Data(buffer[..<newline]))
            buffer.removeSubrange(...newline)
        }
        if buffer.count > Self.maxStreamLine { throw Failure.invalidReply }
        return lines
    }
}
