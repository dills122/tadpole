import XCTest
import TadpoleClient
import TadpoleSettings
import TadpoleTestSupport
@testable import TadpoleApp

/// ADR-5.1 (swift-arch WP3): the badge and the Attention page are two readers of one status, so they cannot disagree.
/// No daemon and no read: the status is put in the store, as the handshake does.
@MainActor
final class StatusOneOwnerTests: XCTestCase {
    /// Serves the settings page's own reads. It has no `status()`: the page cannot ask for one.
    private final class Settings: SettingsPerformer, @unchecked Sendable {
        func settings() async throws -> SettingsGetResult { try goldenResult("settings.get") }
        func repos() async throws -> [Repo] { (try goldenResult("repos.list") as ReposListResult).repos }
        func set(_ app: AppSettingsPatch) async throws -> SettingsView { try goldenResult("settings.set") }
    }

    private func status(attention: Int) throws -> StatusResult {
        try goldenResult("diagnostics.status") { r in
            r["attention"] = Array((r["attention"] as! [[String: Any]]).prefix(attention))
        }
    }

    private func pageLines(_ model: AppModel) -> Int {
        let page = model.workspace.settings?.presentation.attention ?? []
        return page.filter { if case .daemon = $0.source { true } else { false } }.count
    }

    func testTheBadgeAndTheAttentionPageShowTheSameStatusRevision() async throws {
        let model = AppModel(environment: .testing(
            client: DaemonClient(socketPath: "/tmp/made-up-one-owner.sock"), settingsPerformer: Settings()))
        model.apply(.connected(try status(attention: 2)))
        await model.open(section: .attention)
        let revision = model.statusStore.revision
        XCTAssertEqual(model.attentionGroupCount, 2)
        XCTAssertEqual(pageLines(model), 2)

        // What an attention event ends in: the store reads again and applies the answer. Both readers move together.
        model.statusStore.connectionChanged(.connected(try status(attention: 1)))
        XCTAssertEqual(model.statusStore.revision, revision + 1)
        XCTAssertEqual(model.attentionGroupCount, 1)
        XCTAssertEqual(pageLines(model), 1, "the page shows the revision the badge shows")
        model.statusStore.connectionChanged(.connected(try status(attention: 0)))
        XCTAssertEqual(model.attentionGroupCount, 0)
        XCTAssertEqual(pageLines(model), 0)
        await model.stop()
    }

    func testTheBadgeClaimsNothingWhileTheServiceIsAwayAndThePageKeepsLastTimesLines() async throws {
        let model = AppModel(environment: .testing(
            client: DaemonClient(socketPath: "/tmp/made-up-one-owner-away.sock"), settingsPerformer: Settings()))
        model.apply(.connected(try status(attention: 2)))
        await model.open(section: .attention)
        model.apply(.daemonDown(.socketMissing, attempt: 1))
        XCTAssertEqual(model.attentionGroupCount, 0, "zero until the daemon has answered")
        XCTAssertNil(model.status)
        XCTAssertEqual(pageLines(model), 2, "a page that draws the last answer keeps it")
        await model.stop()
    }
}
