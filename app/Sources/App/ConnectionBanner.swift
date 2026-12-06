import TreepoolClient

/// What the connection-state banner says. A pure function of the connection and
/// launch agent state, so it is tested without any UI.
public struct ConnectionBanner: Equatable, Sendable {
    public enum Severity: Sendable, Equatable { case info, warning, error }
    public enum Action: Sendable, Equatable {
        /// Register the launchd agent. Only ever run from a user click.
        case startService
        /// The agent is registered but waiting for approval in System Settings.
        case approveInSystemSettings
    }

    public let severity: Severity
    public let title: String
    public let message: String
    public let action: Action?

    public init(severity: Severity, title: String, message: String, action: Action? = nil) {
        self.severity = severity
        self.title = title
        self.message = message
        self.action = action
    }

    /// nil means everything is fine and no banner is shown.
    public static func make(state: ConnectionState, launchAgent: LaunchAgentStatus) -> ConnectionBanner? {
        switch state {
        case .idle, .connecting:
            return ConnectionBanner(severity: .info, title: "Connecting", message: "Looking for the Treepool service.")
        case .connected(let status):
            switch status.registry.state {
            case .ok: return nil
            case .rebuilding:
                return ConnectionBanner(
                    severity: .info, title: "Rebuilding registry",
                    message: "The service is rebuilding its registry. Lists may be incomplete for a moment.")
            case .error:
                return ConnectionBanner(
                    severity: .warning, title: "Registry problem",
                    message: "The service reports a registry error. Data shown may be out of date.")
            }
        case .registryUnavailable:
            return ConnectionBanner(
                severity: .warning, title: "Registry unavailable",
                message: "The service is running but cannot read its registry.")
        case .incompatible(let supported):
            let have = supported.isEmpty ? "" : " It supports \(supported.joined(separator: ", "))."
            return ConnectionBanner(
                severity: .error, title: "Service version mismatch",
                message: "This app speaks \(treepoolAPIVersion).\(have) Update Treepool.")
        case .daemonDown(let reason, _):
            return ConnectionBanner(
                severity: .error, title: "Treepool service is not running",
                message: downMessage(reason), action: action(for: launchAgent))
        }
    }

    private static func downMessage(_ reason: DownReason) -> String {
        switch reason {
        case .socketMissing: return "The service socket does not exist. Retrying automatically."
        case .refused: return "The service socket exists but nothing answers. Retrying automatically."
        case .permissionDenied: return "The service socket is not readable by this user."
        case .connectionLost: return "The connection to the service was lost. Reconnecting."
        case .handshakeFailed: return "The service did not answer the status check. Retrying automatically."
        case .unreachable: return "The service cannot be reached. Retrying automatically."
        }
    }

    private static func action(for agent: LaunchAgentStatus) -> Action? {
        switch agent {
        case .notRegistered: return .startService
        case .requiresApproval: return .approveInSystemSettings
        case .enabled, .notFound: return nil
        }
    }
}
