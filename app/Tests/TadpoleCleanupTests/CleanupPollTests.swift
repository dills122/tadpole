import Foundation
import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleCleanup

/// Issue #698: while sizes are measured, the model asks the service again every 3 s (up to 10 times). Each answer used to
/// word every row again on the main actor (50 ms at 200 rows, 150 ms at 2,000, 630 ms at 10,000 [measured, release]).
/// Now the rows are worded off the main actor, an answer equal to the one on screen is not worded again, and a build
/// that a newer change overtook is dropped (generation token).
@MainActor
final class CleanupPollTests: XCTestCase {
    /// Every build of the rows: on which thread and with which sort. A build can be held until the test lets it go.
    final class Builds: @unchecked Sendable {
        // Protected by `lock`.
        private let lock = NSLock()
        private var _log: [(onMain: Bool, sort: CleanupColumn)] = []
        private var holdCall: Int?
        private let release = DispatchSemaphore(value: 0)

        var log: [(onMain: Bool, sort: CleanupColumn)] { lock.withLock { _log } }

        /// Holds the `n`th build (1-based) until `letGo()`.
        func hold(call n: Int) { lock.withLock { holdCall = n } }
        func letGo() { release.signal() }

        var builder: @Sendable (CleanupBuildInputs) -> CleanupPresentation {
            { [self] inputs in
                let n: Int = lock.withLock {
                    _log.append((Thread.isMainThread, inputs.sort.column))
                    return _log.count
                }
                if n == lock.withLock({ holdCall }) { release.wait() }
                return inputs.make()
            }
        }
    }

    func model(_ performer: FakePerformer, _ builds: Builds) -> CleanupModel {
        let m = CleanupModel(performer: performer, pollInterval: .seconds(600), maxPolls: 3)
        m.presentationBuilder = builds.builder
        return m
    }

    func testAnAnswerIsWordedOffTheMainActor() async throws {
        let builds = Builds()
        let m = model(try FakePerformer(candidates: .success(try ownerRatioCandidates(count: 50))), builds)
        await m.refresh()
        XCTAssertEqual(builds.log.count, 1)
        XCTAssertEqual(builds.log.first?.onMain, false, "the rows were worded off the main actor")
        XCTAssertEqual(m.presentation.groups.flatMap(\.rows).count, 50)
        XCTAssertTrue(m.hasLoaded)
    }

    /// The same answer again (a poll where nothing was measured yet) words nothing and changes nothing the view reads.
    func testAnUnchangedAnswerIsNotWordedAgain() async throws {
        let builds = Builds()
        let performer = try FakePerformer(candidates: .success(try ownerRatioCandidates(count: 50)))
        let m = model(performer, builds)
        await m.refresh()
        let before = m.presentation
        let rowsBefore = before.groups.map { g in g.rows.withUnsafeBufferPointer { UnsafeRawPointer($0.baseAddress) } }
        await m.refresh()
        await m.refresh()
        XCTAssertEqual(builds.log.count, 1, "two equal answers were not worded again")
        XCTAssertEqual(m.presentation.groups.map { g in g.rows.withUnsafeBufferPointer { UnsafeRawPointer($0.baseAddress) } },
                       rowsBefore, "the very same rows stay on screen")
        // A changed answer is worded again.
        performer.candidatesResult = .success(try ownerRatioCandidates(count: 50, sizeSalt: 3))
        await m.refresh()
        XCTAssertEqual(builds.log.count, 2)
        XCTAssertNotEqual(m.presentation, before)
    }

    /// The person sorts while an answer is being worded: the late build (with the old sort) is dropped and the answer is
    /// worded again with the new sort; what is on screen is the new answer in the new order.
    func testABuildOvertakenBySortingIsDroppedAndRedone() async throws {
        let builds = Builds()
        let performer = try FakePerformer(candidates: .success(try ownerRatioCandidates(count: 60)))
        let m = model(performer, builds)
        await m.refresh()
        performer.candidatesResult = .success(try ownerRatioCandidates(count: 60, sizeSalt: 7))
        builds.hold(call: 2)
        let poll = Task { await m.refresh() }
        await Wait.until("the poll's build is in flight") { builds.log.count == 2 }
        m.sortBy(.size)  // words the rows on the main actor now, with the list in hand
        XCTAssertEqual(m.sort.column, .size)
        builds.letGo()
        await poll.value
        XCTAssertEqual(builds.log.map(\.sort), [.lastActive, .lastActive, .size, .size], "the overtaken build was redone")
        let sizes = m.presentation.groups[0].rows.compactMap(\.sizeBytes)
        XCTAssertEqual(sizes, sizes.sorted(by: >), "largest first, the person's sort")
        XCTAssertTrue(sizes.allSatisfy { $0 % 1_000_000 == 7 }, "and the poll's new sizes")
    }

    /// A refresh that started later wins: an older answer that arrives after it is not applied over it.
    func testAnOlderRefreshNeverOverwritesANewerOne() async throws {
        let builds = Builds()
        let performer = try FakePerformer(candidates: .success(try ownerRatioCandidates(count: 20)))
        let m = model(performer, builds)
        await m.refresh()
        builds.hold(call: 2)
        performer.candidatesResult = .success(try ownerRatioCandidates(count: 20, sizeSalt: 1))
        let older = Task { await m.refresh() }
        await Wait.until("the older build is in flight") { builds.log.count == 2 }
        performer.candidatesResult = .success(try ownerRatioCandidates(count: 20, sizeSalt: 2))
        let newer = Task { await m.refresh() }
        await Wait.until("the newer build ran") { builds.log.count == 3 }
        await newer.value
        builds.letGo()
        await older.value
        let salts = Set(m.presentation.groups.flatMap(\.rows).compactMap(\.sizeBytes).map { $0 % 1_000_000 })
        XCTAssertEqual(salts, [2], "the newer answer stays on screen")
    }

    /// Selection made while a poll is being worded is kept, and the count beside Review says it.
    func testASelectionMadeDuringABuildIsKept() async throws {
        let builds = Builds()
        let performer = try FakePerformer(candidates: .success(try ownerRatioCandidates(count: 20)))
        let m = model(performer, builds)
        await m.refresh()
        performer.candidatesResult = .success(try ownerRatioCandidates(count: 20, sizeSalt: 9))
        builds.hold(call: 2)
        let poll = Task { await m.refresh() }
        await Wait.until("the poll's build is in flight") { builds.log.count == 2 }
        m.toggle("wt_1")
        builds.letGo()
        await poll.value
        XCTAssertEqual(m.selection, ["wt_1"])
        XCTAssertEqual(m.presentation.selectionText, "1 selected")
        XCTAssertTrue(m.presentation.canReview)
    }
}
