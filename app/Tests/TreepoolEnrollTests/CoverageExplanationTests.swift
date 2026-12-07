import XCTest
import TreepoolClient
@testable import TreepoolEnroll

final class CoverageExplanationTests: XCTestCase {
    func status(_ edit: (inout [String: Any]) -> Void = { _ in }) throws -> StatusResult {
        try golden("diagnostics.status", edit: edit)
    }

    func testOnlyManagedLaunchersAreWordedAsCovered() throws {
        let e = CoverageExplanation.make(status: try status())
        XCTAssertEqual(e.launchers.map(\.launcher), ["orchestrator", "claude-cli", "codex-desktop"])
        XCTAssertEqual(e.launchers.map(\.isCovered), [true, true, false])
        let missed = e.launchers[2]
        XCTAssertEqual(missed.label, "Not seen yet")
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
        XCTAssertEqual(e.headline, "2 of 5 worktrees are covered. The rest are not, or are not known to be.")
        XCTAssertEqual(e.footnote, CoverageExplanation.footnoteText)
        XCTAssertEqual(e.repoLines, [])
    }

    func testHeadlineSaysAllOnlyWhenEveryWorktreeIsManaged() throws {
        let s = try status { r in
            r["counts"] = ["repos": 1, "worktrees": 3, "managed": 3, "pending": 0, "missed": 0, "unmanaged": 0, "unknown": 0]
        }
        XCTAssertEqual(CoverageExplanation.make(status: s).headline, "All 3 worktrees here were created through Tadpole.")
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
            "5 worktrees, 2 covered.", "1 being checked (not covered yet).", "1 missed (not covered).",
            "1 unmanaged (not covered).",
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

extension CoverageState: CaseIterable {
    public static var allCases: [CoverageState] { [.managed, .pending, .missed, .unmanaged, .unknown] }
}
