import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleRepos

/// Issue #723: a failed first load of the repository list says so, with Retry, instead of a spinner for work that is
/// not running. A later failed refresh keeps the rows under the "Could not refresh" banner. Space (#669) and
/// Worktrees (#526 F8) already work this way through `ListContent`.
@MainActor
final class ReposFirstLoadTests: XCTestCase {
    func stub() throws -> (list: ReposListResult, attention: [AttentionItem]) {
        let list = try TadpoleCoding.makeDecoder().decode(
            RPCResponse<ReposListResult>.self,
            from: Data(contentsOf: goldenURL("repos.list.response.json"))).result
        return (list, [])
    }

    func testAFailedFirstLoadIsFailedNeverLoading() {
        XCTAssertEqual(ReposListView.content(hasLoaded: false, loadError: nil, isEmpty: true), .loading)
        XCTAssertEqual(ReposListView.content(hasLoaded: false, loadError: "down", isEmpty: true), .failed("down"))
        XCTAssertEqual(ReposListView.content(hasLoaded: true, loadError: nil, isEmpty: true), .empty)
        XCTAssertEqual(ReposListView.content(hasLoaded: true, loadError: "down", isEmpty: false), .rows)
    }

    func testTheRefreshBannerIsOnlyForAListAlreadyOnScreen() {
        XCTAssertFalse(ReposListView.showsRefreshBanner(hasLoaded: false, loadError: "down"))
        XCTAssertTrue(ReposListView.showsRefreshBanner(hasLoaded: true, loadError: "down"))
        XCTAssertFalse(ReposListView.showsRefreshBanner(hasLoaded: true, loadError: nil))
    }

    func testTheModelsFirstFailureThenRetryThenALaterFailure() async throws {
        let model = ReposModel(
            source: FakeReposSource([.failure(ClientError.notConnected), .success(try stub()), .failure(SourceDown())]),
            status: try .seededFromGolden())
        func content() -> ListContent {
            ReposListView.content(
                hasLoaded: model.hasLoaded, loadError: model.loadError, isEmpty: model.presentation.isEmpty)
        }
        await model.refresh()
        XCTAssertEqual(content(), .failed(RepoActionWording.failure(ClientError.notConnected)))
        XCTAssertFalse(ReposListView.showsRefreshBanner(hasLoaded: model.hasLoaded, loadError: model.loadError))

        // Retry is a refresh: once the service answers, the rows show.
        await model.refresh()
        XCTAssertEqual(content(), .rows)

        // A later failure keeps the rows and shows the stale-data banner.
        await model.refresh()
        XCTAssertEqual(content(), .rows)
        XCTAssertTrue(ReposListView.showsRefreshBanner(hasLoaded: model.hasLoaded, loadError: model.loadError))
    }

    func testTheFailedMessageNamesWhatDidNotLoad() {
        XCTAssertEqual(ReposListView.failedMessage("down"), "Could not load the repositories: down")
    }

    /// The failed state draws, light and dark, and the Retry button adds ink only when the caller can retry. A
    /// loading spinner (the old, wrong state) is not what is drawn: the two pictures differ.
    func testTheFailedStateDrawsWithRetryOnlyWhenTheCallerCanRetry() {
        func ink(_ view: ReposListView, _ name: String, dark: Bool = false) -> Double {
            let probe = HostProbe(view.padding(20).frame(width: 600), width: 600, appearance: dark ? .darkAqua : .aqua)
            defer { probe.close() }
            probe.resize(CGSize(width: 600, height: 200))
            guard let rep = probe.snapshot() else { XCTFail("\(name): no bitmap"); return 0 }
            HostProbe.write(rep, name)
            return HostProbe.inkShare(rep)
        }
        let failed = ReposListView(presentation: .empty, hasLoaded: false, loadError: "down", onRetry: {})
        let failedNoRetry = ReposListView(presentation: .empty, hasLoaded: false, loadError: "down")
        let loading = ReposListView(presentation: .empty, hasLoaded: false)
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"
            let withRetry = ink(failed, "repos-failed-retry-\(mode)", dark: dark)
            let without = ink(failedNoRetry, "repos-failed-\(mode)", dark: dark)
            XCTAssertGreaterThan(without, 0.005, "the failed state drew blank (\(mode))")
            XCTAssertGreaterThan(withRetry, without, "Retry adds a button (\(mode))")
            XCTAssertNotEqual(ink(loading, "repos-loading-\(mode)", dark: dark), without, "failed is not the spinner (\(mode))")
        }
    }
}
