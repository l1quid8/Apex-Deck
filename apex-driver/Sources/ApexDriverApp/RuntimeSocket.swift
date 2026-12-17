import Darwin
import Foundation

/// Each instance owns one descriptor. Only the session queue reads replies.
/// Stop can interrupt that queue with shutdown without closing/reusing the fd.
final class RuntimeSocket: Sendable {
    typealias Failure = InstalledRuntime.Failure
    let fd: Int32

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
            try channel.wait(for: POLLOUT, until: .now + .milliseconds(250))
            var error: Int32 = 0
            var length = socklen_t(MemoryLayout<Int32>.size)
            guard getsockopt(channel.fd, SOL_SOCKET, SO_ERROR, &error, &length) == 0, error == 0
            else { throw Failure.unavailable }
        }
        try InstalledRuntime.verify(channel.fd, as: peer)
        return channel
    }

    private func wait(for event: Int32, until deadline: ContinuousClock.Instant) throws {
        var descriptor = pollfd(fd: fd, events: Int16(event), revents: 0)
        let remaining = ContinuousClock.now.duration(to: deadline).components
        let ms = remaining.seconds * 1000 + remaining.attoseconds / 1_000_000_000_000_000
        guard ms > 0, poll(&descriptor, 1, Int32(clamping: ms)) == 1,
              descriptor.revents & Int16(event) != 0 else { throw Failure.disconnected }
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
        return poll(&item, 1, 0) != 0
    }
}
