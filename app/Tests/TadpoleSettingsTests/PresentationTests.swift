import XCTest
import TadpoleTestSupport
import TadpoleClient
@testable import TadpoleSettings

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

    /// Swift audit C4 (D12): a minimum set from the command line need not be a whole number of GB. The field shows the saved
    /// value exactly, a whole number can replace it, and the minimum can still be cleared.
    func testAFractionalMinimumIsShownExactlyAndAWholeNumberCanReplaceIt() throws {
        let p = try present(settings: { r in
            var low = (r["app"] as! [String: Any])["low_space"] as! [String: Any]
            low["volume_minimums"] = [["volume_id": "vol_internal", "minimum_free_bytes": 1_600_000_000]]
            var app = r["app"] as! [String: Any]
            app["low_space"] = low
            r["app"] = app
        })
        let row = try XCTUnwrap(p.volumes.first { $0.id == "vol_internal" })
        XCTAssertEqual(row.minimumText, "Minimum free space: 1.6 GB")
        XCTAssertEqual(SettingsContentView.fieldText(row, edited: nil), "1.6", "the field shows what is saved, not 2")
        XCTAssertTrue(SettingsContentView.canSave("2", saved: row.minimumGB), "2 GB differs from the saved 1.6 GB")
        XCTAssertTrue(row.hasMinimum, "Clear stays offered")
    }

    func testAWholeMinimumShowsAsAWholeNumber() throws {
        let row = try XCTUnwrap(try present().volumes.first { $0.id == "vol_internal" })
        XCTAssertEqual(SettingsContentView.fieldText(row, edited: nil), "20")
        XCTAssertEqual(SettingsContentView.fieldText(row, edited: "25"), "25", "what the person typed wins")
        XCTAssertFalse(SettingsContentView.canSave("20", saved: row.minimumGB))
        XCTAssertTrue(row.hasMinimum)
        XCTAssertFalse(try XCTUnwrap(try present().volumes.first { $0.id == "vol_external" }).hasMinimum)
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
        XCTAssertTrue(titles.contains("1 worktree in acme-web was made without Tadpole"), "\(titles)")
        XCTAssertTrue(titles.contains("/Volumes/Work is offline"), "\(titles)")
    }

    func testLowSpaceAttentionNamesTheVolume() throws {
        let p = try present(status: { r in
            r["attention"] = [["kind": "low_space", "repo_id": NSNull(), "worktree_id": NSNull(), "volume_id": "vol_internal"]]
        })
        XCTAssertEqual(p.attention.first?.title, "Free space is low on /")
        XCTAssertEqual(p.attention.first?.source, .daemon(.lowSpace))
    }

    func testShimNotFirstIsAttentionAndNamesBothPaths() throws {
        let p = try present(shim: .notFirst(shimDir: "/opt/tadpole/bin", firstGit: "/usr/bin/git"))
        let line = try XCTUnwrap(p.attention.first { $0.source == .shim })
        XCTAssertEqual(line.title, "The Tadpole shim is not first on PATH")
        XCTAssertEqual(
            line.detail, "/usr/bin/git runs before the shim in /opt/tadpole/bin, so new worktrees will not use Tadpole.")
        XCTAssertEqual(line.note, "This app checks its own PATH. A terminal or an agent program can have a different one.",
                       "says whose PATH was checked")
        XCTAssertEqual(line.actions, [.copy(title: "Copy the PATH line", text: "export PATH='/opt/tadpole/bin':\"$PATH\"")])
    }

    func testShimPathCopyQuotesTheDirectoryLiterallyAndExpandsOnlyPath() throws {
        let dir = #"/Volumes/Build$Tools/Pat's "bin"\$(date)"#
        let p = try present(shim: .notFirst(shimDir: dir, firstGit: "/usr/bin/git"))
        let line = try XCTUnwrap(p.attention.first { $0.source == .shim })
        let expected = #"export PATH='/Volumes/Build$Tools/Pat'\''s "bin"\$(date)':"$PATH""#
        XCTAssertEqual(line.actions, [.copy(title: "Copy the PATH line", text: expected)])
    }

    func testShimMissingIsAttentionWithInstallCommand() throws {
        let p = try present(shim: .notFound(firstGit: nil))
        let line = try XCTUnwrap(p.attention.first { $0.source == .shim })
        XCTAssertEqual(
            line.detail,
            "Nothing was found in ~/.tadpole/shimbin or on this app's PATH. Open Tadpole.app and choose File > Set Up Tadpole… to install it.")
    }

    func testServiceGuidanceNamesTheInstalledProgram() {
        // Shown whenever the service is down, which includes before setup: it says what to do without the program too.
        XCTAssertEqual(
            ServiceGuidance.start,
            "Run `~/.tadpole/bin/tadpole service start` in a terminal to start the Tadpole service. "
                + "If that file is not there, open Tadpole.app and choose File > Set Up Tadpole… to install it.")
        XCTAssertEqual(ServiceGuidance.stop, "Run `~/.tadpole/bin/tadpole service stop` to stop the service.")
    }

    func testShimFirstAddsNoAttention() throws {
        let p = try present(shim: .first(dir: "/s"))
        XCTAssertFalse(p.attention.contains { $0.source == .shim })
        XCTAssertTrue(p.shimText.contains("first"))
    }

    func testServiceDownWordingNeverNamesTheBackgroundProgram() throws {
        let p = try present(serviceDown: true)
        let text = (p.attention.map { $0.title + $0.detail } + [p.shimText, p.pausedText, p.lowSpaceText, p.inactivityText]).joined(separator: " ")
        XCTAssertFalse(text.contains("tadpoled"))
        XCTAssertTrue(p.attention.first?.detail.contains("`~/.tadpole/bin/tadpole service start`") == true)
        XCTAssertEqual(p.attentionCount, p.attention.count)
    }

    /// Refs #371 (tenet 7: say what is true). Nothing stops a new worktree on a low-space volume yet, so the screen
    /// says it is a warning only, whichever mode is stored. The stored mode is still read and kept.
    static let lowSpaceTruth = "Tadpole shows a warning on the Attention screen when a volume is below the minimum; "
        + "it does not stop new worktrees yet."

    func testLowSpaceTextSaysItIsAWarningOnlyForEveryStoredMode() throws {
        let warn = try present()
        XCTAssertTrue(warn.lowSpaceText.hasPrefix(Self.lowSpaceTruth), warn.lowSpaceText)
        let decline = try present(settings: { r in
            var a = r["app"] as! [String: Any]
            var l = a["low_space"] as! [String: Any]
            l["mode"] = "decline"
            a["low_space"] = l
            r["app"] = a
        })
        XCTAssertEqual(decline.lowSpaceMode, .decline, "the stored setting is kept")
        XCTAssertTrue(decline.lowSpaceText.hasPrefix(Self.lowSpaceTruth), decline.lowSpaceText)
        XCTAssertTrue(decline.lowSpaceText.contains("saved choice"), "a saved 'decline' is named as having no effect yet")
        for text in [warn.lowSpaceText, decline.lowSpaceText] {
            XCTAssertFalse(text.contains("declines new managed worktrees"), text)
            XCTAssertFalse(text.contains("nothing is blocked") && text.contains("Decline:"), text)
        }
    }

    /// The control that promised protection is gone from the screen: no "Decline new worktrees" choice is offered.
    func testNoControlOffersToDeclineNewWorktrees() throws {
        let sources = appSourceURL("Settings")
        let files = try XCTUnwrap(FileManager.default.enumerator(at: sources, includingPropertiesForKeys: nil))
        for case let url as URL in files where url.pathExtension == "swift" {
            let text = try String(contentsOf: url, encoding: .utf8)
            XCTAssertFalse(text.contains("Decline new worktrees"), url.lastPathComponent)
            XCTAssertFalse(text.contains("Text(\"Warn only\")"), "\(url.lastPathComponent): the mode picker is gone")
        }
    }
}

