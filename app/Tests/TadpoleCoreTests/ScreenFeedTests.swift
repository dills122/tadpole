import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleCore

/// ADR-3.2 and 3.4 (swift-arch WP2): a feed that is dropped without `stop()` still ends its subscription, and the
/// feed's reads obey the newest-answer ticket. No clock: every wait is a count of turns or a state.
@MainActor
final class ScreenFeedTests: XCTestCase {
    /// What the fake screen did, in order.
    final class Reads {
        var count = 0
    }

    func testAFeedDroppedWithoutStopEndsItsSubscription() async {
        let events = TrackedStream()
        await assertFreed(
            "ScreenFeed", streams: [events],
            build: {
                let feed = ScreenFeed<Int>()
                feed.observe(events.stream, refreshNow: false, wants: { _ in true }, refresh: {})
                return feed
            })  // no `use`: nobody calls stop()
    }

    func testStopEndsTheSubscriptionAndHoldsNoTask() async {
        let events = TrackedStream()
        let feed = ScreenFeed<Int>()
        feed.observe(events.stream, refreshNow: false, wants: { _ in true }, refresh: {})
        XCTAssertEqual(feed.heldTaskCount, 1)
        feed.stop()
        XCTAssertEqual(feed.heldTaskCount, 0)
        await Wait.until("the stream's consumer let go") { events.isEnded }
    }

    func testObservingAgainReplacesTheEarlierLoop() async {
        let first = TrackedStream(), second = TrackedStream()
        let feed = ScreenFeed<Int>()
        feed.observe(first.stream, refreshNow: false, wants: { _ in true }, refresh: {})
        feed.observe(second.stream, refreshNow: false, wants: { _ in true }, refresh: {})
        await Wait.until("the first stream ended") { first.isEnded }
        XCTAssertFalse(second.isEnded)
        XCTAssertEqual(feed.heldTaskCount, 1)
        feed.stop()
    }

    func testItReadsAtOnceAndThenOnEveryEventTheScreenWants() async {
        let events = TrackedStream()
        let reads = Reads()
        let feed = ScreenFeed<Int>()
        feed.coalesceSleeper = { _ in }
        feed.observe(events.stream, wants: { $0 == .connected }, refresh: { reads.count += 1 })
        await Wait.until("the first read") { reads.count == 1 }
        events.continuation.yield(.connected)
        await Wait.until("the read the event asked for") { reads.count == 2 }
        feed.stop()
    }

    func testAnEventTheScreenDoesNotWantReadsNothing() async {
        let events = TrackedStream()
        let reads = Reads()
        let feed = ScreenFeed<Int>()
        feed.coalesceSleeper = { _ in }
        feed.observe(events.stream, wants: { _ in false }, refresh: { reads.count += 1 })
        await Wait.until("the first read") { reads.count == 1 }
        events.continuation.yield(.connected)
        for _ in 0..<50 { await Task.yield() }
        XCTAssertEqual(reads.count, 1)
        feed.stop()
    }

    func testRefreshNowFalseWaitsForAnEvent() async {
        let events = TrackedStream()
        let reads = Reads()
        let feed = ScreenFeed<Int>()
        feed.coalesceSleeper = { _ in }
        feed.observe(events.stream, refreshNow: false, wants: { _ in true }, refresh: { reads.count += 1 })
        for _ in 0..<50 { await Task.yield() }
        XCTAssertEqual(reads.count, 0)
        events.continuation.yield(.connected)
        await Wait.until("the read") { reads.count == 1 }
        feed.stop()
    }

    /// #1003: Cleanup follows events after it paints a kept list, and the wait for that list's note goes on.
    func testFollowingKeepsTheFirstPaintNoteWaiting() {
        let feed = ScreenFeed<Int>()
        feed.startNotice(after: { try? await Task.sleep(for: .seconds(600)) }, fire: {})
        feed.follow(
            TrackedStream().stream, refreshNow: false, spacing: .zero, sleeper: { _ in }, demand: { _ in nil }, read: {})
        XCTAssertTrue(feed.isWaitingForNotice)
        feed.stop()
        XCTAssertFalse(feed.isWaitingForNotice)
    }

    // MARK: Newest answer

    func testOnlyTheNewestReadIsAccepted() {
        let feed = ScreenFeed<Int>()
        let first = feed.begin(), second = feed.begin()
        XCTAssertFalse(feed.accepts(first))
        XCTAssertTrue(feed.accepts(second))
    }

