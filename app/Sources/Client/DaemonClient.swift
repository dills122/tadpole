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
    private let decoder = TadpoleCoding.makeDecoder()
    private let encoder = TadpoleCoding.makeEncoder()

    private let states = Broadcaster<ConnectionState>(initial: .idle, replayLatest: true)
    private let events = Broadcaster<ClientEvent>(replayLatest: false)

    private var runTask: Task<Void, Never>?
    private var connection: UnixSocketConnection?
    private var nextId = 1
    private var pending: [RequestId: CheckedContinuation<Data, Error>] = [:]

    public init(
        socketPath: String,
        policy: ReconnectPolicy = .standard,
        requestTimeout: Duration = .seconds(10)
    ) {
        self.socketPath = socketPath
        self.policy = policy
        self.requestTimeout = requestTimeout
    }

    // MARK: Observation

    /// Latest state, readable without awaiting.
    public nonisolated var state: ConnectionState { states.current ?? .idle }

    /// Yields the current state, then every change.
    public nonisolated func stateUpdates() -> AsyncStream<ConnectionState> { states.stream() }

    /// Yields `.connected` after each (re)subscription and every server notification.
    public nonisolated func eventUpdates() -> AsyncStream<ClientEvent> { events.stream() }

    // MARK: Lifecycle

    public func start() {
        guard runTask == nil else { return }
        runTask = Task { [weak self] in await self?.runLoop() }
    }

    public func stop() async {
        let task = runTask
        runTask = nil
        task?.cancel()
        connection?.close()
        await task?.value
        failPending(with: ClientError.connectionLost)
        states.yield(.idle)
    }

    private func runLoop() async {
        var failures = 0
        while !Task.isCancelled {
            states.yield(.connecting(attempt: failures))
            let outcome = await runSession()
            if Task.isCancelled { return }
            switch outcome {
            case .ended(let sawConnected):
                // A session that came up resets the backoff.
                failures = sawConnected ? 1 : failures + 1
                states.yield(.daemonDown(.connectionLost, attempt: failures))
            case .down(let reason):
                failures += 1
                states.yield(.daemonDown(reason, attempt: failures))
            case .incompatible(let supported):
                failures += 1
                states.yield(.incompatible(supported: supported))
            }
            try? await Task.sleep(for: policy.delay(forAttempt: failures))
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
            for await line in conn.lines { await self?.receive(line) }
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
            return .down(.handshakeFailed("\(error)"))
        }

        if case .connected(let status) = connectedState, status.apiVersion != tadpoleAPIVersion {
            conn.close()
            await reader.value
            teardown(conn)
            return .incompatible([status.apiVersion])
        }

        states.yield(connectedState)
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
        return .ended(sawConnected: true)
    }

    private var recoveredIncompatible: [String]?

    /// While the registry is unavailable: re-probe diagnostics.status with the reconnect
    /// backoff. On success, move to `.connected` and tell models to refetch.
    private func probeRegistry(_ conn: UnixSocketConnection) async {
        var attempt = 1
        while !Task.isCancelled {
            try? await Task.sleep(for: policy.delay(forAttempt: attempt))
            if Task.isCancelled || connection !== conn { return }
            attempt += 1
            do {
                let status: StatusResult = try await rawCall("diagnostics.status", NoParams())
                if status.apiVersion != tadpoleAPIVersion {
                    recoveredIncompatible = [status.apiVersion]
                    conn.close()
                    return
                }
                states.yield(.connected(status))
                events.yield(.connected)
                return
            } catch ClientError.rpc(let e) where e.data.kind == "registry_unavailable" {
                continue
            } catch ClientError.timeout {
                continue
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
    public func call<P: Codable & Sendable, R: Codable & Sendable>(
        _ method: String, _ params: P, as: R.Type = R.self
    ) async throws -> R {
        guard state.isConnected else { throw ClientError.notConnected }
        return try await rawCall(method, params)
    }

    private func rawCall<P: Codable & Sendable, R: Codable & Sendable>(_ method: String, _ params: P) async throws -> R {
        guard let conn = connection else { throw ClientError.notConnected }
        let id = RequestId.int(nextId)
        nextId += 1
        let payload: Data
        do {
            payload = try encoder.encode(RPCRequest(id: id, method: method, params: params))
        } catch {
            throw ClientError.decoding("encode \(P.self)")
        }

        let timeout = requestTimeout
        let data: Data = try await withCheckedThrowingContinuation { continuation in
            pending[id] = continuation
            do {
                try conn.send(payload)
            } catch {
                // `send` says whether anything left: `notConnected` means never sent, so
                // nothing can have changed; `connectionLost` means it may have been read.
                pending[id] = nil
                continuation.resume(throwing: (error as? ClientError) ?? ClientError.connectionLost)
                return
            }
            Task { [weak self] in
                try? await Task.sleep(for: timeout)
                await self?.expire(id)
            }
        }
        do {
            return try decoder.decode(RPCResponse<R>.self, from: data).result
        } catch {
            throw ClientError.decoding(Self.describe(error, as: R.self))
        }
    }

    private func expire(_ id: RequestId) {
        pending.removeValue(forKey: id)?.resume(throwing: ClientError.timeout)
    }

    private func failPending(with error: ClientError) {
        let all = pending
        pending = [:]
        for (_, c) in all { c.resume(throwing: error) }
    }

    // MARK: Incoming

    private struct Probe: Decodable {
        let id: RequestId?
        let method: String?
        let error: RPCError?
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
        guard let id = probe.id, let continuation = pending.removeValue(forKey: id) else { return }
        if let error = probe.error {
            continuation.resume(throwing: ClientError.rpc(error))
        } else {
            continuation.resume(returning: line)
        }
    }

    /// Type and coding path only. Never the message content.
    private static func describe(_ error: Error, as type: Any.Type) -> String {
        guard let e = error as? DecodingError else { return "\(type)" }
        let path: [CodingKey]
        switch e {
        case .typeMismatch(_, let c), .valueNotFound(_, let c), .keyNotFound(_, let c), .dataCorrupted(let c):
            path = c.codingPath
        @unknown default: path = []
        }
        return "\(type) at \(path.map(\.stringValue).joined(separator: "."))"
    }
}
