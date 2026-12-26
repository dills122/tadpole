import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleCleanup

/// #1003: a bulk removal is reviewed and confirmed only from a list that answers for what the service holds now.
@MainActor
final class CleanupRemovalSafetyTests: XCTestCase {
    private let repo = "repo_a1b2c3"
    private let id = "wt_feat01"

    // MARK: Events

    private func decoded<P: Decodable>(_ type: P.Type, _ params: [String: Any]) throws -> P {
        var full: [String: Any] = ["subscription_id": "made-up", "seq": 1]
        full.merge(params) { $1 }
        return try TadpoleCoding.makeDecoder().decode(P.self, from: JSONSerialization.data(withJSONObject: full))
    }

    private func worktreeEvent(
        _ id: String, repo other: String? = nil, fields: [String] = ["local_changes"], change: String = "updated"
    ) throws -> ClientEvent {
        .notification(.worktreeChanged(try decoded(WorktreeChanged.self, [
            "change": change, "repo_id": other ?? repo, "worktree_id": id, "fields": fields,
        ])))
    }

    /// All that pause and resume publish.
    private func repoEvent(_ other: String? = nil) throws -> ClientEvent {
        .notification(.repoChanged(try decoded(RepoChanged.self, ["change": "updated", "repo_id": other ?? repo])))
    }

    private func settingsEvent(repo other: String? = nil) throws -> ClientEvent {
        var params: [String: Any] = ["scope": other == nil ? "app" : "repo"]
        if let other { params["repo_id"] = other }
        return .notification(.settingsChanged(try decoded(SettingsChanged.self, params)))
    }

    private func resyncEvent() throws -> ClientEvent {
        .notification(.resync(try decoded(Resync.self, ["reason": "events_dropped"])))
    }

    // MARK: Helpers

    /// Waits for a state under a short hang guard, so that a wrong build fails here and goes on to open the gates it
    /// holds. Only the guard reads a clock; nothing is asserted about time. `FakePerformer` records a call before it
    /// waits at a gate, so the record says the call is on its way, and a call that is refused cannot hang the test.
    private func expect(
        _ what: String, file: StaticString = #filePath, line: UInt = #line, _ condition: () -> Bool
    ) async {
        let giveUp = ContinuousClock.now.advanced(by: .seconds(10))
        while !condition() {
            if ContinuousClock.now > giveUp { return XCTFail("never happened: \(what)", file: file, line: line) }
            await Task.yield()
        }
    }

    private func reads(_ p: FakePerformer) -> Int { p.calls.filter { $0.hasPrefix("candidates") }.count }

    private func model(_ p: FakePerformer) -> CleanupModel { CleanupModel(repoId: repo, performer: p, maxPolls: 0) }

    /// Listed, the one selectable row ticked.
    private func ticked(_ p: FakePerformer) async -> CleanupModel {
        let m = model(p)
        await m.refresh()
        m.toggle(id)
        return m
    }

    private func reviewing(_ p: FakePerformer) async -> CleanupModel {
        let m = await ticked(p)
        await m.review()
        guard case .reviewing = m.phase else {
            XCTFail("expected a review, got \(m.phase)")
            return m
        }
        return m
    }

    private func review(_ m: CleanupModel, file: StaticString = #filePath, line: UInt = #line) throws -> CleanupReview {
        guard case .reviewing(let r) = m.phase else {
            XCTFail("expected a review, got \(m.phase)", file: file, line: line)
            throw CancellationError()
        }
        return r
    }

    private func dryRuns(_ p: FakePerformer) -> Int { p.calls.filter { $0.hasSuffix("dry=true") }.count }
    private func removals(_ p: FakePerformer) -> [String] { p.calls.filter { $0.hasSuffix("dry=false") } }
    private func ids(_ m: CleanupModel) -> Set<String> { Set(m.presentation.groups.flatMap(\.rows).map(\.id)) }
    private func golden_() throws -> CandidatesResult { try golden("cleanup.candidates") }

    /// The golden answer with its first (selectable) row edited, or left out when `edit` returns false.
    private func answer(_ edit: (inout [String: Any], inout [String: Any]) -> Bool) throws -> CandidatesResult {
        try golden("cleanup.candidates") { r in
            var list = r["candidates"] as! [[String: Any]]
            var row = list[0]
            var worktree = row["worktree"] as! [String: Any]
            let keep = edit(&row, &worktree)
            row["worktree"] = worktree
            if keep { list[0] = row } else { list.removeFirst() }
            r["candidates"] = list
        }
    }

    // MARK: A list that may be old

    func testAFailedRefreshTurnsReviewOffAndNothingIsSent() async throws {
        let p = try FakePerformer()
        let m = await ticked(p)
        XCTAssertTrue(m.canReview)
        p.candidatesResult = .failure(ClientError.timeout)
        await m.refresh()
        XCTAssertFalse(m.listIsCurrent)
        XCTAssertFalse(m.canReview)
        await m.review()
        XCTAssertEqual(dryRuns(p), 0)
        XCTAssertEqual(m.selection, [id], "a failed read takes no tick")
        p.candidatesResult = .success(try golden_())
        await m.refresh()
        XCTAssertTrue(m.canReview, "the next good answer is enough")
    }

