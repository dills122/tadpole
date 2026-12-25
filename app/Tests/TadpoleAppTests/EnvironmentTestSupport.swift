import Foundation
import TadpoleCleanup
import TadpoleClient
import TadpoleCore
import TadpoleEnroll
import TadpoleRemove
import TadpoleRepos
import TadpoleSettings
import TadpoleSetup
import TadpoleTestSupport
@testable import TadpoleApp

/// Window render tests can show Launchers without ever opening the settings form.
private struct WindowTestShim: ShimProbe {
    func check() -> ShimState { .installed(dir: "/fixtures/shimbin") }
}

/// Builds the models the way `main` does, over an `AppEnvironment` of daemon adapters on a scratch client, and replaces only
/// what a test names. The guard is a fresh one, never the process-wide one, and the first-launch flag is in memory.
extension AppEnvironment {
    @MainActor
    static func testing(
        client: DaemonClient, registrar: LaunchAgentRegistrar = NoLaunchd(), firstLaunch: FirstLaunchStore = MemoryFirstLaunchStore(),
        workGuard: WorkGuard = WorkGuard(), loginItem: LoginItemControl = UnavailableLoginItem(), setup: SetupModel = .unavailable,
        aboutSource: AboutSource = .none, launchers: LaunchersModel = .unavailable,
        reposSource: ReposSource? = nil, cleanupPerformer: CleanupPerformer? = nil, spaceSource: WorktreesSource? = nil,
        worktreesSource: WorktreesSource? = nil, settingsPerformer: SettingsPerformer? = nil,
        worktreeRemoval: WorktreeRemovalPerformer? = nil, forceRemoval: ForceRemovalPerformer? = nil
    ) -> AppEnvironment {
        var environment = AppEnvironment.daemonBacked(
            client: client, registrar: registrar, firstLaunch: firstLaunch, workGuard: workGuard, loginItem: loginItem,
            setup: setup, aboutSource: aboutSource, launchers: launchers)
        environment.shimProbe = WindowTestShim()
        if let reposSource { environment.reposSource = reposSource }
        if let cleanupPerformer { environment.cleanup = cleanupPerformer }
        if let spaceSource { environment.spaceSource = spaceSource }
        if let worktreesSource { environment.worktreesSource = worktreesSource }
        if let settingsPerformer { environment.settings = settingsPerformer }
        if let worktreeRemoval { environment.worktreeRemoval = worktreeRemoval }
        if let forceRemoval { environment.forceRemoval = forceRemoval }
        return environment
    }
}

extension AppModel {
    /// The labels the tests have always used; each one replaces one part of the environment.
    @MainActor
    convenience init(
        client: DaemonClient, registrar: LaunchAgentRegistrar, firstLaunch: FirstLaunchStore = MemoryFirstLaunchStore(),
        reposSource: ReposSource? = nil, cleanupPerformer: CleanupPerformer? = nil, loginItem: LoginItemControl = UnavailableLoginItem(),
        spaceSource: WorktreesSource? = nil, setup: SetupModel = .unavailable, aboutSource: AboutSource = .none,
        worktreeRemoval: WorktreeRemovalPerformer? = nil, forceRemoval: ForceRemovalPerformer? = nil,
        workGuard: WorkGuard = WorkGuard(), launchers: LaunchersModel = .unavailable, worktreesSource: WorktreesSource? = nil
    ) {
        self.init(environment: .testing(
            client: client, registrar: registrar, firstLaunch: firstLaunch, workGuard: workGuard, loginItem: loginItem, setup: setup,
            aboutSource: aboutSource, launchers: launchers, reposSource: reposSource, cleanupPerformer: cleanupPerformer,
            spaceSource: spaceSource, worktreesSource: worktreesSource, worktreeRemoval: worktreeRemoval, forceRemoval: forceRemoval))
    }
}

extension WindowWorkspace {
    @MainActor
    convenience init(
        client: DaemonClient, cleanupPerformer: CleanupPerformer? = nil, spaceSource: WorktreesSource? = nil,
        loginItem: LoginItemControl = UnavailableLoginItem(), worktreesSource: WorktreesSource? = nil,
        settingsPerformer: SettingsPerformer? = nil
    ) {
        self.init(environment: .testing(
            client: client, loginItem: loginItem, cleanupPerformer: cleanupPerformer, spaceSource: spaceSource,
            worktreesSource: worktreesSource, settingsPerformer: settingsPerformer))
    }
}
