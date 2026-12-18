import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleCore

/// Issue #929: the service's events are hints, and while the popover and the window are closed they must not make the
/// always-on lists read. `RefreshPolicy` holds them, lets them through when something opens, spaces them out while open,
/// and lets the badge read a held change only after the long interval. No clock: every wait is held by the test.
@MainActor
final class RefreshPolicyTests: XCTestCase {
    /// What reached the list, in order.
    @MainActor final class Received {
        var events: [ClientEvent] = []
        private var task: Task<Void, Never>?
        init(_ stream: AsyncStream<ClientEvent>) {
            task = Task { @MainActor [weak self] in
                for await event in stream { self?.events.append(event) }
            }
        }
        func stop() { task?.cancel() }
    }

    private let window = RefreshPolicy.Timing.standard.eventWindow
    private let background = RefreshPolicy.Timing.standard.backgroundInterval
    private var sleeps = HeldWaits()
    private var policy: RefreshPolicy!

    override func setUp() async throws {
        sleeps = HeldWaits()
        policy = RefreshPolicy(sleeper: sleeps.sleeper)
    }

    override func tearDown() async throws {
        policy.stop()
        sleeps.releaseAll()
    }

    // MARK: Events

    private func repoChanged(_ repo: String, seq: Int) throws -> ClientEvent {
        let line = """
            {"jsonrpc":"2.0","method":"events.repoChanged","params":{"subscription_id":"s","seq":\(seq),\
            "change":"updated","repo_id":"\(repo)"}}
            """
        return .notification(.repoChanged(
            try TadpoleCoding.makeDecoder().decode(RPCNotification<RepoChanged>.self, from: Data(line.utf8)).params))
    }

    private func golden<P: Codable & Sendable>(_ type: P.Type, _ name: String) throws -> P {
        try TadpoleCoding.makeDecoder().decode(RPCNotification<P>.self, from: Data(contentsOf: goldenURL(name))).params
    }

    private func worktreeChanged() throws -> ClientEvent {
        .notification(.worktreeChanged(try golden(WorktreeChanged.self, "events.worktreeChanged.notification.json")))
    }

    private func attentionChanged() throws -> ClientEvent {
        .notification(.attentionChanged(try golden(AttentionChanged.self, "events.attentionChanged.notification.json")))
    }

    /// Lets the pump and the reader run until nothing more moves.
    private func settle() async { for _ in 0..<200 { await Task.yield() } }

    // MARK: Closed

    func testWhileClosedABurstReachesNoListAndTheWindowOpeningLetsOneHintPerRepositoryThrough() async throws {
        let source = TrackedStream()
        let received = Received(policy.events(from: source.stream, gate: .whileOpen(background: false)))
        let repos = ["repo_a", "repo_b", "repo_c", "repo_d"]
        // Eleven minutes of the old 30 s reconcile: 4 repositories every pass, and one worktree.
        for pass in 0..<22 {
            for (index, repo) in repos.enumerated() { source.continuation.yield(try repoChanged(repo, seq: pass * 4 + index)) }
        }
        source.continuation.yield(try worktreeChanged())
        await settle()
        XCTAssertEqual(received.events, [], "closed: nothing reaches the list, so nothing is read")
        XCTAssertEqual(sleeps.count(background), 0, "the repository list has no background read")

        policy.setWindowOpen(true)
        await settle()
        let expected = try repos.map { try repoChanged($0, seq: 21 * 4 + repos.firstIndex(of: $0)!) } + [try worktreeChanged()]
        XCTAssertEqual(received.events, expected, "one hint per repository and kind, the newest, in first-seen order")
        XCTAssertEqual(sleeps.count(window), 1, "what follows waits out a window")
        received.stop()
    }

    func testOpeningThePopoverCoversWhatWasHeldAndSpacesOutWhatFollows() async throws {
        let source = TrackedStream()
        let received = Received(policy.events(from: source.stream, gate: .whileOpen(background: true)))
        for seq in 0..<10 { source.continuation.yield(try repoChanged("repo_a", seq: seq)) }
        await settle()
        XCTAssertEqual(sleeps.count(background), 1)

        XCTAssertTrue(policy.setPopoverOpen(true), "the caller reads the lists once")
        XCTAssertFalse(policy.setPopoverOpen(true), "a second report of the same opening reads nothing")
        await settle()
        XCTAssertEqual(received.events, [], "the popover's own read covers what was held")
        XCTAssertEqual(sleeps.count(window), 1, "events right after the popover's read wait out a window")

        sleeps.release(background)
        await settle()
        XCTAssertEqual(received.events, [], "the background wait was dropped with what it waited for")

        source.continuation.yield(try repoChanged("repo_a", seq: 20))
        source.continuation.yield(try repoChanged("repo_a", seq: 21))
        await settle()
        XCTAssertEqual(received.events, [])
        sleeps.release(window)
        await settle()
        XCTAssertEqual(received.events, [try repoChanged("repo_a", seq: 21)])
        received.stop()
    }

    func testTheBadgeReadsAHeldChangeOnlyAfterTheLongInterval() async throws {
        let source = TrackedStream()
        let received = Received(policy.events(from: source.stream, scope: .status, gate: .whileOpen(background: true)))
        for _ in 0..<10 { source.continuation.yield(try attentionChanged()) }
        source.continuation.yield(try repoChanged("repo_a", seq: 1))  // not the status's: dropped
        await settle()
        XCTAssertEqual(received.events, [])
        XCTAssertEqual(sleeps.count(background), 1, "one long wait, however many events")

        sleeps.release(background)
        await settle()
        XCTAssertEqual(received.events, [try attentionChanged()], "one hint after the interval")

        // Nothing changed since: the next interval passes without a read, and without a wait.
        sleeps.release(window)
        await settle()
        XCTAssertEqual(sleeps.count(background), 0)
        XCTAssertEqual(received.events.count, 1)
        received.stop()
    }

