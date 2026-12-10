import XCTest
import TadpoleTestSupport
import TadpoleClient
@testable import TadpoleEnroll

final class CoverageExplanationTests: XCTestCase {
    func status(_ edit: (inout [String: Any]) -> Void = { _ in }) throws -> StatusResult {
        try golden("diagnostics.status", edit: edit)
    }

    func testOnlyManagedLaunchersAreWordedAsCovered() throws {
        let e = CoverageExplanation.make(status: try status())
        XCTAssertEqual(e.launchers.map(\.launcher), ["orchestrator", "claude-cli", "codex-desktop"])
        XCTAssertEqual(e.launchers.map(\.isCovered), [true, true, false])
        let missed = e.launchers[2]
        XCTAssertEqual(missed.label, "Not seen in 7 days")
        XCTAssertTrue(missed.detail.contains("in the last 7 days"))
        XCTAssertTrue(missed.detail.contains("assume it bypasses Tadpole"))
    }

    func testEveryNonManagedStateSaysNotCoveredAndNoStateSaysAllCovered() throws {
        for state in CoverageState.allCases {
            let s = try status { r in
                r["launchers"] = [["launcher": "x", "coverage": ["state": state.rawValue,
                    "reason": state == .pending ? "busy_process" : NSNull()]]]
            }
            let line = CoverageExplanation.make(status: s).launchers[0]
            let text = (line.label + " " + line.detail).lowercased()
            XCTAssertFalse(text.contains("all covered") || text.contains("protected"), "\(state)")
            if state == .managed {
                XCTAssertTrue(line.isCovered)
            } else {
                XCTAssertFalse(line.isCovered, "\(state)")
                // "covered" appears only negated for a state that is not managed.
                XCTAssertTrue(!text.contains("covered") || text.contains("not covered") || text.contains("not known"), "\(state): \(text)")
            }
        }
    }

    func testPendingReasonsAreWorded() throws {
        for reason in ["busy_process", "recent_change", "awaiting_settle", "permission_unknown"] {
            let s = try status { r in
                r["launchers"] = [["launcher": "x", "coverage": ["state": "pending", "reason": reason]]]
            }
            XCTAssertTrue(CoverageExplanation.make(status: s).launchers[0].detail.hasSuffix("Not covered yet."), reason)
        }
    }

    func testGlobalHeadlineCountsWhatIsCoveredNotWhatIsNot() throws {
        let e = CoverageExplanation.make(status: try status())
        // UI-8 (wording approved 2026-12-08): "made through Tadpole" says what happened; "covered" is kept for the footnote.
        XCTAssertEqual(e.headline, "2 of 5 worktrees were made through Tadpole. The rest were not, or Tadpole cannot tell.")
        XCTAssertEqual(e.footnote, CoverageExplanation.footnoteText)
        XCTAssertEqual(e.repoLines, [])
    }

    func testHeadlineSaysAllOnlyWhenEveryWorktreeIsManaged() throws {
        let s = try status { r in
            r["counts"] = ["repos": 1, "worktrees": 3, "managed": 3, "pending": 0, "missed": 0, "unmanaged": 0, "unknown": 0]
        }
        XCTAssertEqual(CoverageExplanation.make(status: s).headline, "All 3 worktrees here were created through Tadpole.")
        XCTAssertEqual(CoverageExplanation.make(status: s).worktreeLines, ["All 3 were made through Tadpole."])
        let none = try status { r in
            r["counts"] = ["repos": 0, "worktrees": 0, "managed": 0, "pending": 0, "missed": 0, "unmanaged": 0, "unknown": 0]
        }
        XCTAssertEqual(CoverageExplanation.make(status: none).headline, "No worktrees to report on yet.")
    }

    func testMissedIsExplainedAsReshareOffAndOnlyWhenSomethingIsMissed() throws {
        let e = CoverageExplanation.make(status: try status())
        XCTAssertEqual(e.missed?.title, "Missed because re-share is off")
        XCTAssertEqual(e.missed?.count, 1)
        XCTAssertTrue(e.missed?.text.hasPrefix("1 worktree was not created through Tadpole.") == true)
        XCTAssertTrue(e.missed?.text.contains("Nothing in them is changed or moved.") == true)
        let s = try status { r in
            r["counts"] = ["repos": 1, "worktrees": 2, "managed": 2, "pending": 0, "missed": 0, "unmanaged": 0, "unknown": 0]
        }
        XCTAssertNil(CoverageExplanation.make(status: s).missed)
    }

    func testARepositoryUsesItsOwnCountsAndDelegations() throws {
        let list: ReposListResult = try golden("repos.list")
        let acme = list.repos.first { $0.id == "repo_a1b2c3" }!
        let renderer = list.repos.first { $0.id == "repo_d4e5f6" }!
        let st = try status()

        let a = CoverageExplanation.make(status: st, repo: acme)
        XCTAssertEqual(a.repoLines, [
            "5 worktrees, 2 made through Tadpole.", "1 being checked (not covered yet).",
            "1 made without Tadpole (not covered).", "1 outside Tadpole (not covered).",
        ])
        XCTAssertEqual(a.delegations.map(\.reason), [.postCheckoutHook, .noSource])
        XCTAssertEqual(a.delegations[0].text, "3 requests used plain Git because a post-checkout hook is set.")
        XCTAssertEqual(a.delegations[1].text, "1 request used plain Git because no existing worktree was available to copy from.")
        XCTAssertNotNil(a.missed)

        let r = CoverageExplanation.make(status: st, repo: renderer)
        XCTAssertEqual(r.delegations.map(\.reason), [.sparseCheckout])
        XCTAssertNil(r.missed, "renderer has none missed even though another repository does")
        XCTAssertEqual(r.headline, "No worktrees to report on yet.")
    }

