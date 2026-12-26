import TadpoleClient
import TadpoleSettings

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
                    severity: .info, title: "Rebuilding the repository list",
                    message: "The service is rebuilding its list of repositories. Lists may be incomplete for a moment.")
            case .error, .unrecognized:
                // A state this app has not heard of (ADR-1.2) is worded with the cautious one: lists may be out of date.
                return ConnectionBanner(
                    severity: .warning, title: "Problem with the repository list",
                    message: "The service reports a problem with its list of repositories. What you see may be out of date.")
            }
        case .registryUnavailable:
            return ConnectionBanner(
                severity: .warning, title: "Repository list unavailable",
                message: "The service is running but cannot read its list of repositories.")
        case .incompatible(let supported):
            let have = supported.isEmpty ? "" : " It supports \(supported.joined(separator: ", "))."
            return ConnectionBanner(
                severity: .error, title: "Service version mismatch",
                message: "This app speaks \(tadpoleAPIVersion).\(have) Update Tadpole.")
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
        // The by-hand way, named once: the CLI's service command, not the daemon's own name.
        let byHand = "run `~/.tadpole/bin/tadpole service start` in a terminal"
        let how = switch agent {
        case .notRegistered: "\(git) Choose Start service to run it at login, or start it yourself: \(byHand)."
        case .requiresApproval: "\(git) Approve it in System Settings, or start it yourself: \(byHand)."
        case .enabled: "\(git) It should start on its own; if it does not, start it yourself: \(byHand)."
        case .notFound: "\(git) To start it, \(byHand)."
        }
        return "\(how) \(ServiceGuidance.ifMissing)"
    }

    private static func downMessage(_ reason: DownReason) -> String {
        switch reason {
        case .socketMissing: return "The app cannot find the service. It keeps trying by itself."
        case .refused: return "The service is not answering. The app keeps trying by itself."
        case .permissionDenied: return "This Mac user is not allowed to reach the service."
        case .connectionLost: return "The app lost its connection to the service and is reconnecting."
        // Unreadable and failed handshakes keep the one sentence they had; their wording is the owner's to change (ADR-1, held).
        case .handshakeFailed, .unreadableAnswer: return "The service did not answer as expected. The app keeps trying by itself."
        case .unreachable: return "The app cannot reach the service. It keeps trying by itself."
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
