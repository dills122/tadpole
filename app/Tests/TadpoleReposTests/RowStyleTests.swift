import XCTest
import TadpoleClient
import TadpoleUI
@testable import TadpoleRepos

/// Colour vocabulary of a repository row (docs/design/app-ui.md 4.4): orange for what needs a look,
/// secondary text for neutral states, red only for real errors. A count of "not covered" worktrees is
/// information, not an error (owner screenshot 2026-12-08).
final class RowStyleTests: XCTestCase {
    func testNoCountIsEverRed() {
        for text in ["4 not covered", "6 outside Tadpole", "1 checking", "2 unknown", "4 needs review", "2 ready to remove"] {
            XCTAssertNotEqual(RepoCountStyle.descriptor(text).tone, .critical, text)
        }
    }

    func testNotCoveredAndNeedsReviewAreOrangeChipsWithASymbolAndWords() {
        for text in ["4 not covered", "4 needs review"] {
            let d = RepoCountStyle.descriptor(text)
            XCTAssertEqual(d.tone, .caution, text)
            XCTAssertEqual(d.style, .chip, text)
            XCTAssertNotNil(d.symbol, "colour is never the only cue: \(text)")
            XCTAssertEqual(d.words, text, "the presentation's own words")
        }
    }

    func testNeutralCountsArePlainSecondaryText() {
        for text in ["6 outside Tadpole", "1 checking", "2 unknown"] {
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
            id: "r", name: "tadpole", path: "/Users/dev/repos/tadpole", management: .paused,
            managementLabel: "paused", availability: .moved, availabilityNote: "moved",
            worktreesText: "21 worktrees, 11 covered", worktreeCount: 21,
            coverageChips: ["4 not covered", "6 outside Tadpole"], cleanupChips: ["4 needs review"],
            hasMissed: true, hasAttention: false, readyToRemoveCount: 0)
        let spoken = row.spokenValue
        for word in ["Moved", "Paused", "/Users/dev/repos/tadpole", "21 worktrees, 11 covered",
                     "4 not covered", "6 outside Tadpole", "4 needs review"] {
            XCTAssertTrue(spoken.contains(word), "\(word) missing from: \(spoken)")
        }
    }
}
