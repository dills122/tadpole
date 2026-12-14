import XCTest
import TadpoleClient
import TadpoleRepos
@testable import TadpoleApp
import TadpoleTestSupport

/// The summary popover's presentation (item UI-2, docs/design/app-ui.md 4.6.1): grouped attention
/// lines, the row cap, and the empty, loading, failed and service-down variants. Pure: no view, no
/// model, no daemon; the shapes come from the golden files.
final class PopoverSummaryTests: XCTestCase {
    // MARK: Builders

    func status(_ items: [[String: Any]] = [], volumes: [[String: Any]]? = nil) throws -> StatusResult {
        try golden("diagnostics.status") { r in
            r["attention"] = items
            if let volumes { r["volumes"] = volumes }
        }
    }

    func item(_ kind: String, repo: String? = "repo_a1b2c3", volume: String? = nil, wt: String? = nil) -> [String: Any] {
        ["kind": kind, "repo_id": repo as Any? ?? NSNull(), "volume_id": volume as Any? ?? NSNull(), "worktree_id": wt as Any? ?? NSNull()]
    }

    func presentation(_ edit: (inout [String: Any]) -> Void = { _ in }, attention: [AttentionItem] = []) throws -> ReposPresentation {
        let list: ReposListResult = try golden("repos.list", edit: edit)
        return .make(list: list, attention: attention)
    }

    /// `n` repositories on the golden volume.
    func manyRepos(_ n: Int, readyEach: Int = 0) throws -> ReposPresentation {
        try presentation { r in
            let template = (r["repos"] as! [[String: Any]])[0]
            r["repos"] = (0..<n).map { i -> [String: Any] in
                var repo = template
                repo["id"] = "repo_\(i)"
                repo["display_name"] = "repo-\(i)"
                repo["volume_id"] = "vol_internal"
                var counts = repo["counts"] as! [String: Any]
                counts["ready_to_remove"] = readyEach
                counts["missed"] = 0
                repo["counts"] = counts
                return repo
            }
        }
    }

    func make(
        connected: Bool = true, status: StatusResult? = nil, repos: ReposPresentation, hasLoaded: Bool = true,
        loadError: String? = nil, usable: CGFloat = .infinity
    ) throws -> PopoverSummary {
        .make(connected: connected, status: try status ?? self.status(), repos: repos, hasLoaded: hasLoaded,
              loadError: loadError, usableScreenHeight: usable)
    }

    // MARK: Row cap (docs/design/app-ui.md 4.2)

    func testNoRowsNeedsNoMoreRow() {
        XCTAssertEqual(PopoverLayout.rows(total: 0), .init(shown: 0, more: 0))
    }

    func testWithoutTheCardAllRowsShowUpToTheBudgetThenOneMoreRow() {
        let fit = PopoverLayout.rows(total: 1).shown
        XCTAssertGreaterThanOrEqual(fit, 1)
        // Count what fits under 520 with the measured chrome: floor((520 - 247) / 48) = 5.
        XCTAssertEqual(PopoverLayout.rows(total: 5), .init(shown: 5, more: 0))
        XCTAssertEqual(PopoverLayout.rows(total: 6), .init(shown: 5, more: 1))
        XCTAssertEqual(PopoverLayout.rows(total: 20), .init(shown: 5, more: 15))
    }

    func testTheCardTakesRoomFromTheRows() {
        let card = PopoverLayout.cardHeight(lines: ["7 worktrees were made without Tadpole"])
        XCTAssertGreaterThan(card, 0)
        let withCard = PopoverLayout.rows(total: 20, cardHeight: card)
        let without = PopoverLayout.rows(total: 20)
        XCTAssertLessThan(withCard.shown, without.shown)
        XCTAssertEqual(withCard.shown + withCard.more, 20)
        // The owner's case: one repository and the card fit without a more row.
        XCTAssertEqual(PopoverLayout.rows(total: 1, cardHeight: card), .init(shown: 1, more: 0))
    }

