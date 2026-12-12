import Foundation
import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleRepos

@MainActor
final class PolishUpdatedTests: XCTestCase {
    func testOnlyASuccessfulReadChangesTheUpdatedTime() async {
        let source = UpdatedSource()
        let model = ReposModel(source: source, status: .unanswered())
        let fixed = Date(timeIntervalSince1970: 1_000)
        model.refreshDate = { fixed }
        XCTAssertNil(model.lastUpdated)
        await model.refresh()
        XCTAssertEqual(model.lastUpdated, fixed)
        source.fail = true
        model.refreshDate = { fixed.addingTimeInterval(60) }
        await model.refresh()
        XCTAssertEqual(model.lastUpdated, fixed)
    }
}

@MainActor
private final class UpdatedSource: ReposSource {
    var fail = false
    func load() async throws -> ReposListResult {
        if fail { throw ClientError.notConnected }
        return try goldenResult("repos.list")
    }
}
