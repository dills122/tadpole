import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleCleanup

/// Audit item K (L1 in #726): the rows stop saying "Active now" when the service is not reachable, and say it again
/// only once a read has been answered after it came back.
@MainActor
final class CleanupConnectionTests: XCTestCase {
    private func rows(_ m: CleanupModel) -> [CleanupPresentation.Row] { m.presentation.groups.flatMap(\.rows) }

    func testADisconnectMakesTheRowsNotCurrentAndTheNextAnswerMakesThemCurrentAgain() async throws {
        let m = CleanupModel(repoId: nil, performer: try FakePerformer(), maxPolls: 0)
        await m.refresh()
        XCTAssertFalse(rows(m).isEmpty)
        XCTAssertTrue(rows(m).allSatisfy(\.activityIsCurrent))
        m.setConnected(false)
        XCTAssertTrue(rows(m).allSatisfy { !$0.activityIsCurrent }, "no read is running, yet the list may be old")
        m.setConnected(true)
        XCTAssertTrue(rows(m).allSatisfy { !$0.activityIsCurrent }, "the list is still the one from before the outage")
        await m.refresh()
        XCTAssertTrue(rows(m).allSatisfy(\.activityIsCurrent))
        m.stop()
    }

    func testADisconnectDuringARefreshKeepsTheAnswerNotCurrent() async throws {
        let p = try FakePerformer()
        p.candidatesGate = Gate()
        let m = CleanupModel(repoId: nil, performer: p, maxPolls: 0)
        let read = Task { await m.refresh() }
        await p.candidatesGate?.reached()
        m.setConnected(false)
        p.candidatesGate?.open()
        await read.value
        XCTAssertFalse(rows(m).isEmpty)
        XCTAssertTrue(rows(m).allSatisfy { !$0.activityIsCurrent }, "the connection was lost while the list was being read")
        XCTAssertNil(m.candidatesSnapshot, "a list read before the loss is not kept for next time")
        m.sortBy(.size)  // words the rows again from what the model knows
        XCTAssertTrue(rows(m).allSatisfy { !$0.activityIsCurrent }, "still the list from before the outage")
        await m.refresh()
        XCTAssertTrue(rows(m).allSatisfy(\.activityIsCurrent))
        m.stop()
    }

    func testALostConnectionIsNotKeptForNextTime() async throws {
        let m = CleanupModel(repoId: nil, performer: try FakePerformer(), maxPolls: 0)
        await m.refresh()
        XCTAssertNotNil(m.candidatesSnapshot)
        m.setConnected(false)
        XCTAssertNil(m.candidatesSnapshot, "a list that may be old is not kept for next time")
    }
}
