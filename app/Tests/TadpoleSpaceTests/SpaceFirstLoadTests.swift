import XCTest
import TadpoleClient
import TadpoleRepos
@testable import TadpoleSpace

/// Issue #669: a failed first load says so, with Retry, instead of a spinner for work that is not running.
/// A later failed refresh keeps the rows under the "Could not refresh" banner.
@MainActor
final class SpaceFirstLoadTests: XCTestCase {
    let scanResult = IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])

    func testAFailedFirstLoadIsFailedNeverLoading() {
        XCTAssertEqual(SpaceContentView.content(hasLoaded: false, loadError: nil, isEmpty: true), .loading)
        XCTAssertEqual(SpaceContentView.content(hasLoaded: false, loadError: "down", isEmpty: true), .failed("down"))
        XCTAssertEqual(SpaceContentView.content(hasLoaded: true, loadError: nil, isEmpty: true), .empty)
        XCTAssertEqual(SpaceContentView.content(hasLoaded: true, loadError: "down", isEmpty: false), .rows)
        XCTAssertEqual(SpaceContentView.content(hasLoaded: true, loadError: "down", isEmpty: true), .empty)
    }

    func testTheRefreshBannerIsOnlyForAListAlreadyOnScreen() {
        XCTAssertFalse(SpaceContentView.showsRefreshBanner(hasLoaded: false, loadError: "down"))
        XCTAssertTrue(SpaceContentView.showsRefreshBanner(hasLoaded: true, loadError: "down"))
        XCTAssertFalse(SpaceContentView.showsRefreshBanner(hasLoaded: true, loadError: nil))
    }

    func testTheModelsFirstFailureThenRetryThenALaterFailure() async throws {
        let ws = try worktrees(space: ["shared_bytes": 1, "private_bytes": 2, "estimated_reclaimable_bytes": 0])
        let source = FlakySource(list: ws)
        source.failing = true
        let m = SpaceModel(repoId: "r", source: source, scanner: FakeScanner(log: ScanLog(), result: scanResult))
        await m.refresh()
        let first = SpaceContentView.content(
            hasLoaded: m.hasLoaded, loadError: m.loadError, isEmpty: m.presentation.sections.isEmpty)
        XCTAssertEqual(first, .failed(RepoActionWording.failure(ClientError.notConnected)))

        // Retry is a refresh: once the service answers, the rows show.
        source.failing = false
        await m.refresh()
        XCTAssertEqual(SpaceContentView.content(
            hasLoaded: m.hasLoaded, loadError: m.loadError, isEmpty: m.presentation.sections.isEmpty), .rows)

        // A later failure keeps the rows and shows the stale-data banner.
        source.failing = true
        await m.refresh()
        XCTAssertEqual(SpaceContentView.content(
            hasLoaded: m.hasLoaded, loadError: m.loadError, isEmpty: m.presentation.sections.isEmpty), .rows)
        XCTAssertTrue(SpaceContentView.showsRefreshBanner(hasLoaded: m.hasLoaded, loadError: m.loadError))
        XCTAssertEqual(m.presentation.sections.count, ws.count)
    }

    func testTheFailedMessageNamesWhatDidNotLoad() {
        XCTAssertEqual(SpaceContentView.failedMessage("down"), "Could not load the worktrees: down")
    }
}