    func testAFailedRefreshUnderAnOpenReviewStopsTheRemoval() async throws {
        let p = try FakePerformer()
        let m = await reviewing(p)
        p.candidatesResult = .failure(ClientError.timeout)
        await m.refresh()
        XCTAssertTrue(try review(m).isStale)
        XCTAssertFalse(try review(m).canConfirm)
        await m.confirm()
        p.candidatesResult = .success(try golden_())
        await m.refresh()
        XCTAssertTrue(try review(m).isStale, "a later good answer does not bring the old review back")
        await m.confirm()
        XCTAssertEqual(removals(p), [])
    }

    func testADisconnectStalesTheReviewBeforeAndAfterTheNextAnswer() async throws {
        let p = try FakePerformer()
        let m = await reviewing(p)
        m.setConnected(false)
        m.setConnected(true)
        XCTAssertTrue(try review(m).isStale)
        await m.confirm()
        await m.refresh()
        XCTAssertTrue(try review(m).isStale)
        await m.confirm()
        XCTAssertEqual(removals(p), [])
        m.cancel()
        XCTAssertTrue(m.canReview, "a new review can start from the fresh answer")
        await m.review()
        await m.confirm()
        XCTAssertEqual(removals(p), ["remove wt_feat01 dry=false"])
    }

    func testAReconnectOrResyncHintAloneStalesTheReview() async throws {
        for event in [ClientEvent.connected, try resyncEvent()] {
            let p = try FakePerformer()
            let m = await reviewing(p)
            XCTAssertEqual(m.hear(event), .now)
            XCTAssertTrue(try review(m).isStale, "\(event)")
            XCTAssertFalse(m.listIsCurrent)
            await m.confirm()
            XCTAssertEqual(removals(p), [])
        }
    }

    // MARK: Events

    func testAHintDuringTheDryRunStalesTheReviewItReturns() async throws {
        for event in [try worktreeEvent(id), try settingsEvent(), try resyncEvent()] {
            let p = try FakePerformer()
            let gate = Gate()
            p.dryRunGate = gate
            let m = await ticked(p)
            let preview = Task { await m.review() }
            await expect("the dry run is sent") { dryRuns(p) == 1 }
            _ = m.hear(event)
            gate.open()
            await preview.value
            XCTAssertTrue(try review(m).isStale, "\(event)")
            await m.confirm()
            XCTAssertEqual(removals(p), [], "\(event)")
        }
    }

    /// Issue #1044: a commit elsewhere in the repository holds Confirm until the list is read again, no longer.
    func testARepositoryEventDuringTheDryRunHoldsConfirmUntilTheNextAnswer() async throws {
        let p = try FakePerformer()
        let gate = Gate()
        p.dryRunGate = gate
        let m = await ticked(p)
        let preview = Task { await m.review() }
        await expect("the dry run is sent") { dryRuns(p) == 1 }
        _ = m.hear(try repoEvent())
        gate.open()
        await preview.value
        XCTAssertFalse(try review(m).isStale)
        XCTAssertFalse(m.canConfirm)
        await m.confirm()
        XCTAssertEqual(removals(p), [])
        await m.refresh()
        XCTAssertTrue(m.canConfirm)
    }

    /// The read is the one the event itself asks for, through the event feed, under the open review.
    func testARepositoryEventReadsTheListAgainUnderAnOpenReview() async throws {
        let p = try FakePerformer()
        let m = await reviewing(p)
        let (events, send) = AsyncStream<ClientEvent>.makeStream()
        m.follow(events, refreshNow: false, spacing: .zero, sleeper: { _ in })
        defer { m.dispose() }
        send.yield(try repoEvent())
        await expect("the list is read again and Confirm is back") { reads(p) == 2 && m.canConfirm }
        await m.confirm()
        XCTAssertEqual(removals(p).count, 1)
    }

    func testAnEventOnATickedRowTurnsReviewOffAtOnce() async throws {
        for change in ["updated", "removed"] {
            let p = try FakePerformer()
            let m = await ticked(p)
            XCTAssertEqual(m.hear(try worktreeEvent(id, change: change)), .spaced)
            XCTAssertFalse(m.canReview, change)
            await m.review()
            XCTAssertEqual(dryRuns(p), 0)
            await m.refresh()
            XCTAssertTrue(m.canReview, "an answer asked for after the event is current")
        }
    }

    func testAnAnswerAskedForBeforeAnEventDoesNotClearIt() async throws {
        for event in [try worktreeEvent(id), try repoEvent()] {
            let p = try FakePerformer()
            let m = await ticked(p)
            let gate = Gate()
            p.candidatesGate = gate
            let read = Task { await m.refresh() }
            await expect("the read is on its way") { reads(p) == 2 }
            _ = m.hear(event)
            gate.open()
            await read.value
            XCTAssertFalse(m.canReview, "\(event)")
            await m.refresh()
            XCTAssertTrue(m.canReview, "\(event)")
        }
    }

