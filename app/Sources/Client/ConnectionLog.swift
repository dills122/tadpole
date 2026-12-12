import Foundation

/// One line of the connection log: what the link to the service just became, and why (ADR-1.5, review S11).
///
/// The category is from a closed set and the detail is either a closed word or a model type with its coding path;
/// nothing the service said, no repository path or name, and no error text is ever in it (core tenet 15). The line
/// stays on this Mac (core tenet 10). A support reader can tell "the service is not running" (`socket_missing`,
/// `refused`) from "the service answered something this app cannot read" (`handshake_unreadable`).
public struct ConnectionLogEntry: Equatable, Sendable {
    public enum Category: String, CaseIterable, Sendable {
        case idle, connecting, connected
        case registryUnavailable = "registry_unavailable"
        case incompatible
        case socketMissing = "socket_missing"
        case refused
        case permissionDenied = "permission_denied"
        case connectionLost = "connection_lost"
        case unreachable
        case handshakeFailed = "handshake_failed"
        case handshakeUnreadable = "handshake_unreadable"
        /// Not a connection state: one answer was over the cap and was dropped (ADR-4). The link stays up.
        case replyTooLarge = "reply_too_large"
    }

    public let category: Category
    /// A closed word, or a model type and coding path. nil when the category says it all.
    public let detail: String?

    public init(category: Category, detail: String? = nil) {
        self.category = category
        self.detail = detail.map(Self.safe)
    }

    /// The entry for a connection state. Attempt counts are left out: a retry is not a change.
    public init(_ state: ConnectionState) {
        switch state {
        case .idle: self.init(category: .idle)
        case .connecting: self.init(category: .connecting)
        case .connected: self.init(category: .connected)
        case .registryUnavailable: self.init(category: .registryUnavailable)
        case .incompatible: self.init(category: .incompatible)
        case .daemonDown(let reason, _):
            switch reason {
            case .socketMissing: self.init(category: .socketMissing)
            case .refused: self.init(category: .refused)
            case .permissionDenied: self.init(category: .permissionDenied)
            case .connectionLost: self.init(category: .connectionLost)
            case .unreachable: self.init(category: .unreachable)
            case .handshakeFailed(let cause): self.init(category: .handshakeFailed, detail: cause)
            case .unreadableAnswer(let path): self.init(category: .handshakeUnreadable, detail: path)
            }
        }
    }

    /// The text written to the log: `category` or `category: detail`.
    public var text: String { detail.map { "\(category.rawValue): \($0)" } ?? category.rawValue }

    /// Keeps letters, digits and the few marks a type name and coding path use, and at most 120 of them, so a
    /// detail can never carry a path, a message or a name by accident.
    static func safe(_ detail: String) -> String {
        let allowed = Set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_. ")
        return String(String(detail.filter { allowed.contains($0) }).prefix(120))
    }

    /// The log call. The only value marked public is `text`, which is built above from a closed set.
    public static func writeToSystemLog(_ entry: ConnectionLogEntry) {
        AppLog.connection.info("Connection: \(entry.text, privacy: .public)")
    }
}
