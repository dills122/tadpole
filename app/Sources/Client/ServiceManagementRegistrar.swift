import Foundation

#if canImport(ServiceManagement)
import ServiceManagement

/// Real registration through SMAppService. Compiled into the app and constructed only
/// by the app entry point. NO TEST may construct or call it: it edits the owner's
/// login items. Tests inject a fake `LaunchAgentRegistrar` instead
/// (a guard test fails if a test file names this type).
///
/// The plist must ship inside the app bundle at Contents/Library/LaunchAgents/. Until
/// packaging (item 6.1) provides it, `status()` reports `.notFound` and `register()` throws.
public struct ServiceManagementLaunchAgentRegistrar: LaunchAgentRegistrar {
    public let plistName: String

    public init(plistName: String = "dev.treepool.daemon.plist") {
        self.plistName = plistName
    }

    public func status() -> LaunchAgentStatus {
        switch SMAppService.agent(plistName: plistName).status {
        case .notRegistered: return .notRegistered
        case .enabled: return .enabled
        case .requiresApproval: return .requiresApproval
        case .notFound: return .notFound
        @unknown default: return .notFound
        }
    }

    public func register() throws { try SMAppService.agent(plistName: plistName).register() }
    public func unregister() throws { try SMAppService.agent(plistName: plistName).unregister() }
}
#endif