    func testAMeasuredSizeAloneChangesNothingAboutWhatMayGo() async throws {
        let p = try FakePerformer()
        let m = await ticked(p)
        XCTAssertEqual(m.hear(try worktreeEvent(id, fields: ["space"])), .spaced)
        XCTAssertTrue(m.canReview)
        await m.review()
        _ = m.hear(try worktreeEvent(id, fields: ["space"]))
        p.candidatesResult = .success(try answer { _, worktree in
            var space = worktree["space"] as! [String: Any]
            space["private_bytes"] = 49_000_000
            space["estimated_reclaimable_bytes"] = 49_000_000
            worktree["space"] = space
            return true
        })
        await m.refresh()
        XCTAssertFalse(try review(m).isStale)
        await m.confirm()
        XCTAssertEqual(removals(p), ["remove wt_feat01 dry=false"])
    }

    func testAnAnswerThatDropsProtectsOrChangesAReviewedWorktreeStalesTheReview() async throws {
        let changed: [(String, Bool, CandidatesResult)] = [
            ("gone", false, try answer { _, _ in false }),
            ("locked", false, try answer { row, worktree in
                row["selectable"] = false
                worktree["protections"] = ["locked"]
                return true
            }),
            ("edited", true, try answer { _, worktree in
                var local = worktree["local_changes"] as! [String: Any]
                local["state"] = "changes"
                local["unstaged"] = true
                worktree["local_changes"] = local
                return true
            }),
            ("moved HEAD", true, try answer { _, worktree in
                worktree["head"] = String(repeating: "a", count: 40)
                return true
            }),
        ]
        for (what, keepsTick, result) in changed {
            let p = try FakePerformer()
            let m = await reviewing(p)
            p.candidatesResult = .success(result)
            await m.refresh()
            XCTAssertTrue(try review(m).isStale, what)
            XCTAssertEqual(m.selection, keepsTick ? [id] : [], what)
            await m.confirm()
            XCTAssertEqual(removals(p), [], what)
        }
    }

    func testAPauseAndResumeElsewhereTakesTheTicksAndTheReview() async throws {
        let p = try FakePerformer()
        let m = await reviewing(p)
        XCTAssertEqual(m.hear(try repoEvent()), .spaced)
        XCTAssertFalse(m.canConfirm, "at once, before any read")
        p.candidatesResult = .success(try golden("cleanup.candidates") { $0["candidates"] = [[String: Any]]() })
        await m.refresh()
        XCTAssertTrue(try review(m).isStale, "the reviewed row is gone")
        XCTAssertTrue(m.selection.isEmpty)
        _ = m.hear(try repoEvent())
        p.candidatesResult = .success(try golden_())
        await m.refresh()
        XCTAssertTrue(m.selection.isEmpty, "resume ticks nothing again")
        await m.confirm()
        XCTAssertEqual(removals(p), [])
    }

    func testAPolicyChangeStalesTheReview() async throws {
        for event in [try settingsEvent(), try settingsEvent(repo: repo)] {
            let p = try FakePerformer()
            let m = await reviewing(p)
            XCTAssertEqual(m.hear(event), .spaced)
            XCTAssertTrue(try review(m).isStale, "\(event)")
        }
    }

    func testAReviewKeptWhileEventsAreNotHeardIsStale() async throws {
        let p = try FakePerformer()
        let m = await reviewing(p)
        m.pause()
        XCTAssertTrue(try review(m).isStale)
        await m.refresh()
        XCTAssertTrue(try review(m).isStale)
        await m.confirm()
        XCTAssertEqual(removals(p), [])
        m.cancel()
        XCTAssertTrue(m.canReview)
    }

    /// The window gives the model every event as it comes; none is merged with another before the model has seen it.
    func testEveryEventOfABurstIsHeardBeforeAnyIsMerged() async throws {
        let p = try FakePerformer()
        let m = await ticked(p)
        let waits = HeldWaits()
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        m.follow(events, refreshNow: false, spacing: .seconds(10), sleeper: waits.sleeper)
        continuation.yield(try worktreeEvent(id))
        continuation.yield(try worktreeEvent("wt_feat03"))
        await expect("both rows are heard of") { m.changedRows == [id, "wt_feat03"] }
        XCTAssertFalse(m.canReview)
        XCTAssertEqual(p.calls, ["candidates repo_a1b2c3"], "nothing is read for each row")
        await expect("the burst is being gathered") { waits.count(ScreenFeed<CandidatesResult>.gatherWindow) == 1 }
        waits.release(ScreenFeed<CandidatesResult>.gatherWindow)
        await expect("the one read lands") { m.canReview }
        XCTAssertEqual(p.calls.count, 2)
        m.stop()
        continuation.finish()
        for _ in 0..<100 { await Task.yield() }  // a cancelled wait that had not begun begins now
        waits.releaseAll()
    }

    // MARK: An answer still being worded

    /// The golden list with its selectable row left out, then with it no longer selectable.
    private func contradictions() throws -> [(String, CandidatesResult)] {
        [("left out", try answer { _, _ in false }),
         ("unselectable", try answer { row, _ in row["selectable"] = false; return true })]
    }

