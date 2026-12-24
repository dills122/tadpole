import Foundation
import TadpoleCleanup
import TadpoleClient
import TadpoleCore
import TadpoleEnroll
import TadpoleRemove
import TadpoleRepos
import TadpoleSettings
import TadpoleSetup

/// Everything the app's models are built from, as one value that `main` builds (swift-arch WP4, ADR-6.5): the connection,
/// the process-wide guard and stores, and the adapters that reach the daemon. `AppModel` and `WindowWorkspace` take it and
/// build nothing of their own, so no model falls back to a real adapter or to a process-wide singleton on its own, and a
/// test replaces exactly the part it cares about.
///
/// `daemonBacked` is the one place a `Daemon…(client:)` adapter is built.
public struct AppEnvironment {
    public var client: DaemonClient
    public var registrar: LaunchAgentRegistrar
    public var firstLaunch: FirstLaunchStore
    /// The quit guard and the update client's shared state. `main` passes the app's one.
    public var workGuard: WorkGuard
    public var loginItem: LoginItemControl
    public var setup: SetupModel
    public var aboutSource: AboutSource
    public var launchers: LaunchersModel
    /// The one owner of `diagnostics.status` (ADR-5): the badge, the Attention page, the repositories list and the
    /// repository dialog read it, and none of them asks the service for the status.
    public var status: StatusStore

    public var reposSource: ReposSource
    public var repoActions: RepoActionsPerformer
    public var coverage: CoverageSource
    public var worktreeRemoval: WorktreeRemovalPerformer
    public var forceRemoval: ForceRemovalPerformer
    /// The open repository's worktrees table.
    public var worktreesSource: WorktreesSource
    /// The Space screen's list. The same read as `worktreesSource`; a separate field so a test can hold one of them.
    public var spaceSource: WorktreesSource
    public var cleanup: CleanupPerformer
    public var settings: SettingsPerformer
    /// Where the Settings page looks for the Git shim. The real one reads this process's PATH; a test passes its own
    /// instead of changing the PATH of the whole test process (#465 F3).
    public var shimProbe: ShimProbe = PathShimProbe()
    /// When the service's events make a list read again (issue #929): every subscriber gets its events through it.
    /// A test replaces it to hold its waits.
    public var refreshPolicy: RefreshPolicy
    /// What is really on screen, for `VisibleRefresh`. A test passes a fake, so no window of the machine is asked.
    public var screens: ScreenPresence
    public var visibleRefreshTiming: VisibleRefreshTiming

    /// Every adapter reads and writes through `client`. `loginItem`, `setup`, `aboutSource` and `launchers` default to the
    /// stand-ins that say they are not available (tests, previews); `main` passes the real ones.
    @MainActor
    public static func daemonBacked(
        client: DaemonClient, registrar: LaunchAgentRegistrar, firstLaunch: FirstLaunchStore, workGuard: WorkGuard,
        loginItem: LoginItemControl = UnavailableLoginItem(), setup: SetupModel = .unavailable,
        aboutSource: AboutSource = .none, launchers: LaunchersModel = .unavailable
    ) -> AppEnvironment {
        let status = StatusStore(client: client)
        return AppEnvironment(
            client: client, registrar: registrar, firstLaunch: firstLaunch, workGuard: workGuard, loginItem: loginItem,
            setup: setup, aboutSource: aboutSource, launchers: launchers, status: status,
            reposSource: DaemonReposSource(client: client), repoActions: DaemonRepoActions(client: client),
            coverage: DaemonCoverageSource(client: client, status: status), worktreeRemoval: DaemonWorktreeRemoval(client: client),
            forceRemoval: DaemonForceRemoval(client: client), worktreesSource: DaemonWorktreesSource(client: client),
            spaceSource: DaemonWorktreesSource(client: client), cleanup: DaemonCleanupPerformer(client: client),
            settings: DaemonSettingsPerformer(client: client), refreshPolicy: RefreshPolicy(), screens: AppKitScreenPresence(),
            visibleRefreshTiming: .standard)
    }
}