    func testAFreshConnectionAlwaysPassesAndCoversWhatWasHeld() async throws {
        let source = TrackedStream()
        let received = Received(policy.events(from: source.stream, gate: .whileOpen(background: false)))
        source.continuation.yield(try repoChanged("repo_a", seq: 1))
        source.continuation.yield(.connected)
        await settle()
        XCTAssertEqual(received.events, [.connected], "the first-launch rule and a reconnect still read the list")

        sleeps.release(window)
        policy.setWindowOpen(true)
        await settle()
        XCTAssertEqual(received.events, [.connected], "the reconnect's read covered the held hint")
        received.stop()
    }

    // MARK: Open

    func testWhileOpenTheFirstEventPassesAtOnceAndTheRestOncePerWindow() async throws {
        policy.setWindowOpen(true)
        let source = TrackedStream()
        let received = Received(policy.events(from: source.stream, gate: .whileOpen(background: false)))
        for seq in 0..<30 { source.continuation.yield(try repoChanged("repo_a", seq: seq)) }
        await settle()
        XCTAssertEqual(received.events, [try repoChanged("repo_a", seq: 0)], "30 events are not 30 reads")
        XCTAssertEqual(sleeps.count(window), 1)

        sleeps.release(window)
        await settle()
        XCTAssertEqual(received.events.last, try repoChanged("repo_a", seq: 29), "the last hint is never lost")
        XCTAssertEqual(received.events.count, 2)
        XCTAssertEqual(sleeps.count(window), 1, "the batch opens the next window")

        sleeps.release(window)
        await settle()
        XCTAssertEqual(sleeps.count(window), 0, "nothing new: idle again")
        source.continuation.yield(try repoChanged("repo_b", seq: 40))
        await settle()
        XCTAssertEqual(received.events.count, 3, "after a quiet window the next event passes at once")
        received.stop()
    }

    func testClosingInsideAWindowHoldsWhatTheWindowHeld() async throws {
        policy.setWindowOpen(true)
        let source = TrackedStream()
        let received = Received(policy.events(from: source.stream, gate: .whileOpen(background: false)))
        source.continuation.yield(try repoChanged("repo_a", seq: 1))
        source.continuation.yield(try repoChanged("repo_a", seq: 2))
        await settle()
        policy.setWindowOpen(false)
        sleeps.release(window)
        await settle()
        XCTAssertEqual(received.events, [try repoChanged("repo_a", seq: 1)], "closed by the window's end: held")

        policy.setWindowOpen(true)
        await settle()
        XCTAssertEqual(received.events.last, try repoChanged("repo_a", seq: 2))
        received.stop()
    }

    func testAWindowScreenIsSpacedOutButNotHeldWhileClosed() async throws {
        let source = TrackedStream()
        let received = Received(policy.events(from: source.stream, gate: .spacedOnly))
        source.continuation.yield(try worktreeChanged())
        source.continuation.yield(try repoChanged("repo_a", seq: 1))
        await settle()
        XCTAssertEqual(received.events, [try worktreeChanged()], "the window's screens listen only while it shows them")
        XCTAssertTrue(policy.setPopoverOpen(true))
        await settle()
        XCTAssertEqual(received.events.count, 1, "the popover's read is not theirs: what they hold waits for the window")
        sleeps.release(window)
        await settle()
        XCTAssertEqual(received.events, [try worktreeChanged(), try repoChanged("repo_a", seq: 1)])
        received.stop()
    }

    // MARK: Lifetime

    func testEndingTheListsStreamEndsTheSubscription() async throws {
        let source = TrackedStream()
        let received = Received(policy.events(from: source.stream, gate: .whileOpen(background: true)))
        source.continuation.yield(try attentionChanged())
        await settle()
        XCTAssertEqual(policy.openStreamCount, 1)
        received.stop()
        await Wait.until("the source's consumer let go") { source.isEnded }
        await Wait.until("the policy forgot the stream") { self.policy.openStreamCount == 0 }
    }

    func testAPolicyDroppedWithoutStopEndsItsListsStreamsAndLetsTheSourceGo() async throws {
        let source = TrackedStream()
        var listStream: AsyncStream<ClientEvent>?
        await assertFreed(
            "RefreshPolicy", streams: [source],
            build: {
                let dropped = RefreshPolicy(sleeper: sleeps.sleeper)
                listStream = dropped.events(from: source.stream, gate: .whileOpen(background: true))
                return dropped
            })  // no `use`: nobody calls stop()
        // The list's own stream ended with it, so a list reading it is not left waiting.
        let stream = try XCTUnwrap(listStream)
        var after = 0
        for await _ in stream { after += 1 }
        XCTAssertEqual(after, 0)
    }

    func testStopEndsEveryStream() async throws {
        let source = TrackedStream()
        let stream = policy.events(from: source.stream, gate: .whileOpen(background: false))
        var ended = false
        let reader = Task { @MainActor in
            for await _ in stream {}
            ended = true
        }
        policy.stop()
        await reader.value
        XCTAssertTrue(ended)
        XCTAssertEqual(policy.openStreamCount, 0)
        await Wait.until("the source's consumer let go") { source.isEnded }
    }
}
