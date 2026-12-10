import XCTest
import TadpoleClient
import SwiftUI
import TadpoleUI
@testable import TadpoleApp

/// The sidebar's contents and the shortcuts of docs/design/app-ui.md 4.5 and 4.8.
final class MainSectionTests: XCTestCase {
    func testTheSidebarHasExactlyTheseSectionsInThisOrder() {
        XCTAssertEqual(
            MainSection.sidebar.map(\.title),
            ["Overview", "Worktrees", "Space", "Cleanup", "Attention", "Launchers", "Settings"])
        XCTAssertEqual(MainSection.sidebar, MainSection.allCases)
        XCTAssertEqual(Set(MainSection.sidebar.map(\.rawValue)).count, 7, "no duplicates")
    }

    /// Issue #603: the Pause and Remove from Tadpole sheets laid out 592 pt tall, taller than the 540 pt smallest window, so
    /// their buttons could hang below it. A sheet is now capped at the smallest window's height less a 40 pt margin.
    func testNoSheetIsTallerThanTheSmallestWindowLeavesRoomFor() {
        XCTAssertLessThanOrEqual(UISheet<EmptyView>.maxHeight + 40, MainWindowMetrics.minHeight)
    }

    func testEverySectionHasASymbolAndAnAccessibilityLabel() {
        for s in MainSection.sidebar {
            XCTAssertFalse(s.symbol.isEmpty, "\(s)")
            XCTAssertFalse(s.title.isEmpty, "\(s)")
        }
    }

    func testShortcutsFollowTheDesignTable() {
        // 4.8: Cmd-1 to Cmd-4 are Overview, Attention, Cleanup, Launchers; Cmd-comma is Settings.
        XCTAssertEqual(MainSection.overview.shortcut, "1")
        XCTAssertEqual(MainSection.attention.shortcut, "2")
        XCTAssertEqual(MainSection.cleanup.shortcut, "3")
        XCTAssertEqual(MainSection.launcherCoverage.shortcut, "4")
        XCTAssertEqual(MainSection.settings.shortcut, ",")
        XCTAssertNil(MainSection.worktrees.shortcut)
        XCTAssertNil(MainSection.space.shortcut)
        let keys = MainSection.sidebar.compactMap(\.shortcut)
        XCTAssertEqual(Set(keys).count, keys.count, "a key opens one section")
    }

    func testOnlyRepositorySectionsNeedAnOpenRepository() {
        XCTAssertEqual(MainSection.sidebar.filter(\.needsRepository), [.worktrees, .space, .cleanup])
    }

    func testAnAttentionItemOpensTheSectionThatExplainsIt() {
        XCTAssertEqual(MainSection.forAttention(.lowSpace), .cleanup)
        XCTAssertEqual(MainSection.forAttention(.volumeOffline), .overview)
        XCTAssertEqual(MainSection.forAttention(.repoMoved), .overview)
        XCTAssertEqual(MainSection.forAttention(.missedCoverage), .launcherCoverage)
        XCTAssertEqual(MainSection.forAttention(.daemonTrouble), .settings)
    }
}

/// The sidebar badge counts groups needing a look, not items (owner decision 2026-12-08, section 6 item 8).
final class AttentionGroupsTests: XCTestCase {
    private func item(_ kind: String, repo: String? = nil, worktree: String? = nil, volume: String? = nil) throws -> AttentionItem {
        var o: [String: Any] = ["kind": kind]
        if let repo { o["repo_id"] = repo }
        if let worktree { o["worktree_id"] = worktree }
        if let volume { o["volume_id"] = volume }
        return try TadpoleCoding.makeDecoder().decode(AttentionItem.self, from: JSONSerialization.data(withJSONObject: o))
    }

    func testNoItemsIsNoBadge() { XCTAssertEqual(AttentionGroups.count([]), 0) }

    func testSevenMissedCoverageItemsInOneRepositoryAreOneGroup() throws {
        let items = try (1...7).map { try item("missed_coverage", repo: "repo_a", worktree: "wt_\($0)") }
        XCTAssertEqual(AttentionGroups.count(items), 1)
    }

    func testGroupsSplitByKindAndRepositoryOrVolume() throws {
        let items = [
            try item("missed_coverage", repo: "repo_a", worktree: "wt_1"),
            try item("missed_coverage", repo: "repo_a", worktree: "wt_2"),
            try item("missed_coverage", repo: "repo_b", worktree: "wt_3"),
            try item("low_space", volume: "vol_1"),
            try item("low_space", volume: "vol_1"),
            try item("low_space", volume: "vol_2"),
            try item("repo_moved", repo: "repo_a"),
            try item("daemon_trouble"),
        ]
        XCTAssertEqual(AttentionGroups.count(items), 6)
    }
}
