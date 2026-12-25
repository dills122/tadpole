import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleCore

/// The words of the worktree and cleanup tables (owner feedback 2026-12-08, issue #330): folder, size,
/// last active, in plain language, with an honest "unknown" and a reason on hover instead of jargon.
final class PlainWordsTests: XCTestCase {
    let now = Date(timeIntervalSince1970: 1_800_000_000)

    func ago(_ seconds: Double) -> String { PlainWords.relativeAge(from: now.addingTimeInterval(-seconds), now: now) }

    /// Audit P4: the Cleanup and Worktrees screens had one copy each of these labels. One copy now; the words must not drift.
    func testEveryCleanupReasonKeepsItsLabel() {
        let expected: [(CleanupReason, String)] = [
            (.recentlyActive, "recently active"), (.idleBeyondThreshold, "idle beyond threshold"),
            (.integrationConfirmed, "integration confirmed"), (.integrationUnconfirmed, "integration not confirmed"),
            (.integrationUnknown, "integration unknown"), (.localData, "local data"), (.commitsAtRisk, "commits at risk"),
            (.activityUnknown, "activity unknown"), (.busy, "busy"), (.unavailable, "unavailable"),
            (.newBranchAtOldCommit, "new branch at an old commit"), (.protected, "protected"),
        ]
        for (reason, text) in expected { XCTAssertEqual(PlainWords.cleanupReason(reason), text) }
        XCTAssertEqual(
            PlainWords.cleanupReason(.integrationUnconfirmed, mergeTarget: "origin/main"),
            "integration not confirmed against origin/main")
        XCTAssertEqual(PlainWords.cleanupReason(.busy, mergeTarget: "origin/main"), "busy", "only the integration label names a target")
    }

    func testFolderNameIsTheLastPathComponent() {
        XCTAssertEqual(PlainWords.folderName("/Users/a/code/feature-login"), "feature-login")
        XCTAssertEqual(PlainWords.folderName("/Users/a/code/feature-login/"), "feature-login")
        XCTAssertEqual(PlainWords.folderName("/"), "/")
    }

    func testCleanupEvidenceDistinguishesRecordedUseFromAnUnknownIdleCheck() throws {
        for (days, note) in [(0, "Can't tell if it is in use"), (nil, "Can't tell when it was last used")] as [(Int?, String)] {
            let list: CandidatesResult = try golden("cleanup.candidates") { result in
                var candidates = result["candidates"] as! [[String: Any]]
                var w = candidates[0]["worktree"] as! [String: Any]
                w["activity"] = [
                    "state": "unknown", "last_observed": NSNull(), "inactive_days": days as Any? ?? NSNull(),
                ] as [String: Any]
                w["cleanup"] = ["group": "needs_review", "reasons": ["activity_unknown", "idle_beyond_threshold"]] as [String: Any]
                candidates[0]["worktree"] = w
                result["candidates"] = candidates
            }
            let tree = try XCTUnwrap(list.candidates.first?.worktree)
            XCTAssertEqual(CleanupWords.blockedReason(tree), note)
            XCTAssertEqual(CleanupWords.reasonsText(tree), "activity unknown")
            XCTAssertFalse(CleanupWords.why(tree).contains("idle"))
        }
    }

    func testRelativeAgeInPlainUnits() {
        XCTAssertEqual(ago(10), "Just now")
        XCTAssertEqual(ago(60 * 5), "5 minutes ago")
        XCTAssertEqual(ago(60 * 60), "1 hour ago")
        XCTAssertEqual(ago(3600 * 5), "5 hours ago")
        XCTAssertEqual(ago(86_400), "Yesterday")
        XCTAssertEqual(ago(86_400 * 3), "3 days ago")
        XCTAssertEqual(ago(86_400 * 45), "45 days ago")
        XCTAssertEqual(ago(86_400 * 90), "3 months ago")
        XCTAssertEqual(ago(86_400 * 400), "1 year ago")
        XCTAssertEqual(ago(86_400 * 800), "2 years ago")
        XCTAssertEqual(PlainWords.relativeAge(from: now.addingTimeInterval(60), now: now), "Just now", "a clock a little ahead is not the future")
    }

