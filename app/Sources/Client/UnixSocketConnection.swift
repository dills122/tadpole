import Darwin
import Foundation

/// Why a connection attempt failed. Drives the daemon-down banner text.
public enum ConnectFailure: Error, Sendable, Equatable {
    /// No socket file at the path. The daemon is not running, or never started.
    case socketMissing
    /// A file exists but nothing is listening. Typically a stale socket.
    case refused
    case permissionDenied
    case pathTooLong(Int)
    case other(Int32)
}

/// One newline-delimited connection to the daemon. Blocking POSIX I/O on a reader
/// thread, surfaced as an AsyncStream of lines. Safe to use from any task.
// Sendable: `lock` guards `isClosed` and every write to `fd`; `fd`, `lines` and `continuation` never change after init.
final class UnixSocketConnection: @unchecked Sendable {
    /// Each element is one message line without its trailing newline. Finishes when the
    /// peer closes or `close()` is called.
    let lines: AsyncStream<Data>

    private let fd: Int32
    private let continuation: AsyncStream<Data>.Continuation
    private let lock = NSLock()
    private var isClosed = false

    /// A line longer than this ends the connection; the daemon never sends one.
    static let maxLineBytes = 16 * 1024 * 1024

    private init(fd: Int32) {
        self.fd = fd
        let (stream, continuation) = AsyncStream<Data>.makeStream(bufferingPolicy: .unbounded)
        self.lines = stream
        self.continuation = continuation
        let thread = Thread { [self] in self.readLoop() }
        thread.name = "tadpole.socket.reader"
        thread.start()
    }

    static func connect(path: String) throws -> UnixSocketConnection {
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let capacity = MemoryLayout.size(ofValue: addr.sun_path)
        let bytes = Array(path.utf8)
        guard bytes.count < capacity else { throw ConnectFailure.pathTooLong(bytes.count) }

        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw ConnectFailure.other(errno) }
        var on: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))

        withUnsafeMutableBytes(of: &addr.sun_path) { raw in
            for (i, b) in bytes.enumerated() { raw[i] = b }
            raw[bytes.count] = 0
        }
        let rc = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard rc == 0 else {
            let e = errno
            Darwin.close(fd)
            switch e {
            case ENOENT, ENOTDIR: throw ConnectFailure.socketMissing
            case ECONNREFUSED: throw ConnectFailure.refused
            case EACCES, EPERM: throw ConnectFailure.permissionDenied
            default: throw ConnectFailure.other(e)
            }
        }
        return UnixSocketConnection(fd: fd)
    }

    /// Writes one message and its newline. Throws `notConnected` when not one byte left (the
    /// request was never sent), and `connectionLost` when the write broke part way (the daemon
    /// may have read it).
    func send(_ message: Data) throws {
        var out = message
        out.append(0x0A)
        lock.lock()
        defer { lock.unlock() }
        guard !isClosed else { throw ClientError.notConnected }
        var offset = 0
        try out.withUnsafeBytes { (buf: UnsafeRawBufferPointer) in
            while offset < buf.count {
                let n = Darwin.write(fd, buf.baseAddress! + offset, buf.count - offset)
                if n < 0 {
                    if errno == EINTR { continue }
                    throw offset == 0 ? ClientError.notConnected : ClientError.connectionLost
                }
                offset += n
            }
        }
    }

    /// Ends the connection. The reader thread observes EOF, finishes the stream and
    /// releases the descriptor.
    func close() {
        lock.lock()
        defer { lock.unlock() }
        if !isClosed { shutdown(fd, SHUT_RDWR) }
    }

    private func readLoop() {
        var pending = Data()
        var chunk = [UInt8](repeating: 0, count: 64 * 1024)
        while true {
            let n = chunk.withUnsafeMutableBytes { Darwin.read(fd, $0.baseAddress, $0.count) }
            if n < 0 && errno == EINTR { continue }
            if n <= 0 { break }
            pending.append(chunk, count: n)
            while let nl = pending.firstIndex(of: 0x0A) {
                let line = pending.subdata(in: pending.startIndex..<nl)
                pending.removeSubrange(pending.startIndex...nl)
                if !line.isEmpty { continuation.yield(line) }
            }
            if pending.count > Self.maxLineBytes { break }
        }
        // Mark closed under the write lock before releasing the descriptor so a late
        // send can never write to a reused fd number.
        lock.lock()
        isClosed = true
        Darwin.close(fd)
        lock.unlock()
        continuation.finish()
    }
}