    /// Listed and ticked, with the second wording of the rows held until `builds.letGo()`.
    private func tickedWithHeldWording(_ p: FakePerformer, _ builds: CleanupPollTests.Builds) async -> CleanupModel {
        let m = model(p)
        m.presentationBuilder = builds.builder
        await m.refresh()
        m.toggle(id)
        builds.hold(call: 2)
        return m
    }

    func testAnAnswerThatContradictsAnOpenReviewStopsTheRemovalBeforeItsRowsAreWorded() async throws {
        for (what, newer) in try contradictions() {
            let p = try FakePerformer()
            let builds = CleanupPollTests.Builds()
            let m = await tickedWithHeldWording(p, builds)
            await m.review()
            p.candidatesResult = .success(newer)
            let poll = Task { await m.refresh() }
            await expect("the rows are being worded") { builds.log.count == 2 }
            XCTAssertTrue(try review(m).isStale, what)
            await m.confirm()
            XCTAssertEqual(removals(p), [], what)
            builds.letGo()
            await poll.value
            XCTAssertTrue(try review(m).isStale, what)
        }
    }

    func testNoReviewStartsWhileAContradictingAnswerIsWorded() async throws {
        for (what, newer) in try contradictions() {
            let p = try FakePerformer()
            let builds = CleanupPollTests.Builds()
            let m = await tickedWithHeldWording(p, builds)
            p.candidatesResult = .success(newer)
            let poll = Task { await m.refresh() }
            await expect("the rows are being worded") { builds.log.count == 2 }
            XCTAssertFalse(m.canReview, what)
            await m.review()
            await m.confirm()
            XCTAssertEqual(dryRuns(p), 0, what)
            XCTAssertEqual(removals(p), [], what)
            builds.letGo()
            await poll.value
        }
    }

    /// The newer read retires the older one's right to show its rows, not what it has already taken away.
    func testAContradictionOutlivesANewerReadThatHasNotAnswered() async throws {
        for (what, newer) in try contradictions() {
            let p = try FakePerformer()
            let builds = CleanupPollTests.Builds()
            let m = await tickedWithHeldWording(p, builds)
            p.candidatesResult = .success(newer)
            let poll = Task { await m.refresh() }
            await expect("the rows are being worded") { builds.log.count == 2 }
            let gate = Gate()
            p.candidatesGate = gate
            let manual = Task { await m.refresh() }
            await expect("the newer read is on its way") { reads(p) == 3 }
            XCTAssertFalse(m.canReview, what)
            builds.letGo()
            await poll.value
            XCTAssertFalse(m.canReview, "also after the older rows are thrown away: \(what)")
            await m.review()
            await m.confirm()
            XCTAssertEqual(removals(p), [], what)

            // The newer answer is the one that counts, and it lists the worktree as before.
            p.candidatesResult = .success(try golden_())
            gate.open()
            await manual.value
            XCTAssertTrue(m.canReview, what)
        }
    }

    func testAnOlderReplyLandingBehindANewerReadStillTakesAway() async throws {
        for (what, newer) in try contradictions() {
            let p = try FakePerformer()
            let m = await ticked(p)
            let first = Gate()
            p.candidatesGate = first
            let older = Task { await m.refresh() }
            await expect("the older read is on its way") { reads(p) == 2 }
            let second = Gate()
            p.candidatesGate = second
            let later = Task { await m.refresh() }
            await expect("the newer read is on its way") { reads(p) == 3 }
            p.candidatesResult = .success(newer)
            first.open()
            await older.value
            XCTAssertFalse(m.canReview, what)
            await m.review()
            XCTAssertEqual(dryRuns(p), 0, what)
            p.candidatesResult = .success(try golden_())
            second.open()
            await later.value
            XCTAssertTrue(m.canReview, what)
        }
    }

    /// A newer read already on its way when the reply lands cannot undo it: it may have been answered first.
    func testAReadAskedBeforeTheContradictionArrivedDoesNotUndoIt() async throws {
        for (what, newer) in try contradictions() {
            let p = try FakePerformer()
            let m = await ticked(p)
            let first = Gate(), second = Gate(), third = Gate()
            p.candidatesGate = first
            let older = Task { await m.refresh() }
            await expect("the older read is on its way") { reads(p) == 2 }
            p.candidatesGate = second
            let later = Task { await m.refresh() }
            await expect("the newer read is on its way") { reads(p) == 3 }
            p.candidatesResult = .success(newer)
            first.open()
            await older.value

            p.candidatesGate = third
            p.candidatesResult = .success(try golden_())
            second.open()
            await expect("a read is asked after the contradiction") { reads(p) == 4 }
            XCTAssertFalse(m.canReview, what)
            third.open()
            await later.value
            XCTAssertTrue(m.canReview, what)
        }
    }