    func testTheHeightOfWhatIsDrawnNeverPassesTheBudget() {
        for card in [0, PopoverLayout.cardHeight(lines: ["a"]), PopoverLayout.cardHeight(lines: ["a", "b", "c"])] {
            for total in 1...30 {
                let r = PopoverLayout.rows(total: total, cardHeight: card)
                let height = PopoverLayout.chromeHeight + card + CGFloat(r.shown) * PopoverLayout.rowHeight
                    + (r.more > 0 ? PopoverLayout.moreRowHeight : 0)
                // One row is always shown, so the budget can only be passed by that one row.
                if r.shown > 1 { XCTAssertLessThanOrEqual(height, PopoverLayout.maxHeight, "total \(total), card \(card)") }
                XCTAssertEqual(r.shown + r.more, total)
            }
        }
    }

    func testAShortDisplayShowsFewerRowsAndNeverLessThanOne() {
        // 40 pt kept clear of the screen edge: budget = usable - 40, never above 520.
        XCTAssertEqual(PopoverLayout.rows(total: 5, usableScreenHeight: 2000), PopoverLayout.rows(total: 5))
        XCTAssertLessThan(PopoverLayout.rows(total: 10, usableScreenHeight: 500).shown, PopoverLayout.rows(total: 10).shown)
        XCTAssertEqual(PopoverLayout.rows(total: 3, usableScreenHeight: 300), .init(shown: 1, more: 2))
        XCTAssertEqual(PopoverLayout.rows(total: 1, usableScreenHeight: 100), .init(shown: 1, more: 0))
    }

    func testLongCardLinesAreCountedAsTheLinesTheyWrapTo() {
        let one = PopoverLayout.cardHeight(lines: ["short"])
        let wrapped = PopoverLayout.cardHeight(lines: [String(repeating: "x", count: PopoverLayout.cardCharactersPerLine + 1)])
        XCTAssertEqual(wrapped - one, PopoverLayout.cardLineHeight)
        XCTAssertEqual(PopoverLayout.cardHeight(lines: []), 0)
    }

    // MARK: Attention card

    func testNoAttentionNoCard() throws {
        XCTAssertNil(try make(repos: try presentation()).attention)
    }

    func testSevenMissedWorktreesInOneRepositoryAreOneLine() throws {
        let items = (0..<7).map { item("missed_coverage", wt: "wt_\($0)") }
        let s = try make(status: try status(items), repos: try presentation())
        XCTAssertEqual(s.attention?.lines, ["7 worktrees in acme-web were made without Tadpole"])
        XCTAssertEqual(s.attention?.note, "They work, but each is a full copy.")
    }

    func testOneWorktreeUsesTheSingularAndAcrossRepositoriesDropsTheName() throws {
        let one = try make(status: try status([item("missed_coverage", wt: "w")]), repos: try presentation())
        XCTAssertEqual(one.attention?.lines, ["1 worktree in acme-web was made without Tadpole"])
        let two = try make(
            status: try status([item("missed_coverage", repo: "repo_a1b2c3"), item("missed_coverage", repo: "repo_d4e5f6")]),
            repos: try presentation())
        XCTAssertEqual(two.attention?.lines, ["2 worktrees were made without Tadpole"])
    }

    func testOneLinePerKindInAFixedOrderAtMostThree() throws {
        let items = [
            item("daemon_trouble", repo: nil), item("repo_moved"), item("low_space", repo: nil, volume: "vol_internal"),
            item("missed_coverage", wt: "w"), item("volume_offline", repo: nil, volume: "vol_internal"),
        ]
        let lines = try make(status: try status(items), repos: try presentation()).attention?.lines
        XCTAssertEqual(lines?.count, PopoverSummary.maxAttentionLines)
        XCTAssertEqual(lines, [
            "1 worktree in acme-web was made without Tadpole", "Free space is low on /", "/ is offline",
        ])
    }

