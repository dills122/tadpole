import Foundation

/// The API version string this client speaks. Sent on every request.
public let tadpoleAPIVersion = "tadpole/0"

/// Wire coding: snake_case keys on the wire, camelCase in Swift.
public enum TadpoleCoding {
    public static func makeDecoder() -> JSONDecoder {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }

    public static func makeEncoder() -> JSONEncoder {
        let e = JSONEncoder()
        e.keyEncodingStrategy = .convertToSnakeCase
        return e
    }
}

// MARK: - Envelopes

public enum RequestId: Codable, Sendable, Hashable {
    case int(Int)
    case string(String)

    public init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if let i = try? c.decode(Int.self) {
            self = .int(i)
        } else {
            self = .string(try c.decode(String.self))
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .int(let i): try c.encode(i)
        case .string(let s): try c.encode(s)
        }
    }
}

public struct RPCRequest<P: Codable & Sendable>: Codable, Sendable {
    public let jsonrpc: String
    public let tadpole: String
    public let id: RequestId
    public let method: String
    public let params: P

    public init(id: RequestId, method: String, params: P) {
        self.jsonrpc = "2.0"
        self.tadpole = tadpoleAPIVersion
        self.id = id
        self.method = method
        self.params = params
    }
}

public struct RPCResponse<R: Codable & Sendable>: Codable, Sendable {
    public let jsonrpc: String
    public let id: RequestId
    public let result: R
}

public struct RPCNotification<P: Codable & Sendable>: Codable, Sendable {
    public let jsonrpc: String
    public let method: String
    public let params: P
}

public struct ErrorDetails: Codable, Sendable, Equatable {
    public let supported: [String]?
    public let requested: String?
    public let field: String?
    public let repoId: String?
    public let worktreeIds: [String]?
    public let volumeId: String?
    public let path: String?
    public let neededBytes: Int?
    public let availableBytes: Int?
}

public struct ErrorData: Codable, Sendable, Equatable {
    public let kind: String
    public let details: ErrorDetails?
}

public struct RPCError: Codable, Sendable, Equatable {
    public let code: Int
    public let message: String
    public let data: ErrorData
}

public struct ErrorResponse: Codable, Sendable, Equatable {
    public let jsonrpc: String
    public let id: RequestId?
    public let error: RPCError
}

// MARK: - Server notifications

/// Notifications are hints. They carry ids and never state, so a client refetches.
public enum ServerNotification: Sendable, Equatable {
    case repoChanged(RepoChanged)
    case worktreeChanged(WorktreeChanged)
    case attentionChanged(AttentionChanged)
    case settingsChanged(SettingsChanged)
    case resync(Resync)

    static func decode(method: String, line: Data, using decoder: JSONDecoder) throws -> ServerNotification? {
        switch method {
        case "events.repoChanged":
            return .repoChanged(try decoder.decode(RPCNotification<RepoChanged>.self, from: line).params)
        case "events.worktreeChanged":
            return .worktreeChanged(try decoder.decode(RPCNotification<WorktreeChanged>.self, from: line).params)
        case "events.attentionChanged":
            return .attentionChanged(try decoder.decode(RPCNotification<AttentionChanged>.self, from: line).params)
        case "events.settingsChanged":
            return .settingsChanged(try decoder.decode(RPCNotification<SettingsChanged>.self, from: line).params)
        case "events.resync":
            return .resync(try decoder.decode(RPCNotification<Resync>.self, from: line).params)
        default:
            return nil
        }
    }
}

// MARK: - Client errors

public enum ClientError: Error, Sendable, Equatable, CustomStringConvertible {
    /// No live connection, so the request was never sent. The client reconnects in the background.
    case notConnected
    /// The connection closed after the request was sent and before its answer arrived. The
    /// daemon may have carried it out.
    case connectionLost
    case timeout
    /// The daemon answered with a JSON-RPC error.
    case rpc(RPCError)
    /// A message did not match the models. Holds the type and coding path, never content.
    case decoding(String)
    case socketPathTooLong(Int)
    /// The daemon's answer was longer than the app reads (`UnixSocketConnection.maxLineBytes`). The request was sent
    /// and may have been carried out. The connection stays up; asking again gets the same answer.
    case replyTooLarge

    public var description: String {
        switch self {
        case .notConnected: return "daemon not connected"
        case .connectionLost: return "connection to the daemon was lost"
        case .timeout: return "the daemon did not answer in time"
        case .rpc(let e): return "daemon error \(e.data.kind): \(e.message)"
        case .decoding(let what): return "could not decode daemon message (\(what))"
        case .replyTooLarge: return "the daemon's answer was larger than the app reads"
        case .socketPathTooLong(let n): return "socket path is \(n) bytes, over the Unix limit"
        }
    }
}
