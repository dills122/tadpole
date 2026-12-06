import Foundation

/// Where the daemon's launchd agent stands, as far as the app can tell.
public enum LaunchAgentStatus: Sendable, Equatable {
    case notRegistered
    /// Registered and allowed to run.
    case enabled
    /// Registered, but the user must approve it in System Settings.
    case requiresApproval
    /// The agent definition is not in the app bundle (for example a bare `swift run`).
    case notFound
}

/// Registers and unregisters the daemon's launchd agent. The app depends on this
/// protocol only. `register()` changes the user's login items, so it is called only
/// from an explicit user action, never at startup. Tests use a fake; the real
/// implementation (`ServiceManagementLaunchAgentRegistrar`) is compiled in and never
/// constructed by any test.
public protocol LaunchAgentRegistrar: Sendable {
    func status() -> LaunchAgentStatus
    func register() throws
    func unregister() throws
}

/// Where the daemon socket lives. Matches `socket_path` in diagnostics.status.
public enum SocketLocator {
    /// Environment override, for pointing a development build at a stub daemon.
    public static let environmentKey = "TREEPOOL_SOCKET"

    public static func defaultPath(
        environment: [String: String] = ProcessInfo.processInfo.environment,
        home: String = NSHomeDirectory()
    ) -> String {
        if let override = environment[environmentKey], !override.isEmpty { return override }
        return home + "/Library/Application Support/Treepool/treepool.sock"
    }
}