    func activity(_ state: String, observed: String? = nil, days: Int? = nil) throws -> Activity {
        let json: [String: Any] = ["state": state, "last_observed": observed as Any? ?? NSNull(), "inactive_days": days as Any? ?? NSNull()]
        return try TadpoleCoding.makeDecoder().decode(Activity.self, from: JSONSerialization.data(withJSONObject: json))
    }

    func testLastActiveIsRelativeWithTheDateOnHover() throws {
        let observed = ISO8601DateFormatter().string(from: now.addingTimeInterval(-86_400 * 21))
        let w = PlainWords.lastActive(try activity("idle", observed: observed, days: 21), now: now)
        XCTAssertEqual(w.text, "21 days ago")
        XCTAssertTrue(w.help.hasPrefix("Last seen in use "), w.help)
        XCTAssertTrue(w.help.hasSuffix(" UTC."), w.help)
        XCTAssertNotNil(w.date)
    }

    func testActiveNowAndDaysWithoutADate() throws {
        XCTAssertEqual(PlainWords.lastActive(try activity("active"), now: now).text, "Active now")
        let counted = PlainWords.lastActive(try activity("idle", days: 12), now: now)
        XCTAssertEqual(counted.text, "12 days ago")
        XCTAssertNil(counted.date)
    }

    // Issue #740: the service says `active` both for a worktree in use now (no `inactive_days`) and for one last used
    // within the inactivity period (`inactive_days` is its age). The second shows its age, never "Active now".
    func testActiveWithinTheThresholdShowsTheRealAgeNotActiveNow() throws {
        let observed = ISO8601DateFormatter().string(from: now.addingTimeInterval(-86_400 * 10))
        let recent = PlainWords.lastActive(try activity("active", observed: observed, days: 10), now: now)
        XCTAssertEqual(recent.text, "10 days ago")
        XCTAssertTrue(recent.help.hasPrefix("Last seen in use "), recent.help)
        XCTAssertNotNil(recent.date)
        // With no date the service's own count is the age.
        XCTAssertEqual(PlainWords.lastActive(try activity("active", days: 10), now: now).text, "10 days ago")
        XCTAssertEqual(PlainWords.lastActive(try activity("active", days: 0), now: now).text, "Today")
        // A list that may be old does not change an age: it is not a present-tense claim.
        XCTAssertEqual(PlainWords.lastActive(try activity("active", days: 10), now: now, current: false).text, "10 days ago")
        // In use now (no count) is still the present-tense claim.
        XCTAssertEqual(PlainWords.lastActive(try activity("active"), now: now).text, "Active now")
    }

    // Issue #526 F7: "Active now" is a present-tense claim. From a list that may be out of date it is
    // worded as what Tadpole saw when it last looked (checklist 4.3).
    func testActiveFromAListThatMayBeOldSaysAtLastLookNotNow() throws {
        let old = PlainWords.lastActive(try activity("active"), now: now, current: false)
        XCTAssertEqual(old.text, "Active at last look")
        XCTAssertEqual(old.help, "Tadpole saw activity in this worktree when it last looked. This list may be out of date.")
        XCTAssertEqual(PlainWords.lastActive(try activity("active"), now: now, current: true).text, "Active now")
        let idle = PlainWords.lastActive(try activity("idle", days: 12), now: now, current: false)
        XCTAssertEqual(idle.text, "12 days ago", "only the present-tense claim changes")
    }

    // Issue #526 F7: the age is worked out from the time it is drawn at, so a ticking view moves it on.
    func testTheAgeMovesOnWithTheTimeItIsDrawnAt() throws {
        let observed = ISO8601DateFormatter().string(from: now)
        let a = try activity("idle", observed: observed)
        XCTAssertEqual(PlainWords.lastActive(a, now: now).text, "Just now")
        XCTAssertEqual(PlainWords.lastActive(a, now: now.addingTimeInterval(3 * 3600)).text, "3 hours ago")
    }

