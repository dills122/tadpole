import XCTest
@testable import TreepoolApp

/// What the window's Attention section shows for each load outcome (review of #251): a failed
/// load must never read as "nothing needs a look", and stale items must say they may be stale.
final class AttentionPanelTests: XCTestCase {
    func testNothingLoadedYetIsLoading() {
        XCTAssertEqual(AttentionPanel.make(hasLoaded: false, loadError: nil, hasLines: false), .loading)
    }

    func testASuccessfulLoadWithNoLinesIsTheAllClear() {
        XCTAssertEqual(AttentionPanel.make(hasLoaded: true, loadError: nil, hasLines: false), .allClear)
    }

    func testASuccessfulLoadWithLinesShowsThemWithoutAnError() {
        XCTAssertEqual(AttentionPanel.make(hasLoaded: true, loadError: nil, hasLines: true), .items(refreshError: nil))
    }

    func testAFailedFirstLoadIsAnErrorNeverTheAllClear() {
        // `SettingsModel.refresh()` sets hasLoaded even when the request failed.
        for hasLoaded in [true, false] {
            XCTAssertEqual(
                AttentionPanel.make(hasLoaded: hasLoaded, loadError: "Timed out", hasLines: false), .failed("Timed out"))
        }
    }

    func testAFailedRefreshKeepsTheOldItemsAndSaysTheyMayBeStale() {
        XCTAssertEqual(
            AttentionPanel.make(hasLoaded: true, loadError: "Timed out", hasLines: true), .items(refreshError: "Timed out"))
    }

    func testTheErrorBannerSaysTheListMayBeOutOfDate() {
        XCTAssertTrue(AttentionPanel.staleMessage("Timed out").contains("Timed out"))
        XCTAssertTrue(AttentionPanel.staleMessage("Timed out").contains("out of date"))
        XCTAssertTrue(AttentionPanel.failedMessage("Timed out").contains("Timed out"))
        XCTAssertFalse(AttentionPanel.failedMessage("Timed out").contains("Nothing needs"))
    }
}