/// UI-8 (docs/design/app-ui.md 4.6.7, wording approved by the owner on 2026-12-08): attention items are
/// grouped, so seven worktrees in one repository are one situation with one next step.
final class AttentionGroupingTests: XCTestCase {
    func present(_ items: [[String: Any]], shim: ShimState = .first(dir: "/s")) throws -> SettingsPresentation {
        let s: SettingsGetResult = try golden("settings.get")
        let st: StatusResult = try golden("diagnostics.status") { $0["attention"] = items }
        let repos = try (golden("repos.list") as ReposListResult).repos
        return .make(app: s.app, overrides: s.repoOverrides, status: st, repos: repos, shim: shim, serviceDown: false)
    }

    func missed(_ n: Int, repo: String = "repo_a1b2c3") -> [[String: Any]] {
        (0..<n).map { ["kind": "missed_coverage", "repo_id": repo, "worktree_id": "wt_\($0)", "volume_id": NSNull()] }
    }

    func testSevenMissedWorktreesInOneRepositoryAreOneGroupWithTheApprovedWords() throws {
        let p = try present(missed(7))
        XCTAssertEqual(p.attention.count, 1)
        XCTAssertEqual(p.attentionCount, 1)
        let g = p.attention[0]
        XCTAssertEqual(g.title, "7 worktrees in acme-web were made without Tadpole")
        XCTAssertEqual(
            g.detail,
            "They work normally. Each has its own full copy of the files, so they do not save disk space. "
                + "Nothing is changed or moved in them. If new worktrees keep showing up here, check that the Tadpole shim is first on PATH "
                + "for the program that makes them.")
        XCTAssertEqual(g.actions, [.showWorktrees(repoId: "repo_a1b2c3"), .openLaunchers])
    }