    func testGlobalDelegationsAreSummedAcrossRepositories() throws {
        let e = CoverageExplanation.make(status: try status())
        XCTAssertEqual(e.delegations.map(\.count).reduce(0, +), 6)
    }

    func testEveryDelegateReasonHasItsOwnSentence() {
        let texts = DelegateReason.allCases.map { CoverageExplanation.delegateWhy($0) }
        XCTAssertEqual(Set(texts).count, DelegateReason.allCases.count)
        XCTAssertTrue(texts.allSatisfy { $0.hasPrefix("because ") })
    }
}

/// UI-8 (docs/design/app-ui.md 4.6.8, wording approved by the owner on 2026-12-08): the Launchers screen.
final class LauncherScreenWordsTests: XCTestCase {
    func status(_ edit: (inout [String: Any]) -> Void = { _ in }) throws -> StatusResult {
        try golden("diagnostics.status", edit: edit)
    }

    func counts(_ total: Int, managed: Int, pending: Int = 0, missed: Int = 0, unmanaged: Int = 0, unknown: Int = 0) -> (inout [String: Any]) -> Void {
        { r in
            r["counts"] = ["repos": 1, "worktrees": total, "managed": managed, "pending": pending, "missed": missed,
                           "unmanaged": unmanaged, "unknown": unknown]
        }
    }

    func testTheScreenSaysWhatItIsForBeforeAnythingElse() throws {
        let e = CoverageExplanation.make(status: try status())
        XCTAssertEqual(CoverageExplanation.screenTitle, "Launchers")
        XCTAssertEqual(CoverageExplanation.screenQuestion, "Which programs make your worktrees, and does Tadpole see them?")
        XCTAssertEqual(
            e.purpose,
            "Tadpole saves disk space only for worktrees made through its Git shim. This page shows what it has actually seen.")
    }

    func testYourWorktreesAreTwoPlainSentences() throws {
        let e = CoverageExplanation.make(status: try status(counts(14, managed: 7, missed: 7)))
        XCTAssertEqual(e.worktreeLines, [
            "7 of 14 were made through Tadpole.", "7 were not. They work normally, but each is a full copy.",
        ])
        let one = CoverageExplanation.make(status: try status(counts(3, managed: 2, missed: 1)))
        XCTAssertEqual(one.worktreeLines, ["2 of 3 were made through Tadpole.", "1 was not. It works normally, but it is a full copy."])
    }

    func testWorktreesBeingCheckedOrUnknownAreNotCalledFullCopies() throws {
        let e = CoverageExplanation.make(status: try status(counts(5, managed: 2, pending: 1, missed: 1, unmanaged: 1)))
        XCTAssertEqual(e.worktreeLines[0], "2 of 5 were made through Tadpole.")
        XCTAssertEqual(e.worktreeLines[1], "3 were not, or Tadpole cannot tell yet. Those made without Tadpole work normally, but are full copies.")
        XCTAssertFalse(e.worktreeLines.joined().contains("protected"))
    }

    func testNoWorktreesYetSaysSo() throws {
        XCTAssertEqual(CoverageExplanation.make(status: try status(counts(0, managed: 0))).worktreeLines, ["No worktrees to report on yet."])
    }

    func testPlainGitRequestsAreJoinedToTheirReasonsAndCounts() throws {
        let e = CoverageExplanation.make(status: try status { r in
            r["delegations"] = [["repo_id": "repo_a1b2c3", "reason": "sparse_checkout", "count": 9],
                                ["repo_id": "repo_a1b2c3", "reason": "force_flag", "count": 3]]
        })
        XCTAssertEqual(
            e.delegationSummary,
            "12 requests ran plain Git instead, because the repository uses sparse checkout (9) or because --force was used (3). "
                + "Git made those worktrees correctly; they are not shared.")
    }

    func testOneReasonHasNoCountAndNoRequestsHasNoSummary() throws {
        let one = CoverageExplanation.make(status: try status { r in
            r["delegations"] = [["repo_id": "repo_a1b2c3", "reason": "force_flag", "count": 1]]
        })
        XCTAssertEqual(
            one.delegationSummary,
            "1 request ran plain Git instead, because --force was used. Git made that worktree correctly; it is not shared.")
        XCTAssertNil(CoverageExplanation.make(status: try status { $0["delegations"] = [[String: Any]]() }).delegationSummary)
    }

    func testTheFootnoteStaysVerbatim() throws {
        XCTAssertEqual(
            CoverageExplanation.footnoteText,
            "Covered means Tadpole has seen the worktree created through its Git shim. It is not a promise about worktrees made some other way.")
    }
}

extension CoverageState: CaseIterable {
    public static var allCases: [CoverageState] { [.managed, .pending, .missed, .unmanaged, .unknown] }
}