    /// The follow-up read can be asked from inside a measuring poll, whose task the next wait has already cancelled.
    func testTheReadAskedFromInsideAMeasuringPollIsSent() async throws {
        let list = try ownerRatioCandidates(count: 2, measuring: true)
        let p = try FakePerformer(candidates: .success(list))
        let m = CleanupModel(repoId: repo, performer: p, pollInterval: .seconds(600), maxPolls: 1)
        let sleeps = HeldSleeps()
        m.pollSleeper = sleeps.sleeper
        await m.refresh()
        m.toggle("wt_0")
        await expect("the poll is waiting") { sleeps.isWaiting }

        let manualGate = Gate(), pollGate = Gate()
        p.candidatesGate = manualGate
        let manual = Task { await m.refresh() }
        await expect("the manual read is on its way") { reads(p) == 2 }
        p.candidatesGate = pollGate
        sleeps.release()
        await expect("the last poll is on its way") { reads(p) == 3 }

        p.candidatesResult = .success(list.without(["wt_0"]))
        manualGate.open()
        await manual.value
        XCTAssertFalse(m.canReview)

        p.candidatesGate = nil
        p.candidatesResult = .success(list)
        pollGate.open()
        await expect("a read is asked after the contradiction") { reads(p) == 4 }
        await expect("and it gives the tick back") { m.canReview }
        m.stop()
    }

    /// A reply can contradict a row that is not on screen yet: one a newer read is about to show as removable.
    func testAContradictionOfARowNotShownYetStillTakesItAway() async throws {
        for (what, contradiction) in try contradictions() {
            for heldWhileWorded in [true, false] {
                let when = "\(what), \(heldWhileWorded ? "while worded" : "before the newer reply")"
                let unselectable = try answer { row, _ in row["selectable"] = false; return true }
                let p = try FakePerformer(candidates: .success(unselectable))
                let builds = CleanupPollTests.Builds()
                let m = model(p)
                m.presentationBuilder = builds.builder
                await m.refresh()

                let first = Gate(), second = Gate(), third = Gate()
                p.candidatesGate = first
                let older = Task { await m.refresh() }
                await expect("the older read is on its way") { reads(p) == 2 }
                p.candidatesResult = .success(try golden_())
                if heldWhileWorded { builds.hold(call: 2) }
                p.candidatesGate = heldWhileWorded ? nil : second
                let newer = Task { await m.refresh() }
                await expect("the newer read is under way") {
                    heldWhileWorded ? builds.log.count == 2 : reads(p) == 3
                }
                p.candidatesResult = .success(contradiction)
                first.open()
                await older.value

                p.candidatesGate = third
                p.candidatesResult = .success(try golden_())
                if heldWhileWorded { builds.letGo() } else { second.open() }
                await expect("a read is asked after the contradiction") { reads(p) == 4 }
                m.toggle(id)
                XCTAssertEqual(m.selection, [id], when)
                XCTAssertFalse(m.canReview, when)
                await m.review()
                await m.confirm()
                XCTAssertEqual(dryRuns(p), 0, when)
                XCTAssertEqual(removals(p), [], when)
                third.open()
                await newer.value
                XCTAssertTrue(m.canReview, when)
            }
        }
    }

    // MARK: Every order of two overlapping reads

    /// The second read is always asked before the first is shown.
    private enum Order: CaseIterable {
        case bothAsked_firstReplies, bothAsked_secondReplies
        case askedWhileFirstIsWorded_firstWorded, askedWhileFirstIsWorded_secondShown
    }

    private enum Says: CaseIterable { case removable, notRemovable, gone }

    /// What a reply says of the ticked row. The size differs each time, so that every reply has rows to word.
    private func reply(_ says: Says, size: Int) throws -> CandidatesResult {
        try answer { row, worktree in
            var space = worktree["space"] as! [String: Any]
            space["estimated_reclaimable_bytes"] = size
            worktree["space"] = space
            if says == .notRemovable { row["selectable"] = false }
            return says != .gone
        }
    }

    func testNoOrderOfTwoOverlappingReadsAuthorizesARemoval() async throws {
        for order in Order.allCases {
            for first in Says.allCases {
                for second in Says.allCases {
                    for reviewOpen in [false, true] {
                        try await overlap(order, first, second, reviewOpen: reviewOpen)
                    }
                }
            }
        }
    }

