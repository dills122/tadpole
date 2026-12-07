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
            return ConnectionBanner(severity: .info, title: "Connecting", message: "Looking for the Tadpole service.")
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
                message: "This app speaks \(treepoolAPIVersion).\(have) Update Tadpole.")
        case .daemonDown(let reason, _):
            return ConnectionBanner(
                severity: .error, title: "Tadpole service is not running",
                message: downMessage(reason) + " " + howToStart(launchAgent), action: action(for: launchAgent))
        }
    }

    /// Plain Git keeps working with the service down, and the app never starts it by itself.
    /// With a registered agent the button is the way; otherwise the daemon is started by hand.
    static func howToStart(_ agent: LaunchAgentStatus) -> String {
        let git = "Git keeps working normally in the meantime."
        // The by-hand way, named once. Until the CLI's service command is merged (UX-1,
        // docs/alpha.md), it is the service program itself, run in a terminal.
        let byHand = "run `treepoold` in a terminal"
        switch agent {
        case .notRegistered: return "\(git) Choose Start service to run it at login, or start it yourself: \(byHand)."
        case .requiresApproval: return "\(git) Approve it in System Settings, or start it yourself: \(byHand)."
        case .enabled: return "\(git) It should start on its own; if it does not, start it yourself: \(byHand)."
        case .notFound: return "\(git) To start it, \(byHand)."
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