    func testAnAnswerOnItsWayWhenTheFeedStopsIsDropped() {
        let feed = ScreenFeed<Int>()
        let ticket = feed.begin()
        feed.stop()
        XCTAssertTrue(feed.isStopped)
        XCTAssertFalse(feed.accepts(ticket))
    }

    func testObservingAgainAfterAPauseAcceptsReadsAgain() {
        let feed = ScreenFeed<Int>()
        feed.pause()
        XCTAssertFalse(feed.accepts(feed.begin()))
        feed.observe(TrackedStream().stream, refreshNow: false, wants: { _ in false }, refresh: {})
        XCTAssertFalse(feed.isStopped)
        XCTAssertTrue(feed.accepts(feed.begin()))
        feed.stop()
    }

    func testAStopThatAllowsLaterReadsDropsOnlyWhatIsOnTheWay() {
        let feed = ScreenFeed<Int>()
        let onItsWay = feed.begin()
        feed.stop(refusingLaterReads: false)
        XCTAssertFalse(feed.accepts(onItsWay))
        XCTAssertTrue(feed.accepts(feed.begin()), "a read started after the stop applies (Cleanup)")
    }

    func testEndingTheObservationLeavesTheTicketsAlone() {
        let feed = ScreenFeed<Int>()
        feed.observe(TrackedStream().stream, refreshNow: false, wants: { _ in true }, refresh: {})
        let onItsWay = feed.begin()
        feed.endObservation()
        XCTAssertEqual(feed.heldTaskCount, 0)
        XCTAssertTrue(feed.accepts(onItsWay), "a read already on its way still applies (Settings)")
    }

    func testAPauseKeepsTheDataOnScreen() {
        let feed = ScreenFeed<Int>()
        feed.succeeded(7, at: Date(timeIntervalSince1970: 1))
        feed.pause()
        XCTAssertEqual(feed.state.value, 7)
        XCTAssertEqual(feed.state.origin, .live)
    }

    // MARK: The measuring poll

    func testThePollAsksAgainAtMostMaxPollsTimes() async {
        let feed = ScreenFeed<Int>(pollInterval: .zero, maxPolls: 3)
        feed.pollSleeper = { _ in }
        let reads = Reads()
        func ask() {
            feed.schedulePoll(awaiting: true) {
                reads.count += 1
                ask()
            }
        }
        ask()
        await Wait.until("three polls") { reads.count == 3 }
        for _ in 0..<50 { await Task.yield() }
        XCTAssertEqual(reads.count, 3, "after maxPolls the feed gives up")
        XCTAssertTrue(feed.pollsExhausted)
        feed.stop()
    }

    func testNothingLeftToMeasureEndsThePollAndStartsTheCountAgain() async {
        let feed = ScreenFeed<Int>(pollInterval: .zero, maxPolls: 2)
        feed.pollSleeper = { _ in }
        let reads = Reads()
        feed.schedulePoll(awaiting: true) { reads.count += 1 }
        await Wait.until("one poll") { reads.count == 1 }
        XCTAssertEqual(feed.polls, 1)
        feed.schedulePoll(awaiting: false) { reads.count += 1 }
        XCTAssertEqual(feed.polls, 0)
        XCTAssertEqual(feed.heldTaskCount, 0)
    }

    func testAPauseCancelsAPollThatIsWaiting() async {
        let gate = Gate()
        let feed = ScreenFeed<Int>(pollInterval: .zero, maxPolls: 3)
        feed.pollSleeper = { _ in await gate.pass() }
        let reads = Reads()
        feed.schedulePoll(awaiting: true) { reads.count += 1 }
        await gate.reached()
        feed.pause()
        gate.open()
        for _ in 0..<50 { await Task.yield() }
        XCTAssertEqual(reads.count, 0, "a poll that was waiting when the screen paused reads nothing")
    }

    // MARK: The notice wait

    func testTheNoticeFiresWhenTheWaitReturnsAndNotAfterACancel() async {
        let feed = ScreenFeed<Int>()
        let fired = Reads()
        feed.startNotice(after: {}, fire: { fired.count += 1 })
        await Wait.until("the notice") { fired.count == 1 }
        let gate = Gate()
        feed.startNotice(after: { await gate.pass() }, fire: { fired.count += 1 })
        await gate.reached()
        feed.cancelNotice()
        gate.open()
        for _ in 0..<50 { await Task.yield() }
        XCTAssertEqual(fired.count, 1, "a cancelled wait shows nothing")
    }
}
