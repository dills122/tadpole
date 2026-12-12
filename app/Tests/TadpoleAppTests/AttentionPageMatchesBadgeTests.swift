import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleSettings
@testable import TadpoleApp

/// swift-audit C1 item D3 (#742): the Attention page and the sidebar badge count the same groups.
final class AttentionPageMatchesBadgeTests: XCTestCase {
    private func status(_ items: [[String: Any]]) throws -> StatusResult {
        try golden("diagnostics.status", edit: { (r: inout [String: Any]) in r["attention"] = items })
    }

    private func item(_ kind: String, repo: String? = nil, volume: String? = nil) -> [String: Any] {
        ["kind": kind, "repo_id": repo.map { $0 as Any } ?? NSNull(), "worktree_id": NSNull(), "volume_id": volume.map { $0 as Any } ?? NSNull()]
    }

    private func lines(_ items: [[String: Any]]) throws -> [AttentionLine] {
        SettingsPresentation.attentionLines(status: try status(items), repos: [], shim: .installed(dir: "/x"), serviceDown: false)
    }

    func testOneUnpluggedDiskIsOneLineHoweverManyRepositoriesAreOnIt() throws {
        let items = [item("volume_offline", repo: "repo_a", volume: "vol_external"), item("volume_offline", repo: "repo_b", volume: "vol_external")]
        let page = try lines(items)
        XCTAssertEqual(page.count, 1)
        XCTAssertEqual(page.count, AttentionGroups.count(try status(items).attention))
    }

    func testTwoDisksAreTwoLines() throws {
        let items = [item("volume_offline", repo: "repo_a", volume: "vol_external"), item("volume_offline", repo: "repo_a", volume: "vol_internal")]
        XCTAssertEqual(try lines(items).count, 2)
    }

    func testTheServiceTroubleIsOneLineWhateverRepositoriesItNames() throws {
        let items = [item("daemon_trouble"), item("daemon_trouble", repo: "repo_a"), item("daemon_trouble", repo: "repo_b")]
        let page = try lines(items)
        XCTAssertEqual(page.map(\.source), [.daemon(.daemonTrouble)])
        XCTAssertEqual(page.count, AttentionGroups.count(try status(items).attention))
    }

    func testPageAndBadgeAgreeOnAMixedStatus() throws {
        let items = [
            item("volume_offline", repo: "repo_a", volume: "vol_external"), item("volume_offline", repo: "repo_b", volume: "vol_external"),
            item("low_space", volume: "vol_internal"), item("low_space", volume: "vol_internal"),
            item("repo_moved", repo: "repo_a"), item("repo_moved", repo: "repo_b"),
            item("daemon_trouble"), item("daemon_trouble", repo: "repo_a"),
            item("missed_coverage", repo: "repo_a"), item("missed_coverage", repo: "repo_a"), item("missed_coverage", repo: "repo_b"),
        ]
        XCTAssertEqual(try lines(items).count, AttentionGroups.count(try status(items).attention))
    }
}