    func testTheNoteAppearsOnlyWhenWorktreesWereMadeWithoutTadpole() throws {
        let s = try make(status: try status([item("low_space", repo: nil, volume: "vol_internal")]), repos: try presentation())
        XCTAssertNil(s.attention?.note)
    }

    func testMovedRepositoriesAndDisksAreNamedOrCounted() throws {
        let moved = try make(status: try status([item("repo_moved")]), repos: try presentation()).attention?.lines
        XCTAssertEqual(moved, ["acme-web was moved"])
        let many = try make(
            status: try status([item("repo_moved", repo: "repo_a1b2c3"), item("repo_moved", repo: "repo_d4e5f6")]),
            repos: try presentation()).attention?.lines
        XCTAssertEqual(many, ["2 repositories were moved"])
    }

    // MARK: Variants

    func testServiceDownShowsNothingUntilTheServiceAnswersAndNoCard() throws {
        let s = try make(connected: false, status: try status([item("missed_coverage")]), repos: try presentation())
        XCTAssertEqual(s.body, .serviceDown)
        XCTAssertNil(s.attention)
        XCTAssertNil(s.serviceState)
        XCTAssertEqual(PopoverSummary.serviceDownNote, "Showing nothing until the service answers.")
    }

    func testRunningIsSaidWhileConnected() throws {
        XCTAssertEqual(try make(repos: try presentation()).serviceState, "Running")
    }

    func testLoadingFailedAndEmpty() throws {
        XCTAssertEqual(try make(repos: .empty, hasLoaded: false).body, .loading)
        XCTAssertEqual(try make(repos: .empty, hasLoaded: false, loadError: "boom").body, .failed("boom"))
        XCTAssertEqual(try make(repos: .empty).body, .empty)
    }

    func testAFailedRefreshKeepsTheOldRowsAndSaysSo() throws {
        let s = try make(repos: try presentation(), loadError: "timed out")
        XCTAssertEqual(s.refreshError, "timed out")
        guard case .rows(let rows, _) = s.body else { return XCTFail("\(s.body)") }
        XCTAssertFalse(rows.isEmpty)
    }

    // MARK: Rows

    func testARowNamesTheRepositoryItsWorktreesAndItsDisk() throws {
        guard case .rows(let rows, let more) = try make(repos: try presentation()).body else { return XCTFail() }
        XCTAssertEqual(more, 0)
        let first = try XCTUnwrap(rows.first)
        XCTAssertEqual(first.name, "acme-web")
        XCTAssertEqual(first.worktreesText, "5 worktrees")
        // The disk and its free space, now one line with the count (issue #224; was `detail`).
        XCTAssertEqual(first.factsWithDisk, "5 worktrees · 182.4 GB free on /")
    }

    func testTheCapAppliesToTheRowsAndMoreIsCounted() throws {
        let s = try make(repos: try manyRepos(9))
        guard case .rows(let rows, let more) = s.body else { return XCTFail() }
        XCTAssertEqual(rows.count + more, 9)
        XCTAssertGreaterThan(more, 0)
        XCTAssertEqual(rows.count, PopoverLayout.rows(total: 9).shown)
    }

    func testOnlyWhatNeedsALookGetsAChipAndHealthyRowsGetNone() throws {
        let healthy = try presentation { r in
            var repos = r["repos"] as! [[String: Any]]
            var c = repos[0]["counts"] as! [String: Any]
            c["missed"] = 0
            repos[0]["counts"] = c
            r["repos"] = repos
        }
        guard case .rows(let hrows, _) = try make(repos: healthy).body else { return XCTFail() }
        XCTAssertNil(hrows[0].chip, "a healthy repository shows no chip (4.4)")

        let missed = try presentation { r in
            var repos = r["repos"] as! [[String: Any]]
            var c = repos[0]["counts"] as! [String: Any]
            c["missed"] = 3
            repos[0]["counts"] = c
            r["repos"] = repos
        }
        guard case .rows(let mrows, _) = try make(repos: missed).body else { return XCTFail() }
        XCTAssertEqual(mrows[0].chip?.words, "Not covered")
        XCTAssertEqual(mrows[0].chip?.tone, .caution)

        let paused = try presentation { r in
            var repos = r["repos"] as! [[String: Any]]
            repos[0]["management"] = "paused"
            var c = repos[0]["counts"] as! [String: Any]
            c["missed"] = 3
            repos[0]["counts"] = c
            r["repos"] = repos
        }
        guard case .rows(let prows, _) = try make(repos: paused).body else { return XCTFail() }
        XCTAssertEqual(prows[0].chip?.words, "Paused", "a paused repository outranks 'Not covered'")
    }

