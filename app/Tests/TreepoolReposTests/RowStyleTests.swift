import XCTest
import TreepoolClient
import TreepoolUI
@testable import TreepoolRepos

/// Colour vocabulary of a repository row (docs/design/app-ui.md 4.4): orange for what needs a look,
/// secondary text for neutral states, red only for real errors. A count of "missed" worktrees is
/// information, not an error (owner screenshot 2026-12-08).
final class RowStyleTests: XCTestCase {
    func testNoCountIsEverRed() {
        for text in ["4 missed", "6 unmanaged", "1 pending", "2 unknown", "4 needs review", "2 ready to remove"] {
            XCTAssertNotEqual(RepoCountStyle.descriptor(text).tone, .critical, text)
        }
    }

    func testMissedAndNeedsReviewAreOrangeChipsWithASymbolAndWords() {
        for text in ["4 missed", "4 needs review"] {
            let d = RepoCountStyle.descriptor(text)
            XCTAssertEqual(d.tone, .caution, text)
            XCTAssertEqual(d.style, .chip, text)
            XCTAssertNotNil(d.symbol, "colour is never the only cue: \(text)")
            XCTAssertEqual(d.words, text, "the presentation's own words")
        }
    }

    func testNeutralCountsArePlainSecondaryText() {
        for text in ["6 unmanaged", "1 pending", "2 unknown"] {
            let d = RepoCountStyle.descriptor(text)
            XCTAssertEqual(d.tone, .neutral, text)
            XCTAssertEqual(d.style, .plain, text)
        }
    }

    func testReadyToRemoveUsesTheAccentChip() {
        XCTAssertEqual(RepoCountStyle.descriptor("2 ready to remove").tone, .accent)
        XCTAssertEqual(RepoCountStyle.descriptor("2 ready to remove").style, .chip)
    }

    func testAHealthyEnabledRepositoryShowsNoStatusChip() {
        XCTAssertTrue(StatusMapping.repository(management: .enabled, availability: .available).isEmpty,
                      "'enabled' is the normal state; it is not worded or coloured")
        XCTAssertEqual(StatusMapping.repository(management: .paused, availability: .available).first?.tone, .caution)
    }

    /// Review of #275: an explicit label on the row button hid its children from VoiceOver.
    func testSpokenValueNamesTheChipsPathCountsAndCoverage() {
        let row = ReposPresentation.RepoRow(
            id: "r", name: "treepool", path: "/Users/dev/repos/treepool", management: .paused,
            managementLabel: "paused", availability: .moved, availabilityNote: "moved",
            worktreesText: "21 worktrees, 11 managed", worktreeCount: 21,
            coverageChips: ["4 missed", "6 unmanaged"], cleanupChips: ["4 needs review"],
            hasMissed: true, hasAttention: false, readyToRemoveCount: 0)
        let spoken = row.spokenValue
        for word in ["Moved", "Paused", "/Users/dev/repos/treepool", "21 worktrees, 11 managed",
                     "4 missed", "6 unmanaged", "4 needs review"] {
            XCTAssertTrue(spoken.contains(word), "\(word) missing from: \(spoken)")
        }
    }
}