    private func overlap(_ order: Order, _ first: Says, _ second: Says, reviewOpen: Bool) async throws {
        let what = "\(order), first \(first), second \(second), review open \(reviewOpen)"
        let p = try FakePerformer()
        let builds = CleanupPollTests.Builds()
        let m = model(p)
        m.presentationBuilder = builds.builder
        await m.refresh()
        m.toggle(id)
        if reviewOpen { await m.review() }
        let firstGate = Gate(), secondGate = Gate(), again = Gate()

        /// Nothing may be reviewed or confirmed here.
        func withheld(_ step: String) async throws {
            if m.selection.isEmpty { m.toggle(id) }
            XCTAssertFalse(m.canReview, "\(what): \(step)")
            if reviewOpen {
                XCTAssertTrue(try review(m).isStale, "\(what): \(step)")
                await m.confirm()
            } else {
                await m.review()
            }
            XCTAssertEqual(removals(p), [], "\(what): \(step)")
            XCTAssertEqual(dryRuns(p), reviewOpen ? 1 : 0, "\(what): \(step)")
        }
        func replyFirst() throws {
            p.candidatesResult = .success(try reply(first, size: 1))
            firstGate.open()
        }
        func replySecond() throws {
            p.candidatesResult = .success(try reply(second, size: 2))
            secondGate.open()
        }

        p.candidatesGate = firstGate
        let older = Task { await m.refresh() }
        await expect("\(what): the first read is asked") { reads(p) == 2 }
        let wordsFirst = order == .askedWhileFirstIsWorded_firstWorded || order == .askedWhileFirstIsWorded_secondShown
        if wordsFirst {
            builds.hold(call: 2)
            try replyFirst()
            await expect("\(what): the first reply is being worded") { builds.log.count == 2 }
        }
        p.candidatesGate = secondGate
        let newer = Task { await m.refresh() }
        await expect("\(what): the second read is asked") { reads(p) == 3 }
        p.candidatesGate = again
        try await withheld("two reads open")

        switch order {
        case .bothAsked_firstReplies:
            try replyFirst()
            await older.value
            try await withheld("the first is in")
            try replySecond()
        case .bothAsked_secondReplies:
            try replySecond()
            await newer.value
            try await withheld("the second is shown")
            try replyFirst()
        case .askedWhileFirstIsWorded_firstWorded:
            builds.letGo()
            await older.value
            try await withheld("the first is dropped")
            try replySecond()
        case .askedWhileFirstIsWorded_secondShown:
            try replySecond()
            await newer.value
            try await withheld("the second is shown")
            builds.letGo()
        }
        await expect("\(what): one read is asked alone") { reads(p) == 4 }
        try await withheld("until it is shown")

        p.candidatesResult = .success(try golden_())
        again.open()
        await older.value
        await newer.value
        m.cancel()
        if m.selection.isEmpty { m.toggle(id) }
        XCTAssertTrue(m.canReview, what)
        XCTAssertEqual(reads(p), 4, "\(what): one more read, not a run of them")
    }

    /// A read that never answers ends by the client's timeout. It does not hold Review off after that.
    func testAReadThatTimesOutDoesNotHoldReviewOffForGood() async throws {
        let p = try FakePerformer()
        let m = await ticked(p)
        let hung = Gate()
        p.candidatesGate = hung
        let older = Task { await m.refresh() }
        await expect("the read is on its way") { reads(p) == 2 }
        p.candidatesGate = nil
        await m.refresh()
        XCTAssertFalse(m.canReview, "another read is still open")
        // The fake reads its reply after the gate, so the next one is set only once the follow-up is parked at its own.
        let again = Gate()
        p.candidatesGate = again
        p.candidatesResult = .failure(ClientError.timeout)
        hung.open()
        await expect("one more read is asked") { reads(p) == 4 }
        XCTAssertEqual(p.failedReads, 1, "the hung read did time out")
        XCTAssertFalse(m.canReview)
        p.candidatesResult = .success(try golden_())
        again.open()
        await older.value
        XCTAssertTrue(m.canReview)
        XCTAssertEqual(reads(p), 4)
    }

    func testAContradictionDuringTheDryRunStalesTheReviewItReturns() async throws {
        for (what, newer) in try contradictions() {
            let p = try FakePerformer()
            let m = await ticked(p)
            let gate = Gate()
            p.dryRunGate = gate
            let check = Task { await m.review() }
            await expect("the check is on its way") { dryRuns(p) == 1 }
            p.candidatesResult = .success(newer)
            await m.refresh()
            gate.open()
            await check.value
            XCTAssertTrue(try review(m).isStale, what)
            await m.confirm()
            XCTAssertEqual(removals(p), [], what)
        }
    }

    func testAFailedReadAfterAContradictionLeavesReviewOffAndAsksNoMore() async throws {
        let p = try FakePerformer()
        let m = await ticked(p)
        let first = Gate(), second = Gate()
        p.candidatesGate = first
        let older = Task { await m.refresh() }
        await expect("the older read is on its way") { reads(p) == 2 }
        p.candidatesGate = second
        let later = Task { await m.refresh() }
        await expect("the newer read is on its way") { reads(p) == 3 }
        p.candidatesResult = .success(try answer { _, _ in false })
        first.open()
        await older.value
        p.candidatesResult = .failure(ClientError.timeout)
        second.open()
        await later.value
        XCTAssertFalse(m.canReview)
        XCTAssertEqual(reads(p), 3)
        p.candidatesResult = .success(try golden_())
        await m.refresh()
        XCTAssertTrue(m.canReview)
    }

    /// A worktree that changed but may still go is offered again once its new facts are on screen.
    func testAChangedRowCanBeReviewedOnceItsNewFactsAreShown() async throws {
        let p = try FakePerformer()
        let m = await ticked(p)
        p.candidatesResult = .success(try answer { _, worktree in
            worktree["head"] = String(repeating: "b", count: 40)
            return true
        })
        await m.refresh()
        XCTAssertTrue(m.canReview)
    }

