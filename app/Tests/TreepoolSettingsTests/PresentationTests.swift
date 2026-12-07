import XCTest
import TreepoolClient
@testable import TreepoolSettings

final class PresentationTests: XCTestCase {
    func present(
        shim: ShimState = .first(dir: "/s"), serviceDown: Bool = false,
        settings: (inout [String: Any]) -> Void = { _ in }, status: (inout [String: Any]) -> Void = { _ in }
    ) throws -> SettingsPresentation {
        let s: SettingsGetResult = try golden("settings.get", edit: settings)
        let st: StatusResult = try golden("diagnostics.status", edit: status)
        let repos = try (golden("repos.list") as ReposListResult).repos
        return .make(app: s.app, overrides: s.repoOverrides, status: st, repos: repos, shim: shim, serviceDown: serviceDown)
    }

    func testGoldenSettingsShowThirtyDaysAndTheMinimum() throws {
        let p = try present()
        XCTAssertEqual(p.inactivityDays, 30)
        XCTAssertTrue(p.inactivityText.contains("30 days"))
        XCTAssertTrue(p.inactivityText.contains("1 repository uses its own"))
        XCTAssertTrue(p.inactivityText.contains("never makes a worktree ready"))
        let disk = try XCTUnwrap(p.volumes.first { $0.id == "vol_internal" })
        XCTAssertEqual(disk.minimumGB, 20)
        XCTAssertEqual(disk.minimumText, "Minimum free space: 20.0 GB")
        XCTAssertEqual(disk.freeText, "182.4 GB free")
        XCTAssertFalse(disk.isBelowMinimum)
    }

    func testBelowMinimumIsFlaggedAndOfflineVolumeSaysOffline() throws {
        let p = try present(status: { r in
            var v = r["volumes"] as! [[String: Any]]
            v[0]["free_bytes"] = 5_000_000_000
            r["volumes"] = v
        })
        XCTAssertTrue(try XCTUnwrap(p.volumes.first { $0.id == "vol_internal" }).isBelowMinimum)
        let ext = try XCTUnwrap(p.volumes.first { $0.id == "vol_external" })
        XCTAssertEqual(ext.freeText, "offline")
        XCTAssertEqual(ext.minimumText, "No minimum set")
        XCTAssertNil(ext.minimumGB)
    }

    func testUnknownFreeSpaceIsNeverBelowMinimum() throws {
        let p = try present(status: { r in
            var v = r["volumes"] as! [[String: Any]]
            v[0]["free_bytes"] = NSNull()
            r["volumes"] = v
        })
        let v = try XCTUnwrap(p.volumes.first { $0.id == "vol_internal" })
        XCTAssertFalse(v.isBelowMinimum)
        XCTAssertEqual(v.freeText, "free space not known")
    }

    func testPausedStateNamesPausedRepos() throws {
        let p = try present()
        XCTAssertEqual(p.pausedRepos, ["renderer"])
        XCTAssertTrue(p.pausedText.contains("renderer"))
        XCTAssertTrue(p.pausedText.contains("plain Git"))
    }

    func testDaemonAttentionItemsUseNamesNotIds() throws {
        let p = try present()
        let titles = p.attention.map(\.title)
        XCTAssertTrue(titles.contains("A worktree in acme-web was not created through Tadpole."), "\(titles)")
        XCTAssertTrue(titles.contains("/Volumes/Work is offline."), "\(titles)")
    }

    func testLowSpaceAttentionNamesTheVolume() throws {
        let p = try present(status: { r in
            r["attention"] = [["kind": "low_space", "repo_id": NSNull(), "worktree_id": NSNull(), "volume_id": "vol_internal"]]
        })
        XCTAssertEqual(p.attention.first?.title, "Free space is low on /.")
        XCTAssertEqual(p.attention.first?.source, .daemon(.lowSpace))
    }

    func testShimNotFirstIsAttentionAndNamesBothPaths() throws {
        let p = try present(shim: .notFirst(shimDir: "/opt/tadpole/bin", firstGit: "/usr/bin/git"))
        let line = try XCTUnwrap(p.attention.first { $0.source == .shim })
        XCTAssertEqual(line.title, "The Tadpole shim is not first on PATH.")
        XCTAssertTrue(line.detail.contains("/usr/bin/git"))
        XCTAssertTrue(line.detail.contains("/opt/tadpole/bin"))
        XCTAssertTrue(line.detail.contains("its own PATH"), "says whose PATH was checked")
    }

    func testShimMissingIsAttentionWithInstallCommand() throws {
        let p = try present(shim: .notFound(firstGit: nil))
        let line = try XCTUnwrap(p.attention.first { $0.source == .shim })
        XCTAssertTrue(line.detail.contains("treepool shim install --dir"))
    }

    func testShimFirstAddsNoAttention() throws {
        let p = try present(shim: .first(dir: "/s"))
        XCTAssertFalse(p.attention.contains { $0.source == .shim })
        XCTAssertTrue(p.shimText.contains("first"))
    }

    func testServiceDownWordingNeverNamesTheBackgroundProgram() throws {
        let p = try present(serviceDown: true)
        let text = (p.attention.map { $0.title + $0.detail } + [p.shimText, p.pausedText, p.lowSpaceText, p.inactivityText]).joined(separator: " ")
        XCTAssertFalse(text.contains("treepoold"))
        XCTAssertTrue(p.attention.first?.detail.contains("`treepool service start`") == true)
        XCTAssertEqual(p.attentionCount, p.attention.count)
    }

    func testModeWordsDifferAndDeclineSaysRunningTasksAreUntouched() throws {
        let warn = try present()
        XCTAssertTrue(warn.lowSpaceText.hasPrefix("Warn only"))
        let decline = try present(settings: { r in
            var a = r["app"] as! [String: Any]
            var l = a["low_space"] as! [String: Any]
            l["mode"] = "decline"
            a["low_space"] = l
            r["app"] = a
        })
        XCTAssertEqual(decline.lowSpaceMode, .decline)
        XCTAssertTrue(decline.lowSpaceText.contains("Running tasks and existing worktrees are untouched"))
    }
}
