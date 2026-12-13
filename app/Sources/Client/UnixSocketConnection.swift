import Darwin
import Foundation
import os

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
// Sendable: `lock` guards `isClosed`, `writers`, `fdClosed` and the closing of `fd`; `writeLock` keeps one write whole; the rest never changes after init.
final class UnixSocketConnection: @unchecked Sendable {
    /// Each element is one message line without its trailing newline, or the note that a line was over the cap
    /// (`LineFramer`). Finishes when the peer closes or `close()` is called.
    let lines: AsyncStream<LineFramer.Frame>

    private let fd: Int32
    private let continuation: AsyncStream<LineFramer.Frame>.Continuation
    private let lock = NSLock()
    private var isClosed = false
    /// Writes that have passed the closed check and may still touch `fd`. The reader thread closes `fd` only when none
    /// is left, so a write never meets a closed (or reused) descriptor, and `close()` never waits for a write.
    private var writers = 0
    private var fdClosed = false
    /// Held for the whole of one write, so two messages never mix. Never taken by `close()`.
    private let writeLock = NSLock()
    /// Where `enqueue` does its blocking writes, in the order they were asked for.
    private let writeQueue = DispatchQueue(label: "tadpole.socket.writer")

    /// A line longer than this is dropped as it arrives and its request fails with `replyTooLarge`; the connection
    /// stays up. At about 800 bytes a worktree it is room for about 20,900 rows.
    static let maxLineBytes = 16 * 1024 * 1024

    private init(fd: Int32) {
        self.fd = fd
        let (stream, continuation) = AsyncStream<LineFramer.Frame>.makeStream(bufferingPolicy: .unbounded)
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

    /// Whether one queued write has been handed to the kernel in full. Read by the client when a request times out: a
    /// write that is not done leaves half a message on the wire, so the connection is dropped.
    final class WriteTicket: Sendable {
        private let done = OSAllocatedUnfairLock(initialState: false)
        var isDone: Bool { done.withLock { $0 } }
        fileprivate func finish() { done.withLock { $0 = true } }
    }

    /// Queues one message for writing and returns at once. The write may block (a daemon that is not reading fills the
    /// socket's buffer); it blocks a thread of the writer queue, never the caller. `completion` runs on that queue with
    /// nil when the whole message left, or with why it did not (see `send`).
    @discardableResult
    func enqueue(_ message: Data, completion: @escaping @Sendable (ClientError?) -> Void) -> WriteTicket {
        let ticket = WriteTicket()
        writeQueue.async { [self] in
            var failure: ClientError?
            do { try send(message) } catch { failure = (error as? ClientError) ?? .connectionLost }
            ticket.finish()
            completion(failure)
        }
        return ticket
    }

    /// Writes one message and its newline, blocking until it has all left. Throws `notConnected` when not one byte left
    /// (the request was never sent), and `connectionLost` when the write broke part way (the daemon may have read it).
    /// `close()` wakes a write that waits on a full buffer: it then throws like any broken write.
    func send(_ message: Data) throws {
        var out = message
        out.append(0x0A)
        writeLock.lock()
        defer { writeLock.unlock() }
        lock.lock()
        guard !isClosed else {
            lock.unlock()
            throw ClientError.notConnected
        }
        writers += 1
        lock.unlock()
        defer { endWrite() }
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

    private func endWrite() {
        lock.lock()
        writers -= 1
        closeDescriptorIfDone()
        lock.unlock()
    }

    /// Caller holds `lock`.
    private func closeDescriptorIfDone() {
        if isClosed, writers == 0, !fdClosed {
            fdClosed = true
            Darwin.close(fd)
        }
    }

    /// Ends the connection. The reader thread observes EOF, finishes the stream and
    /// releases the descriptor. Never waits for a write: a write blocked on a full buffer is woken by the shutdown.
    func close() {
        lock.lock()
        defer { lock.unlock() }
        if !isClosed { shutdown(fd, SHUT_RDWR) }
    }

    private func readLoop() {
        var framer = LineFramer(maxLineBytes: Self.maxLineBytes)
        var chunk = [UInt8](repeating: 0, count: 64 * 1024)
        while true {
            let n = chunk.withUnsafeMutableBytes { Darwin.read(fd, $0.baseAddress, $0.count) }
            if n < 0 && errno == EINTR { continue }
            if n <= 0 { break }
            let frames = chunk.withUnsafeBytes { framer.feed(UnsafeRawBufferPointer(rebasing: $0[..<n])) }
            for frame in frames { continuation.yield(frame) }
        }
        // Mark closed under the lock before releasing the descriptor so a late send can never write to a reused fd
        // number. A write still in flight closes it when it ends (`endWrite`).
        lock.lock()
        isClosed = true
        closeDescriptorIfDone()
        lock.unlock()
        continuation.finish()
    }
}
