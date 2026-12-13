import Foundation
import TadpoleApp
import TadpoleClient
import TadpoleCore
import TadpoleRepos
import TadpoleSettings
import TadpoleSetup

/// An in-memory first-launch flag: tests never touch UserDefaults.
final class MemoryFirstLaunchStore: FirstLaunchStore, @unchecked Sendable {
    private let lock = NSLock()
    private var decided: Bool
    init(decided: Bool = false) { self.decided = decided }
    var hasDecided: Bool { lock.withLock { decided } }
    func markDecided() { lock.withLock { decided = true } }
}

extension AppModel {
    /// A model over an `AppEnvironment` of daemon adapters on `client`, built the way `main` builds the real one. Each
    /// label replaces one part. The guard is a fresh one, never the process-wide one.
    @MainActor
    convenience init(
        client: DaemonClient, registrar: LaunchAgentRegistrar, firstLaunch: FirstLaunchStore = MemoryFirstLaunchStore(),
        reposSource: ReposSource? = nil, setup: SetupModel = .unavailable, workGuard: WorkGuard = WorkGuard(),
        launchers: LaunchersModel = .unavailable, shimProbe: ShimProbe? = nil
    ) {
        var environment = AppEnvironment.daemonBacked(
            client: client, registrar: registrar, firstLaunch: firstLaunch, workGuard: workGuard, setup: setup, launchers: launchers)
        if let reposSource { environment.reposSource = reposSource }
        if let shimProbe { environment.shimProbe = shimProbe }
        self.init(environment: environment)
    }
}