    /// The reviewed row is as before, but another may now be removed: the list is held while its rows are worded.
    func testTheRemoveButtonIsOffWhileTheListIsHeld() async throws {
        let p = try FakePerformer()
        let builds = CleanupPollTests.Builds()
        let m = model(p)
        m.presentationBuilder = builds.builder
        await m.refresh()
        m.toggle(id)
        await m.review()
        func removeIsOn() -> Bool? {
            CleanupSheet.spec(phase: m.phase, canConfirm: m.canConfirm)
                .buttons.first { $0.id == "confirm" }?.isEnabled
        }
        XCTAssertEqual(removeIsOn(), true)
        p.candidatesResult = .success(try golden("cleanup.candidates") { r in
            var list = r["candidates"] as! [[String: Any]]
            list[1]["selectable"] = true
            r["candidates"] = list
        })
        builds.hold(call: 2)
        let poll = Task { await m.refresh() }
        await expect("the rows are being worded") { builds.log.count == 2 }
        XCTAssertFalse(try review(m).isStale)
        XCTAssertEqual(removeIsOn(), false, "a press now would do nothing")
        await m.confirm()
        XCTAssertEqual(removals(p), [])
        builds.letGo()
        await poll.value
        XCTAssertEqual(removeIsOn(), true)
        await m.confirm()
        XCTAssertEqual(removals(p), ["remove wt_feat01 dry=false"])
    }

    // MARK: A closed screen

    func testAnIdleDaysChangeThatEndsAfterTheScreenClosedReadsNothing() async throws {
        for failure in [ClientError.timeout, nil] {
            for close in [CleanupModel.pause, CleanupModel.dispose] {
                let p = try FakePerformer()
                p.setIdleError = failure
                let gate = Gate()
                p.idleGate = gate
                let m = model(p)
                await m.refresh()
                let change = Task { await m.setIdleDays(30) }
                await expect("the change is on its way") { p.calls.contains("idle repo_a1b2c3 30") }
                close(m)()
                gate.open()
                await change.value
                XCTAssertEqual(reads(p), 1, String(describing: failure))
                XCTAssertFalse(m.listIsCurrent, String(describing: failure))
            }
        }
    }

    func testAnIdleDaysChangeStillReadsAfterTheScreenCameBack() async throws {
        let p = try FakePerformer()
        p.setIdleError = ClientError.timeout
        let gate = Gate()
        p.idleGate = gate
        let m = model(p)
        await m.refresh()
        let change = Task { await m.setIdleDays(30) }
        await expect("the change is on its way") { p.calls.contains("idle repo_a1b2c3 30") }
        m.pause()
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        m.observe(events, refreshNow: false)
        gate.open()
        await change.value
        XCTAssertEqual(reads(p), 2)
        XCTAssertTrue(m.listIsCurrent)
        m.stop()
        continuation.finish()
    }

    // MARK: Taking removed rows out

    func testConfirmedRowsLeaveWithoutTheOthersBeingWordedAgain() async throws {
        let list = try candidates(count: 40)
        let one = [removal("wt_3", status: "removed")]
        let p = try FakePerformer(
            candidates: .success(list), dryRun: .success(try removeResult(dryRun: true, removed: one)),
            real: .success(try removeResult(dryRun: false, removed: one)))
        let builds = CleanupPollTests.Builds()
        let m = model(p)
        m.presentationBuilder = builds.builder
        await m.refresh()
        m.toggle("wt_3")
        await m.review()
        await m.confirm()
        XCTAssertEqual(builds.log.count, 1, "no row is worded again")
        XCTAssertEqual(ids(m).count, 39)
        XCTAssertEqual(
            m.presentation,
            CleanupPresentation.make(list.without(["wt_3"]), selection: [], sort: m.sort, current: true),
            "the same as wording the shorter list from the start")
    }

    // MARK: Sending

    func testASecondPressAndAnOlderSheetsConfirmSendNothingMore() async throws {
        let p = try FakePerformer()
        let gate = Gate()
        p.realGate = gate
        let m = await reviewing(p)
        let older = try review(m)
        m.cancel()
        await m.review()
        let newer = try review(m)
        // In tasks, so that a broken check parks at the gate and fails the test instead of hanging it.
        let early = Task { await m.confirm(older) }
        for _ in 0..<100 { await Task.yield() }
        XCTAssertEqual(removals(p), [], "a press from a sheet that is gone confirms nothing")
        let first = Task { await m.confirm(newer) }
        await expect("the removal is sent") { !removals(p).isEmpty }
        let second = Task { await m.confirm(newer) }
        let third = Task { await m.confirm() }
        for _ in 0..<100 { await Task.yield() }
        XCTAssertEqual(removals(p).count, 1)
        gate.open()
        for press in [early, first, second, third] { await press.value }
        XCTAssertEqual(removals(p).count, 1)
    }

