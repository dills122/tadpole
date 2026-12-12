import Foundation
import XCTest
import TadpoleUI
import TadpoleRepos
@testable import TadpoleApp
@testable import TadpoleClient
@testable import TadpoleEnroll
@testable import TadpoleSettings

/// ADR-1.2: a value the app has not heard of changes no word on screen. It gets no line of its own (the "Unknown"
/// row wording is the owner's to decide), it is never worded as covered, and it never adds an empty card or a
/// badge with nothing behind it.
final class UnrecognizedValueWordsTests: XCTestCase {
    private func status(_ edit: (inout [String: Any]) -> Void = { _ in }) throws -> StatusResult {
        let data = try WireCompatibilityTests.golden("diagnostics.status", edit)
        return try TadpoleCoding.makeDecoder().decode(RPCResponse<StatusResult>.self, from: data).result
    }

    private let future = AttentionItem(kind: .unrecognized("update_available"), repoId: nil, worktreeId: nil, volumeId: nil)
    private let lowSpace = AttentionItem(kind: .lowSpace, repoId: nil, worktreeId: nil, volumeId: "vol_internal")

    // MARK: Attention

    func testTheAttentionPageHasNoLineForAnUnrecognizedKind() throws {
        let known = SettingsPresentation.attentionLines(
            status: try status { $0["attention"] = [] }, repos: [], shim: .first(dir: "/x"), serviceDown: false)
        XCTAssertTrue(known.isEmpty)
        let json: [[String: Any]] = [
            ["kind": "update_available", "repo_id": NSNull(), "worktree_id": NSNull(), "volume_id": NSNull()],
            ["kind": "low_space", "repo_id": NSNull(), "worktree_id": NSNull(), "volume_id": "vol_internal"],
        ]
        let lines = SettingsPresentation.attentionLines(
            status: try status { $0["attention"] = json }, repos: [], shim: .first(dir: "/x"), serviceDown: false)
        XCTAssertEqual(lines.map(\.source), [.daemon(.lowSpace)])
    }

    func testTheBadgeDoesNotCountAnUnrecognizedKind() {
        XCTAssertEqual(AttentionGroups.count([future]), 0)
        XCTAssertEqual(AttentionGroups.count([future, lowSpace]), AttentionGroups.count([lowSpace]))
    }

    func testThePopoverShowsNoCardForOnlyUnrecognizedKinds() {
        let repos = ReposPresentation.empty
        XCTAssertNil(PopoverSummary.attentionCard([future], repos: repos, volumes: []))
        XCTAssertEqual(
            PopoverSummary.attentionCard([future, lowSpace], repos: repos, volumes: []),
            PopoverSummary.attentionCard([lowSpace], repos: repos, volumes: []))
    }

    func testAnUnrecognizedKindMarksNoRepositoryRowAndIsNotCounted() throws {
        let data = try Data(contentsOf: TestDaemon.goldenDir.appendingPathComponent("repos.list.response.json"))
        let list = try TadpoleCoding.makeDecoder().decode(RPCResponse<ReposListResult>.self, from: data).result
        let repo = list.repos[0]
        let item = AttentionItem(kind: .unrecognized("update_available"), repoId: repo.id, worktreeId: nil, volumeId: list.volumes[0].id)
        let presentation = ReposPresentation.make(list: list, attention: [item])
        XCTAssertEqual(presentation.attentionCount, 0)
        XCTAssertFalse(presentation.groups.flatMap(\.rows).contains { $0.hasAttention })
        XCTAssertFalse(presentation.groups.contains { $0.hasAttention })
        XCTAssertEqual(presentation, ReposPresentation.make(list: list, attention: []))
    }

    func testAnUnrecognizedKindOpensTheAttentionPage() {
        XCTAssertEqual(MainSection.forAttention(.unrecognized("update_available")), .attention)
    }

    // MARK: Coverage is never claimed

    func testAnUnrecognizedCoverageStateIsWordedAsUnknownNeverAsCovered() {
        let chip = StatusMapping.coverage(.unrecognized("quarantined"))
        XCTAssertEqual(chip, StatusMapping.coverage(.unknown))
        XCTAssertNotEqual(chip.words, StatusMapping.coverage(.managed).words)
        XCTAssertEqual(StatusMapping.coverage(.pending, pendingReason: .unrecognized("x")),
                       StatusMapping.coverage(.pending, pendingReason: nil))
    }

    func testAnUnrecognizedLauncherStateReadsAsNotKnownAndNotCovered() {
        let line = CoverageExplanation.launcherLine(
            LauncherCoverage(launcher: "future-agent", coverage: Coverage(state: .unrecognized("quarantined"), reason: nil)))
        XCTAssertEqual(line.label, "Not known")
        XCTAssertTrue(line.detail.contains("not covered"), line.detail)
    }

    // MARK: Delegations

    func testAnUnrecognizedDelegationReasonHasNoSentenceAndCountsNowhere() throws {
        let base = CoverageExplanation.make(status: try status())
        let future = CoverageExplanation.make(status: try status { r in
            var rows = r["delegations"] as! [[String: Any]]
            rows.append(["repo_id": "repo_a1b2c3", "reason": "worktree_include_file", "count": 40])
            r["delegations"] = rows
        })
        XCTAssertEqual(future.delegations, base.delegations)
        XCTAssertEqual(future.delegationSummary, base.delegationSummary)
    }

    func testAMissingDelegationsFieldHasNoDelegationLines() throws {
        let explanation = CoverageExplanation.make(status: try status { $0["delegations"] = nil })
        XCTAssertTrue(explanation.delegations.isEmpty)
        XCTAssertNil(explanation.delegationSummary)
    }
}