    func testUnknownSaysWhyOnHoverAndNeverGuesses() throws {
        let u = PlainWords.lastActive(try activity("unknown"), now: now)
        XCTAssertEqual(u.text, "Unknown")
        XCTAssertEqual(u.help, "Tadpole could not tell when this worktree was last used.")
        XCTAssertNil(u.date)
    }

    func space(priv: Int = 0, shared: Int = 0, reclaim: Int = 0, files: Int = 0) throws -> WorktreeSpace {
        let json: [String: Any] = ["shared_bytes": shared, "private_bytes": priv, "estimated_reclaimable_bytes": reclaim,
                                   "unmeasurable": ["files": files, "allocated_upper_bound_bytes": 0]]
        return try TadpoleCoding.makeDecoder().decode(WorktreeSpace.self, from: JSONSerialization.data(withJSONObject: json))
    }

    func testSizeIsThePlainOwnSpaceWhenMeasured() throws {
        let s = PlainWords.size(try space(priv: 1_200_000_000, shared: 40_000_000, reclaim: 1_100_000_000), measuring: false)
        XCTAssertEqual(s.text, "1.2 GB")
        XCTAssertEqual(s.bytes, 1_200_000_000)
        XCTAssertTrue(s.help.contains("only this worktree"), s.help)
    }

    /// #744 D21: a size with files left out says so, on hover, and is silent when every file was measured.
    func testAMeasuredSizeSaysWhenSomeFilesCouldNotBeMeasured() throws {
        let partial = PlainWords.size(try space(priv: 8_200, files: 3), measuring: false)
        XCTAssertEqual(partial.text, "8.2 KB")
        XCTAssertEqual(partial.bytes, 8_200)
        XCTAssertTrue(partial.help.hasPrefix(PlainWords.measuredHelp), partial.help)
        XCTAssertTrue(partial.help.hasSuffix("3 files could not be measured and are not counted, so the real size may be larger."))
        XCTAssertTrue(PlainWords.size(try space(priv: 8_200, files: 1), measuring: false).help.contains("1 file could not be measured and is not counted"))
        XCTAssertEqual(PlainWords.size(try space(priv: 8_200), measuring: false).help, PlainWords.measuredHelp)
    }

    /// #744 D15: "Yesterday" is the calendar day before today, not "between 24 and 48 hours".
    func testYesterdayIsTheCalendarDayBeforeToday() throws {
        var utc = Calendar(identifier: .gregorian)
        utc.timeZone = try XCTUnwrap(TimeZone(identifier: "UTC"))
        let noonDec10 = try XCTUnwrap(PlainWords.date("2026-12-10T12:00:00Z"))
        func age(_ from: Date, _ now: String) throws -> String {
            PlainWords.relativeAge(from: from, now: try XCTUnwrap(PlainWords.date(now)), calendar: utc)
        }
        XCTAssertEqual(try age(noonDec10, "2026-12-12T11:00:00Z"), "2 days ago", "Dec 10 12:00 to Dec 12 11:00")
        XCTAssertEqual(try age(noonDec10, "2026-12-11T13:00:00Z"), "Yesterday")
        XCTAssertEqual(try age(noonDec10, "2026-12-11T23:00:00Z"), "Yesterday")
        XCTAssertEqual(try age(noonDec10, "2026-12-12T12:00:00Z"), "2 days ago")
        XCTAssertEqual(try age(noonDec10, "2026-12-13T11:00:00Z"), "2 days ago", "just under 3 days of elapsed time")
    }

    func testAgeDoesNotGoBackwardsWhenLeavingTheYesterdayWindow() throws {
        var utc = Calendar(identifier: .gregorian)
        utc.timeZone = try XCTUnwrap(TimeZone(identifier: "UTC"))
        let start = try XCTUnwrap(PlainWords.date("2026-12-10T23:45:00Z"))
        for end in ["2026-12-13T00:15:00Z", "2026-12-13T00:45:00Z"] {
            let now = try XCTUnwrap(PlainWords.date(end))
            XCTAssertEqual(PlainWords.relativeAge(from: start, now: now, calendar: utc), "2 days ago")
        }
    }

