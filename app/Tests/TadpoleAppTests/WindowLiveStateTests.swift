import XCTest
import TadpoleClient
import TadpoleRepos
import TadpoleSettings
import TadpoleTestSupport
@testable import TadpoleApp
@testable import TadpoleCleanup

/// Audit items J and K (#722, #726 L1): the window tells its open screens when the service goes away or comes back.
@MainActor
final class WindowLiveStateTests: XCTestCase {
    private final class CountingSettings: SettingsPerformer, @unchecked Sendable {
        private let lock = NSLock()
        private var _settings = 0
        var settingsReads: Int { lock.withLock { _settings } }
        func settings() async throws -> SettingsGetResult {
            lock.withLock { _settings += 1 }
            return try goldenResult("settings.get")
        }
        func status() async throws -> StatusResult { try goldenResult("diagnostics.status") }
        func repos() async throws -> [Repo] { (try goldenResult("repos.list") as ReposListResult).repos }
        func set(_ app: AppSettingsPatch) async throws -> SettingsView { try goldenResult("settings.set") }
    }

    private func workspace(_ performer: SettingsPerformer) -> WindowWorkspace {
        WindowWorkspace(client: DaemonClient(socketPath: "/tmp/made-up-live-state.sock"), settingsPerformer: performer)
    }

    func testTheSettingsPageReadsAgainWhenTheWindowReopensOrThePageIsComeBackTo() async throws {
        let performer = CountingSettings()
        let workspace = workspace(performer)
        await workspace.open(section: .settings)
        XCTAssertEqual(performer.settingsReads, 1)

        workspace.setVisible(false)
        for _ in 0..<100 { await Task.yield() }
        XCTAssertEqual(performer.settingsReads, 1, "a closed window reads nothing")
        workspace.setVisible(true)
        await Wait.until("reopening the window reads the page again") { performer.settingsReads == 2 }

        // Attention shares the model: moving between the two pages does not read again.
        workspace.navigate(to: .attention)
        for _ in 0..<100 { await Task.yield() }
        XCTAssertEqual(performer.settingsReads, 2)

        // A page nobody looks at is not followed; events were not heard meanwhile, so coming back reads at once.
        workspace.navigate(to: .overview)
        workspace.setVisible(false)
        workspace.setVisible(true)
        for _ in 0..<100 { await Task.yield() }
        XCTAssertEqual(performer.settingsReads, 2, "another section is showing: the settings page reads nothing")
        workspace.navigate(to: .settings)
        await Wait.until("coming back to the page reads it again") { performer.settingsReads == 3 }
        workspace.stop()
    }

    func testTheWindowTellsTheOpenCleanupWhenTheServiceIsLostAndTheNextReadMakesItCurrent() async throws {
        let list: CandidatesResult = try goldenResult("cleanup.candidates")
        let workspace = WindowWorkspace(
            client: DaemonClient(socketPath: "/tmp/made-up-live-state-cleanup.sock"),
            cleanupPerformer: ScriptedCleanupPerformer(lists: [list]))
        await workspace.openRepository("made-up-repo", section: .cleanup)
        let cleanup = try XCTUnwrap(workspace.cleanup)
        var rows: [CleanupPresentation.Row] { cleanup.presentation.groups.flatMap(\.rows) }
        XCTAssertFalse(rows.isEmpty)
        XCTAssertTrue(rows.allSatisfy(\.activityIsCurrent))

        workspace.setConnected(false)
        XCTAssertTrue(rows.allSatisfy { !$0.activityIsCurrent })
        workspace.setConnected(true)
        XCTAssertTrue(rows.allSatisfy { !$0.activityIsCurrent }, "back, but not read again yet")
        await cleanup.refresh()
        XCTAssertTrue(rows.allSatisfy(\.activityIsCurrent))
        workspace.stop()
    }
}
