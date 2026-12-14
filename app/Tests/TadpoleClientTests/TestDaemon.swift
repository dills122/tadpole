import Darwin
import Foundation

/// A throwaway JSON-RPC server on a Unix socket in a disposable temp directory.
/// Replies come from the shared golden files. Never touches the real daemon socket.
final class TestDaemon: @unchecked Sendable {
    enum Reply {
        case golden(String)  // file name under api/golden; its id is replaced by the request id
        /// `worktrees.list.response.json` with its worktrees repeated `count` times, each with its
        /// own id, path and a long branch name (for layout tests that need a long list).
        case manyWorktrees(count: Int)
        /// A reply built by the test: the `result` object of a successful response.
        case result([String: Any])
        /// A successful reply whose line is about `bytes` long, with `id` first as the real daemon writes it (WP5).
        case oversize(bytes: Int)
        /// An error reply built by the test: the `error` object of the response, exactly as given.
        case error([String: Any])
        case silence
        case drop  // close this connection without answering
    }
    typealias Handler = @Sendable (_ method: String) -> Reply

    static var goldenDir: URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        return url.appendingPathComponent("api/golden")
    }

    static let defaultHandler: Handler = { .golden("\($0).response.json") }

    let dir: String
    let path: String
    private let handler: Handler
    private let lock = NSLock()
    private var listenFd: Int32 = -1
    private var conns: [Int32] = []
    private var methods: [String] = []
    private var requestWaiters: [(method: String, wake: CheckedContinuation<Void, Never>)] = []
    private var rawRequests: [Data] = []
    private var stallMethod: String?
    private let stallGate = DispatchSemaphore(value: 0)

    init(handler: @escaping Handler = TestDaemon.defaultHandler) throws {
        var template = Array((NSTemporaryDirectory() + "tp-XXXXXX").utf8CString)
        guard mkdtemp(&template) != nil else { throw POSIXError(.EIO) }
        dir = String(decoding: template.prefix(while: { $0 != 0 }).map { UInt8(bitPattern: $0) }, as: UTF8.self)
        path = dir + "/s.sock"
        self.handler = handler
    }

    deinit { try? FileManager.default.removeItem(atPath: dir) }

    var receivedMethods: [String] { lock.lock(); defer { lock.unlock() }; return methods }
    /// Returns once the daemon has received a request for `method` (at once if it already has).
    /// Waits on the request itself, not on a clock; wrap it in `Wait.finishes` for a hang guard.
    func waitForRequest(_ method: String) async {
        await withCheckedContinuation { (wake: CheckedContinuation<Void, Never>) in
            lock.lock()
            if methods.contains(method) {
                lock.unlock()
                wake.resume()
            } else {
                requestWaiters.append((method, wake))
                lock.unlock()
            }
        }
    }

    var receivedRequests: [Data] { lock.lock(); defer { lock.unlock() }; return rawRequests }

    func start() throws {
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        precondition(bytes.count < MemoryLayout.size(ofValue: addr.sun_path))
        withUnsafeMutableBytes(of: &addr.sun_path) { raw in
            for (i, b) in bytes.enumerated() { raw[i] = b }
            raw[bytes.count] = 0
        }
        let rc = withUnsafePointer(to: &addr) { p in
            p.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        guard rc == 0, listen(fd, 8) == 0 else { throw POSIXError(.EADDRINUSE) }
        lock.lock(); listenFd = fd; lock.unlock()
        Thread { [self] in acceptLoop(fd) }.start()
    }

    /// After it has answered `method`, the daemon reads nothing more from that connection until `releaseStall()` or
    /// `stop()`: its receive buffer fills and the client's writes back up, as with a daemon busy in an inline removal.
    func stallReads(after method: String) { lock.withLock { stallMethod = method } }
    func releaseStall() { stallGate.signal() }

    /// Stops listening and closes connections. `unlink: false` leaves a stale socket file.
    func stop(unlink: Bool = true) {
        stallGate.signal()
        lock.lock()
        let fd = listenFd
        listenFd = -1
        lock.unlock()
        if fd >= 0 { Darwin.close(fd) }
        dropConnections()
        if unlink { Darwin.unlink(path) }
    }

    /// Shuts down every open connection. Each serving thread then sees its own EOF and closes
    /// its descriptor (see `serve`). Done under the lock, and a serving thread leaves `conns`
    /// before it closes, so a number that was closed and reused is never shut down here.
    func dropConnections() {
        lock.lock()
        for fd in conns { shutdown(fd, SHUT_RDWR) }
        conns = []
        lock.unlock()
    }

    /// Sends a golden notification to every connection.
    func push(_ goldenName: String) throws {
        let data = try Data(contentsOf: Self.goldenDir.appendingPathComponent(goldenName))
        let one = try JSONSerialization.data(withJSONObject: JSONSerialization.jsonObject(with: data))
        lock.lock()
        for fd in conns { write(fd, one) }
        lock.unlock()
    }

    /// Sends a notification built by the test to every connection (a service newer than the app might send one
    /// the golden files do not have).
    func push(notification: [String: Any]) throws {
        let one = try JSONSerialization.data(withJSONObject: notification)
        lock.lock()
        for fd in conns { write(fd, one) }
        lock.unlock()
    }

    private func acceptLoop(_ listenFd: Int32) {
        while true {
            let fd = accept(listenFd, nil, nil)
            if fd < 0 { return }
            // A client that went away must make a reply fail with an error, not kill the test process with SIGPIPE.
            var on: Int32 = 1
            setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
            lock.lock(); conns.append(fd); lock.unlock()
            Thread { [self] in serve(fd) }.start()
        }
    }

    /// Reads requests until the peer or `shutdown` ends the connection, then closes the
    /// descriptor. Closing matters: a daemon that only `shutdown`s leaves the client's blocked
    /// `read` without its wakeup about 1 time in 1,500 on macOS (52 and 36 stalls in 30,000 drops
    /// in plain C, 0 and 0 when the server also closes; docs/gates/evidence/flakes.md).
    private func serve(_ fd: Int32) {
        defer {
            lock.lock()
            conns.removeAll { $0 == fd }
            lock.unlock()
            Darwin.close(fd)
        }
        var pending = Data()
        var chunk = [UInt8](repeating: 0, count: 4096)
        while true {
            let n = chunk.withUnsafeMutableBytes { Darwin.read(fd, $0.baseAddress, $0.count) }
            if n < 0 && errno == EINTR { continue }
            if n <= 0 { return }
            pending.append(chunk, count: n)
            while let nl = pending.firstIndex(of: 0x0A) {
                let line = pending.subdata(in: pending.startIndex..<nl)
                pending.removeSubrange(pending.startIndex...nl)
                handle(line, on: fd)
            }
        }
    }

    private func handle(_ line: Data, on fd: Int32) {
        guard let obj = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
              let method = obj["method"] as? String else { return }
        defer { if lock.withLock({ stallMethod }) == method { stallGate.wait() } }
        lock.lock()
        methods.append(method)
        rawRequests.append(line)
        let ready = requestWaiters.filter { $0.method == method }
        requestWaiters.removeAll { $0.method == method }
        lock.unlock()
        for waiter in ready { waiter.wake.resume() }
        let reply = handler(method)
        if case .drop = reply { shutdown(fd, SHUT_RDWR); return }
        let name: String
        var repeated = 0
        switch reply {
        case .golden(let n): name = n
        case .manyWorktrees(let count): name = "worktrees.list.response.json"; repeated = count
        case .result(let result):
            let doc: [String: Any] = ["jsonrpc": "2.0", "id": obj["id"] as Any, "result": result]
            if let out = try? JSONSerialization.data(withJSONObject: doc) { write(fd, out) }
            return
        case .oversize(let bytes):
            let head = Data(#"{"id":\#(obj["id"] as? Int ?? 0),"jsonrpc":"2.0","result":{"blob":""#.utf8)
            var out = head
            out.append(Data(repeating: 0x61, count: bytes))
            out.append(Data(#""}}"#.utf8))
            write(fd, out)
            return
        case .error(let error):
            let doc: [String: Any] = ["jsonrpc": "2.0", "id": obj["id"] as Any, "error": error]
            if let out = try? JSONSerialization.data(withJSONObject: doc) { write(fd, out) }
            return
        default: return
        }
        guard let data = try? Data(contentsOf: Self.goldenDir.appendingPathComponent(name)),
              var reply = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return }
        reply["id"] = obj["id"]
        if repeated > 0, var result = reply["result"] as? [String: Any],
           let template = (result["worktrees"] as? [[String: Any]])?.first {
            result["worktrees"] = (0..<repeated).map { i -> [String: Any] in
                var w = template
                w["id"] = "wt_many\(i)"
                w["path"] = "/Users/dev/code/acme-web-trees/a-fairly-long-worktree-directory-name-\(i)"
                w["branch"] = "ao/tadpole-\(100 + i)/a-fairly-long-branch-name-for-row-\(i)"
                return w
            }
            reply["result"] = result
        }
        if let out = try? JSONSerialization.data(withJSONObject: reply) { write(fd, out) }
    }

    private func write(_ fd: Int32, _ message: Data) {
        var out = message
        out.append(0x0A)
        _ = out.withUnsafeBytes { Darwin.write(fd, $0.baseAddress, $0.count) }
    }
}