    func testYesterdayAcrossShortAndLongDays() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try XCTUnwrap(TimeZone(identifier: "America/Toronto"))
        func age(_ start: String, _ end: String) throws -> String {
            PlainWords.relativeAge(from: try XCTUnwrap(PlainWords.date(start)),
                                   now: try XCTUnwrap(PlainWords.date(end)), calendar: calendar)
        }
        // Noon to noon across the spring jump takes 23 hours.
        XCTAssertEqual(try age("2026-03-07T17:00:00Z", "2026-03-08T16:00:00Z"), "Yesterday")
        // The same November day can include both 00:15 EDT and 23:15 EST.
        XCTAssertEqual(try age("2026-11-01T04:15:00Z", "2026-11-02T04:15:00Z"), "24 hours ago")
        XCTAssertEqual(try age("2026-11-01T04:15:00Z", "2026-11-03T04:15:00Z"), "Yesterday")
    }

    func testSizeIsMeasuringOnlyWhileTheAppIsStillWaiting() throws {
        let waiting = PlainWords.size(try space(), measuring: true)
        XCTAssertEqual(waiting.text, "Measuring…")
        XCTAssertNil(waiting.bytes)
        let gaveUp = PlainWords.size(try space(), measuring: false)
        XCTAssertEqual(gaveUp.text, "Unknown", "never 'not measured' as a final state")
        XCTAssertEqual(gaveUp.help, "The Tadpole service has not measured this worktree's size.")
        XCTAssertFalse(gaveUp.text.contains("0 B"))
    }

    func testFilesThatCouldNotBeMeasuredGiveAnUnknownWithTheCount() throws {
        let s = PlainWords.size(try space(files: 3), measuring: true)
        XCTAssertEqual(s.text, "Unknown", "the service looked and could not tell, so there is nothing to wait for")
        XCTAssertEqual(s.help, "3 files could not be measured.")
        XCTAssertEqual(PlainWords.size(try space(files: 1), measuring: false).help, "1 file could not be measured.")
    }

    func testAnUnmeasuredRowIsOneWhoseThreeNumbersAreZero() throws {
        XCTAssertTrue(PlainWords.isUnmeasured(try space()))
        XCTAssertFalse(PlainWords.isUnmeasured(try space(priv: 1)))
    }
}

/// A sleeper the test wakes by hand. Records each requested wait.
@MainActor
final class ManualSleeper {
    private(set) var durations: [Duration] = []
    private var parked: [CheckedContinuation<Void, Never>] = []

    func sleep(_ d: Duration) async {
        durations.append(d)
        await withCheckedContinuation { parked.append($0) }
    }

    /// Lets every parked wait end.
    func wakeAll() {
        let all = parked
        parked = []
        all.forEach { $0.resume() }
    }

    /// Yields (never sleeps) until `n` waits have been asked for.
    func waitForSleeps(_ n: Int) async {
        for _ in 0..<10_000 where durations.count < n { await Task.yield() }
    }
}

@MainActor
final class MinuteClockTests: XCTestCase {
    // Issue #526 F7: the screens' "now" moves on once a minute while the model runs, and stops with it.
    func testTheClockMovesOnEachMinuteAndStopsWhenAsked() async {
        var t = Date(timeIntervalSince1970: 1_000_000)
        let sleeper = ManualSleeper()
        let clock = MinuteClock(now: { t }, sleeper: { await sleeper.sleep($0) })
        XCTAssertEqual(clock.now, t)
        clock.start()
        clock.start()  // a second start does not add a second loop
        await sleeper.waitForSleeps(1)
        XCTAssertEqual(sleeper.durations, [.seconds(60)])
        t = t.addingTimeInterval(60)
        sleeper.wakeAll()
        await sleeper.waitForSleeps(2)
        XCTAssertEqual(clock.now, t, "moved on after a minute")
        XCTAssertEqual(sleeper.durations, [.seconds(60), .seconds(60)], "one loop only")
        clock.stop()
        XCTAssertFalse(clock.isRunning)
        let stoppedAt = clock.now
        t = t.addingTimeInterval(60)
        sleeper.wakeAll()
        for _ in 0..<100 { await Task.yield() }
        XCTAssertEqual(clock.now, stoppedAt, "a stopped clock does not move")
    }
}