    func testOneMissedWorktreeUsesTheSingularWords() throws {
        let g = try present(missed(1)).attention[0]
        XCTAssertEqual(g.title, "1 worktree in acme-web was made without Tadpole")
        XCTAssertTrue(g.detail.hasPrefix("It works normally. It has its own full copy of the files, so it does not save disk space."), g.detail)
    }

    func testTwoRepositoriesAreTwoGroups() throws {
        let p = try present(missed(3) + missed(2, repo: "repo_d4e5f6"))
        XCTAssertEqual(p.attention.map(\.title), [
            "3 worktrees in acme-web were made without Tadpole", "2 worktrees in renderer were made without Tadpole",
        ])
        XCTAssertEqual(p.attention[1].actions.first, .showWorktrees(repoId: "repo_d4e5f6"))
    }

    func testLowSpaceOffersCleanupAndOtherKindsKeepTheirOwnLines() throws {
        let p = try present([["kind": "low_space", "repo_id": NSNull(), "worktree_id": NSNull(), "volume_id": "vol_internal"]])
        XCTAssertEqual(p.attention[0].title, "Free space is low on /")
        XCTAssertEqual(p.attention[0].actions, [.openCleanup])
        let off = try present([["kind": "volume_offline", "repo_id": NSNull(), "worktree_id": NSNull(), "volume_id": "vol_external"]])
        XCTAssertEqual(off.attention[0].title, "/Volumes/Work is offline")
        XCTAssertEqual(off.attention[0].actions, [])
    }

    func testTheShimLineHasACopyButtonOnlyWhenItKnowsTheDirectory() throws {
        let missing = try present([], shim: .notFound(firstGit: nil))
        XCTAssertEqual(missing.attention[0].title, "No Tadpole shim is installed")
        XCTAssertEqual(missing.attention[0].actions, [])
    }

    func testAnInstalledShimRaisesNoAttentionAndIsSaidToBeInstalled() throws {
        let p = try present([], shim: .installed(dir: "/Users/a/.tadpole/shimbin"))
        XCTAssertNil(p.attention.first { $0.source == .shim }, "no line for a shim that is installed")
        XCTAssertTrue(p.shimText.contains("installed in /Users/a/.tadpole/shimbin"), p.shimText)
        XCTAssertFalse(p.shimText.contains("checks its own PATH"), "the app's PATH is not what was judged")
    }
}
