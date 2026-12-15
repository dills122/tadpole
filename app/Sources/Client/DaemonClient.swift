import Foundation

/// JSON-RPC client for the Tadpole daemon over its Unix socket.
///
/// `start()` runs a connect loop: connect, handshake with diagnostics.status, subscribe
/// to all event topics, pump messages until the connection ends, then back off and retry.
/// It never gives up until `stop()`. Calls made while down throw `ClientError.notConnected`.
public actor DaemonClient {
    public static let allTopics: [EventTopic] = [.repos, .worktrees, .attention, .settings]

    private let socketPath: String
    private let policy: ReconnectPolicy
    private let requestTimeout: Duration
    /// The timeout of the calls that delete: `worktrees.remove`, `worktrees.forceRemove` and
    /// `cleanup.remove` (issue #525). Longer than `requestTimeout`, because a removal deletes files
    /// and the service reads free space before and after it; #252 measured a plain list at 11 s.
    /// Five minutes is a chosen bound, not a measurement [inferred]: a lost connection still ends the
    /// wait at once, and a timeout is still worded "check the list before trying again".
    public nonisolated let removalTimeout: Duration
    private let timer: RequestTimer
    private let reconnectSleeper: ReconnectSleeper
    private let log: @Sendable (ConnectionLogEntry) -> Void
    /// The last entry written, so a retry that fails the same way is not logged again.
    private var lastLogged: ConnectionLogEntry?
    private let decoder = TadpoleCoding.makeDecoder()
    private let encoder = TadpoleCoding.makeEncoder()

    private let states = Broadcaster<ConnectionState>(initial: .idle, replayLatest: true)
    private let events = Broadcaster<ClientEvent>.events()

    private var runTask: Task<Void, Never>?
    private var connection: UnixSocketConnection?
    private var nextId = 1
    private struct Pending {
        let continuation: CheckedContinuation<Data, Error>
        let connection: UnixSocketConnection
        var timer: Task<Void, Never>?
        /// The queued write of this request; not done means part of it may still wait for the daemon to read.
        var write: UnixSocketConnection.WriteTicket?
        /// How long this request may take; a cancelled read whose write is unfinished keeps a timer of this length.
        var timeout: Duration = .zero
    }
    private var pending: [RequestId: Pending] = [:]
    /// How many requests wait for an answer. Read by tests: a cancelled read frees its slot at once.
    var pendingRequestCount: Int { pending.count }

    /// Arms a request's timeout: after the duration, call the closure. The real one sleeps on a task;
    /// tests pass one they fire by hand, so no test waits on the clock (checklist 3.4).
    public typealias RequestTimer = @Sendable (Duration, @escaping @Sendable () async -> Void) -> Task<Void, Never>

    /// How a reconnect waits. Tests advance retries without waiting for wall-clock time.
    public typealias ReconnectSleeper = @Sendable (Duration) async -> Void

    public static let sleepingTimer: RequestTimer = { duration, fire in
        Task {
            do { try await Task.sleep(for: duration) } catch { return }
            await fire()
        }
    }

    public init(
        socketPath: String,
        policy: ReconnectPolicy = .standard,
        requestTimeout: Duration = .seconds(10),
        removalTimeout: Duration = .seconds(300),
        timer: @escaping RequestTimer = DaemonClient.sleepingTimer,
        reconnectSleeper: @escaping ReconnectSleeper = { try? await Task.sleep(for: $0) },
        log: @escaping @Sendable (ConnectionLogEntry) -> Void = ConnectionLogEntry.writeToSystemLog
    ) {
        self.socketPath = socketPath
        self.policy = policy
        self.requestTimeout = requestTimeout
        self.removalTimeout = removalTimeout
        self.timer = timer
        self.reconnectSleeper = reconnectSleeper
        self.log = log
    }

    // MARK: Observation

    /// Latest state, readable without awaiting.
    public nonisolated var state: ConnectionState { states.current ?? .idle }

    /// Yields the current state, then every change.
    public nonisolated func stateUpdates() -> AsyncStream<ConnectionState> { states.stream() }

    /// Yields `.connected` after each (re)subscription and every server notification.
    public nonisolated func eventUpdates() -> AsyncStream<ClientEvent> { events.stream() }

    /// Every state change goes through here: it reaches the observers, and the log when it is a change.
    private func publish(_ state: ConnectionState) {
        states.yield(state)
        let entry = ConnectionLogEntry(state)
        guard entry != lastLogged else { return }
        lastLogged = entry
        log(entry)
    }

    // MARK: Lifecycle

    public func start() {
        guard runTask == nil else { return }
        // A stop that is still waiting for the old run to end finishes first: two runs never overlap (swift-audit B3, N).
        let ending = ending
        runTask = Task { [weak self] in
            await ending?.value
            if Task.isCancelled { return }
            await self?.runLoop()
        }
    }

    /// The run a `stop()` cancelled. A `start()` after it waits for it.
    private var ending: Task<Void, Never>?

    public func stop() async {
        let task = runTask
        runTask = nil
        task?.cancel()
        if let task { ending = task }
        connection?.close()
        await task?.value
        // A `start()` made while this stop waited owns the connection and the requests now; touching them would undo it.
        guard runTask == nil else { return }
        failPending(with: ClientError.connectionLost)
        publish(.idle)
    }

    private func runLoop() async {
        var failures = 0
        while !Task.isCancelled {
            // Keep the last failure visible during retries. A successful session publishes
            // its connected state itself; trying again is not a recovery.
            if failures == 0 { publish(.connecting(attempt: failures)) }
            let outcome = await runSession()
            if Task.isCancelled { return }
            switch outcome {
            case .ended(let sawConnected):
                // A session that came up resets the backoff.
                failures = sawConnected ? 1 : failures + 1
                publish(.daemonDown(.connectionLost, attempt: failures))
            case .down(let reason):
                failures += 1
                publish(.daemonDown(reason, attempt: failures))
            case .incompatible(let supported):
                failures += 1
                publish(.incompatible(supported: supported))
            }
            await reconnectSleeper(policy.delay(forAttempt: failures))
        }
    }

    private enum SessionOutcome {
        case ended(sawConnected: Bool)
        case down(DownReason)
        case incompatible([String])
    }

    private func runSession() async -> SessionOutcome {
        let conn: UnixSocketConnection
        do {
            conn = try UnixSocketConnection.connect(path: socketPath)
        } catch let failure as ConnectFailure {
            switch failure {
            case .socketMissing: return .down(.socketMissing)
            case .refused: return .down(.refused)
            case .permissionDenied: return .down(.permissionDenied)
            case .pathTooLong(let n): return .down(.unreachable(ClientError.socketPathTooLong(n).description))
            case .other(let e): return .down(.unreachable("errno \(e)"))
            }
        } catch {
            return .down(.unreachable("\(error)"))
        }
        connection = conn
        let reader = Task { [weak self] in
            for await frame in conn.lines {
                    switch frame {
                    case .line(let line): await self?.receive(line)
                    case .tooLarge(let head): await self?.receiveTooLarge(head: head)
                    }
                }
            await self?.readerEnded(conn)
        }

        let connectedState: ConnectionState
        do {
            connectedState = try await handshake()
        } catch ClientError.rpc(let e) where e.data.kind == "unsupported_version" {
            conn.close()
            await reader.value
            teardown(conn)
            return .incompatible(e.data.details?.supported ?? [])
        } catch {
            conn.close()
            await reader.value
            teardown(conn)
            return .down(Self.handshakeFailure(error))
        }

        if case .connected(let status) = connectedState, status.apiVersion != tadpoleAPIVersion {
            conn.close()
            await reader.value
            teardown(conn)
            return .incompatible([status.apiVersion])
        }

        publish(connectedState)
        var probe: Task<Void, Never>?
        if case .registryUnavailable = connectedState {
            // The daemon is up but its registry is not. Keep asking until it recovers.
            probe = Task { [weak self] in await self?.probeRegistry(conn) }
        } else {
            events.yield(.connected)
        }
        await reader.value
        probe?.cancel()
        teardown(conn)
        if let supported = recoveredIncompatible {
            recoveredIncompatible = nil
            return .incompatible(supported)
        }
        if let path = recoveredUnreadable {
            recoveredUnreadable = nil
            return .down(.unreadableAnswer(path))
        }
        return .ended(sawConnected: true)
    }

    private var recoveredIncompatible: [String]?
    /// The coding path of a status the registry probe could not read, held until the session ends.
    private var recoveredUnreadable: String?

    /// Why the handshake failed. A reply the models cannot read (an unknown strict value, a missing required field)
    /// is its own reason: the service is running, and the app is the one that cannot read what it said (ADR-1.5).
    /// Every other failure is one word from a closed set, never the error text.
    static func handshakeFailure(_ error: Error) -> DownReason {
        switch error {
        case ClientError.decoding(let what): return .unreadableAnswer(what)
        case ClientError.timeout: return .handshakeFailed("timeout")
        case ClientError.connectionLost, ClientError.notConnected: return .handshakeFailed("closed")
        case ClientError.rpc: return .handshakeFailed("rejected")
        default: return .handshakeFailed("other")
        }
    }

    /// While the registry is unavailable: re-probe diagnostics.status with the reconnect
    /// backoff. On success, move to `.connected` and tell models to refetch.
    private func probeRegistry(_ conn: UnixSocketConnection) async {
        var attempt = 1
        while !Task.isCancelled {
            await reconnectSleeper(policy.delay(forAttempt: attempt))
            if Task.isCancelled || connection !== conn { return }
            attempt += 1
            do {
                let status: StatusResult = try await rawCall("diagnostics.status", NoParams())
                if status.apiVersion != tadpoleAPIVersion {
                    recoveredIncompatible = [status.apiVersion]
                    conn.close()
                    return
                }
                publish(.connected(status))
                events.yield(.connected)
                return
            } catch ClientError.rpc(let e) where e.data.kind == "registry_unavailable" {
                continue
            } catch ClientError.timeout {
                continue
            } catch ClientError.decoding(let path) {
                recoveredUnreadable = path
                conn.close()
                return
            } catch {
                return  // connection lost: the session loop reconnects
            }
        }
    }

    /// diagnostics.status, then events.subscribe for every topic. A registry_unavailable
    /// status still subscribes: the daemon is reachable and notifications may resume.
    private func handshake() async throws -> ConnectionState {
        var state: ConnectionState
        do {
            let status: StatusResult = try await rawCall("diagnostics.status", NoParams())
            state = .connected(status)
        } catch ClientError.rpc(let e) where e.data.kind == "registry_unavailable" {
            state = .registryUnavailable
        }
        let _: SubscribeResult = try await rawCall("events.subscribe", SubscribeParams(topics: Self.allTopics))
        return state
    }

    /// The peer closed (or we did). Requests in flight on this connection can never be
    /// answered, so fail them now instead of waiting for the request timeout.
    private func readerEnded(_ conn: UnixSocketConnection) {
        if connection === conn { failPending(with: ClientError.connectionLost) }
    }

    private func teardown(_ conn: UnixSocketConnection) {
        if connection === conn { connection = nil }
        failPending(with: ClientError.connectionLost)
    }

    // MARK: Calls

    /// Sends one request and decodes its result. Throws `ClientError`.
    /// `timeout` nil means `requestTimeout`.
    ///
    /// `cancellable` is for reads only (ADR-4): when the calling task is cancelled the call throws `CancellationError`
    /// at once and its slot is free; an answer that comes later is ignored. A call that changes something is never
    /// cancellable: the request has left, so the person must be told it "may have happened" (the wording of
    /// `connectionLost` and `timeout`), and it ends only by its answer, a lost connection or its timeout.
    public func call<P: Codable & Sendable, R: Codable & Sendable>(
        _ method: String, _ params: P, as: R.Type = R.self, timeout: Duration? = nil, cancellable: Bool = false
    ) async throws -> R {
        guard state.isConnected else { throw ClientError.notConnected }
        return try await rawCall(method, params, timeout: timeout, cancellable: cancellable)
    }

    private func rawCall<P: Codable & Sendable, R: Codable & Sendable>(
        _ method: String, _ params: P, timeout: Duration? = nil, cancellable: Bool = false
    ) async throws -> R {
        guard let conn = connection else { throw ClientError.notConnected }
        let id = RequestId.int(nextId)
        nextId += 1
        let payload: Data
        do {
            payload = try encoder.encode(RPCRequest(id: id, method: method, params: params))
        } catch {
            throw ClientError.decoding("encode \(P.self)")
        }

        let timeout = timeout ?? requestTimeout
        let data: Data
        if cancellable {
            // Nothing is sent for a task that is already cancelled. The request is registered before this task
            // suspends, so a cancel that arrives at any later moment finds it.
            if Task.isCancelled { throw CancellationError() }
            data = try await withTaskCancellationHandler {
                try await withCheckedThrowingContinuation {
                    register($0, id: id, on: conn, payload: payload, timeout: timeout)
                }
            } onCancel: {
                Task { await self.cancelRead(id) }
            }
        } else {
            data = try await withCheckedThrowingContinuation {
                register($0, id: id, on: conn, payload: payload, timeout: timeout)
            }
        }
        do {
            return try decoder.decode(RPCResponse<R>.self, from: data).result
        } catch {
            throw ClientError.decoding(Self.describe(error, as: R.self))
        }
    }

    /// Arms a request's timeout, queues its write and records it as waiting. Runs on the actor, inside the continuation
    /// body, so nothing can answer or cancel the request before it is recorded.
    private func register(
        _ continuation: CheckedContinuation<Data, Error>, id: RequestId, on conn: UnixSocketConnection, payload: Data,
        timeout: Duration
    ) {
        // The timeout is armed before the write is queued, and the write never runs on this actor: a daemon that is
        // not reading (an inline removal) can block it for as long as it likes (swift-audit B3, G).
        var request = Pending(continuation: continuation, connection: conn)
        request.timeout = timeout
        request.timer = timer(timeout) { [weak self] in await self?.expire(id) }
        request.write = conn.enqueue(payload) { [weak self] failure in
            guard let failure else { return }
            Task { await self?.writeFailed(id, failure) }
        }
        pending[id] = request
    }

    private func expire(_ id: RequestId) { drop(id, throwing: ClientError.timeout) }

    /// The task of a read was cancelled: it ends now and frees its slot. A reply that still arrives matches nothing and
    /// is ignored. Its write is not touched: nothing half sent is abandoned (the writer finishes the message), and the
    /// connection, with every other request on it (a removal may be running), stays up. If the write is still stuck
    /// after the request's own timeout, a timer gives the connection up, as `expire` does for a request that is not
    /// cancelled.
    private func cancelRead(_ id: RequestId) {
        guard let request = pending.removeValue(forKey: id) else { return }
        request.timer?.cancel()
        request.continuation.resume(throwing: CancellationError())
        if let write = request.write, !write.isDone {
            let conn = request.connection
            _ = timer(request.timeout) { if !write.isDone { conn.close() } }
        }
    }

    private func drop(_ id: RequestId, throwing error: Error) {
        guard let request = pending.removeValue(forKey: id) else { return }
        request.timer?.cancel()
        request.continuation.resume(throwing: error)
        // Half a request on the wire: nothing written after it could be read as a message. End this connection; the
        // run loop reconnects.
        if let write = request.write, !write.isDone { request.connection.close() }
    }

    /// The write of a request failed. `notConnected` means nothing left, so nothing can have changed; `connectionLost`
    /// means part of it may have been read.
    private func writeFailed(_ id: RequestId, _ error: ClientError) {
        guard let request = pending.removeValue(forKey: id) else { return }
        request.timer?.cancel()
        request.continuation.resume(throwing: error)
    }

    private func failPending(with error: ClientError) {
        let all = pending
        pending = [:]
        for (_, request) in all {
            request.timer?.cancel()
            request.continuation.resume(throwing: error)
        }
    }

    // MARK: Incoming

    private struct Probe: Decodable {
        let id: RequestId?
        let method: String?
        let error: ProbeError?
    }

    /// An error reply as it may arrive. The schema gives every error a `data.kind`; a reply without it must still end
    /// its request now, not leave the caller waiting for the timeout.
    private struct ProbeError: Decodable {
        let code: Int
        let message: String
        let data: ErrorData?

        var rpcError: RPCError {
            RPCError(code: code, message: message, data: data ?? ErrorData(kind: "unknown", details: nil))
        }
    }

    private func receive(_ line: Data) {
        guard let probe = try? decoder.decode(Probe.self, from: line) else { return }
        if let method = probe.method, probe.id == nil {
            if let note = try? ServerNotification.decode(method: method, line: line, using: decoder) {
                events.yield(.notification(note))
            }
            return
        }
        // An error with a null id (for example parse_error) matches no request.
        guard let id = probe.id, let request = pending.removeValue(forKey: id) else { return }
        request.timer?.cancel()
        let continuation = request.continuation
        if let error = probe.error {
            continuation.resume(throwing: ClientError.rpc(error.rpcError))
        } else {
            continuation.resume(returning: line)
        }
    }

    /// A reply over the size cap was dropped as it arrived. Its request, found by the id at the start of the line, fails
    /// with `replyTooLarge` and the connection stays up: a reconnect would only ask for the same thing again (ADR-4).
    /// A line with no id is a notification, which is only a hint: it becomes a resync, so nothing is missed.
    private func receiveTooLarge(head: Data) {
        log(ConnectionLogEntry(category: .replyTooLarge))
        guard let number = LineFramer.requestId(inHead: head) else {
            events.yield(.notification(.resync(Resync(subscriptionId: "app", seq: 0, reason: .eventsDropped))))
            return
        }
        guard let request = pending.removeValue(forKey: .int(number)) else { return }
        request.timer?.cancel()
        request.continuation.resume(throwing: ClientError.replyTooLarge)
    }

    /// Type and coding path only. Never the message content.
    private static func describe(_ error: Error, as type: Any.Type) -> String {
        guard let e = error as? DecodingError else { return "\(type)" }
        let path: [CodingKey]
        switch e {
        case .typeMismatch(_, let c), .valueNotFound(_, let c), .dataCorrupted(let c):
            path = c.codingPath
        // The context of a missing key ends at its container; the key is the useful part of the path.
        case .keyNotFound(let key, let c): path = c.codingPath + [key]
        @unknown default: path = []
        }
        return "\(type) at \(path.map(\.stringValue).joined(separator: "."))"
    }
}