    func testEventsALostConnectionAndAClosedWindowNeverCancelOrResendARemoval() async throws {
        let p = try FakePerformer()
        let gate = Gate()
        p.realGate = gate
        let m = await reviewing(p)
        let removal = Task { await m.confirm() }
        await expect("the removal is sent") { removals(p).count == 1 }
        _ = m.hear(try repoEvent())
        _ = m.hear(try worktreeEvent(id))
        m.setConnected(false)
        m.pause()
        m.cancel()
        m.dispose()
        XCTAssertEqual(m.phase, .removing)
        gate.open()
        await removal.value
        guard case .finished(.done) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertNotNil(m.resultLists)
        XCTAssertEqual(removals(p).count, 1)
    }

    func testAnUnknownOutcomeUnticksWhatWasSentAndBlocksReviewUntilAFreshList() async throws {
        for error in [ClientError.connectionLost, .timeout, .decoding("CleanupRemoveResult")] {
            let p = try FakePerformer(
                candidates: .success(try candidates(count: 2)),
                dryRun: .success(try removeResult(
                    dryRun: true, removed: [removal("wt_0", status: "removed")],
                    skipped: [removal("wt_1", status: "skipped", reason: "busy")])),
                real: .failure(error))
            let m = model(p)
            var windowTold = 0
            m.didRemoveWorktrees = { windowTold += 1 }
            await m.refresh()
            m.toggle("wt_0")
            m.toggle("wt_1")
            await m.review()
            await m.confirm()
            XCTAssertEqual(removals(p), ["remove wt_0 dry=false"], "\(error)")
            XCTAssertEqual(m.selection, ["wt_1"], "what was sent is unticked: \(error)")
            XCTAssertFalse(m.listIsCurrent, "\(error)")
            XCTAssertNil(m.candidatesSnapshot, "\(error)")
            XCTAssertEqual(windowTold, 1, "what the window kept may name what is gone: \(error)")

            p.candidatesResult = .failure(ClientError.timeout)
            await m.dismissOutcome()
            XCTAssertFalse(m.canReview, "\(error)")
            await m.review()
            XCTAssertEqual(dryRuns(p), 1, "\(error)")
            p.candidatesResult = .success(try candidates(count: 2))
            await m.refresh()
            XCTAssertTrue(m.canReview, "\(error)")
        }
    }

    /// The removal may skip what the check listed. The tick goes with it, and the bar says so before any new list.
    func testARemovalThatSkipsEverythingLeavesTheBarWithNothingTicked() async throws {
        let p = try FakePerformer(real: .success(try removeResult(
            dryRun: false, skipped: [removal(id, status: "skipped", reason: "busy")])))
        let m = await reviewing(p)
        await m.confirm()
        XCTAssertEqual(removals(p), ["remove wt_feat01 dry=false"])
        XCTAssertEqual(m.selection, [])
        XCTAssertEqual(m.presentation.selectionText, "Nothing selected")
        XCTAssertFalse(m.presentation.canReview)
    }

    func testAListAskedForBeforeTheRemovalNeverBringsTheRowBack() async throws {
        let p = try FakePerformer()
        let m = await reviewing(p)
        let gate = Gate()
        p.candidatesGate = gate
        let old = Task { await m.refresh() }
        await expect("the old read is on its way") { reads(p) == 2 }
        await m.confirm()
        XCTAssertFalse(ids(m).contains(id), "the service confirmed it is gone")
        gate.open()
        await old.value
        XCTAssertFalse(ids(m).contains(id))
        XCTAssertFalse(m.listIsCurrent)
        XCTAssertNil(m.candidatesSnapshot)
    }

    func testAListAskedForWhileTheRemovalRunsIsDroppedToo() async throws {
        let p = try FakePerformer()
        let removalGate = Gate(), readGate = Gate()
        p.realGate = removalGate
        let m = await reviewing(p)
        let removal = Task { await m.confirm() }
        await expect("the removal is sent") { removals(p).count == 1 }
        p.candidatesGate = readGate
        let during = Task { await m.refresh() }
        await expect("the read is on its way") { reads(p) == 2 }
        removalGate.open()
        await removal.value
        readGate.open()
        await during.value
        XCTAssertFalse(ids(m).contains(id))
        XCTAssertFalse(m.listIsCurrent)
    }

    // MARK: Healthy use

    func testUnrelatedHintsAndOrdinaryReadsLeaveReviewAndConfirmWorking() async throws {
        let p = try FakePerformer()
        let m = await ticked(p)
        XCTAssertNil(m.hear(try repoEvent("repo_other")))
        XCTAssertNil(m.hear(try settingsEvent(repo: "repo_other")))
        XCTAssertNil(m.hear(try worktreeEvent(id, repo: "repo_other")))
        _ = m.hear(try worktreeEvent("wt_feat03"))
        XCTAssertTrue(m.canReview)
        let gate = Gate()
        p.candidatesGate = gate
        let read = Task { await m.refresh() }
        await expect("the read is on its way") { reads(p) == 2 }
        XCTAssertTrue(m.canReview, "an ordinary read on its way turns nothing off")
        gate.open()
        await read.value
        await m.review()
        _ = m.hear(try worktreeEvent("wt_feat03"))
        await m.refresh()
        XCTAssertFalse(try review(m).isStale)
        await m.confirm()
        XCTAssertEqual(removals(p), ["remove wt_feat01 dry=false"])
    }
}
