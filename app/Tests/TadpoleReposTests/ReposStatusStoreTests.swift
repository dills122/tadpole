import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleRepos

/// ADR-5.1 (swift-arch WP3): the repositories list does not read the status. Its attention column is worded from the one
/// status store, so a new status redraws it with no read of the list.
@MainActor
final class ReposStatusStoreTests: XCTestCase {
    private func status(attention: Int) throws -> StatusResult {
        try golden("diagnostics.status") { r in
            r["attention"] = Array((r["attention"] as! [[String: Any]]).prefix(attention))
        }
    }

    private func loaded(_ store: StatusStore) async throws -> (ReposModel, FakeReposSource) {
        let list: ReposListResult = try golden("repos.list")
        let source = FakeReposSource([.success((list, []))])
        let model = ReposModel(source: source, status: store)
        await model.refresh()
        return (model, source)
    }

    func testANewStatusRedrawsTheAttentionColumnWithoutReadingTheListAgain() async throws {
        let store = StatusStore.seeded(try status(attention: 2))
        let (model, source) = try await loaded(store)
        XCTAssertEqual(model.presentation.attentionCount, 2)

        store.connectionChanged(.connected(try status(attention: 0)))
        XCTAssertEqual(model.presentation.attentionCount, 0)
        XCTAssertEqual(source.loads, 1, "the list was read once; the status came from the store")
    }

    func testTheLastAttentionStaysOnTheListWhileTheServiceIsAway() async throws {
        let store = StatusStore.seeded(try status(attention: 2))
        let (model, _) = try await loaded(store)
        store.connectionChanged(.daemonDown(.socketMissing, attempt: 1))
        XCTAssertEqual(model.presentation.attentionCount, 2, "the list keeps the last answer, as it did when it read the status itself")
    }

    func testTheListShowsNoAttentionUntilTheStoreHasAStatus() async throws {
        let store = StatusStore.unanswered()
        let (model, _) = try await loaded(store)
        XCTAssertEqual(model.presentation.attentionCount, 0)
        store.connectionChanged(.connected(try status(attention: 2)))
        XCTAssertEqual(model.presentation.attentionCount, 2)
    }

    /// The memo must not hide a new list: the same status with a different list gives the new rows.
    func testANewListIsNotHiddenByTheMemoOfTheOldOne() async throws {
        let store = StatusStore.seeded(try status(attention: 2))
        let full: ReposListResult = try golden("repos.list")
        let one: ReposListResult = try golden("repos.list") { $0["repos"] = Array(($0["repos"] as! [Any]).prefix(1)) }
        let source = FakeReposSource([.success((full, [])), .success((one, []))])
        let model = ReposModel(source: source, status: store)
        await model.refresh()
        let before = model.presentation.groups.flatMap(\.rows).count
        await model.refresh()
        XCTAssertEqual(before, 2)
        XCTAssertEqual(model.presentation.groups.flatMap(\.rows).count, 1)
    }
}