    // MARK: Readability (issue #224)

    func testARowsSecondLineSaysTheCountAndFreeSpaceInFullAndTheDiskOnlyAsAnAddition() throws {
        guard case .rows(let rows, _) = try make(repos: try presentation()).body else { return XCTFail() }
        let first = try XCTUnwrap(rows.first)
        XCTAssertEqual(first.facts, "5 worktrees · 182.4 GB free")
        XCTAssertEqual(first.factsWithDisk, "5 worktrees · 182.4 GB free on /")
        // The row has no room for a long disk path; hovering shows the full name and every fact.
        XCTAssertEqual(first.tooltip, "acme-web\n5 worktrees · 182.4 GB free on /")
    }

    func testARowOnAnOfflineDiskSaysSoInWordsNotTheBareWordOffline() throws {
        guard case .rows(let rows, _) = try make(repos: try presentation()).body else { return XCTFail() }
        let offline = try XCTUnwrap(rows.first { $0.name == "renderer" })
        XCTAssertEqual(offline.facts, "0 worktrees · disk offline")
        XCTAssertEqual(offline.factsWithDisk, "0 worktrees · /Volumes/Work is offline")
    }

    func testVoiceOverReadsTheChipFirstThenEveryFactIncludingTheDisk() throws {
        guard case .rows(let rows, _) = try make(repos: try presentation()).body else { return XCTFail() }
        let first = try XCTUnwrap(rows.first)
        XCTAssertEqual(first.chip?.words, "Not covered")
        XCTAssertEqual(first.accessibilityValue, "Not covered, 5 worktrees, 182.4 GB free on /")
        let healthy = try presentation { r in
            var repos = r["repos"] as! [[String: Any]]
            var c = repos[0]["counts"] as! [String: Any]
            c["missed"] = 0
            repos[0]["counts"] = c
            r["repos"] = [repos[0]]
        }
        guard case .rows(let hrows, _) = try make(repos: healthy).body else { return XCTFail() }
        XCTAssertEqual(hrows[0].accessibilityValue, "5 worktrees, 182.4 GB free on /", "no chip, nothing said for it")
    }

    func testTheReassuranceSitsUnderTheLineItExplainsNotUnderEveryLine() throws {
        let all = try make(status: try status([
            item("daemon_trouble", repo: nil), item("repo_moved"),
            item("missed_coverage", wt: "wt_1"), item("low_space", repo: nil, volume: "vol_internal"),
        ]), repos: try presentation())
        let card = try XCTUnwrap(all.attention)
        XCTAssertEqual(card.noteFollowsLine, 0)
        XCTAssertTrue(card.lines[0].hasSuffix("made without Tadpole"), card.lines[0])

        let noMissed = try XCTUnwrap(try make(status: try status([item("repo_moved")]), repos: try presentation()).attention)
        XCTAssertNil(noMissed.note)
        XCTAssertNil(noMissed.noteFollowsLine, "no reassurance when nothing was made without Tadpole")
    }

    // MARK: Review cleanup

    func testReviewCleanupShowsTheReadyCountOnlyAboveZero() throws {
        XCTAssertEqual(try make(repos: try manyRepos(2)).reviewCleanupTitle, "Review cleanup")
        let s = try make(repos: try manyRepos(3, readyEach: 2))
        XCTAssertEqual(s.readyCount, 6)
        XCTAssertEqual(s.reviewCleanupTitle, "Review cleanup (6 ready)")
    }
}
