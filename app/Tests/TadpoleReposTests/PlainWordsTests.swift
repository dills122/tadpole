import XCTest
import TadpoleClient
@testable import TadpoleRepos

/// The words of the worktree and cleanup tables (owner feedback 2026-12-08, issue #330): folder, size,
/// last active, in plain language, with an honest "unknown" and a reason on hover instead of jargon.
final class PlainWordsTests: XCTestCase {
    let now = Date(timeIntervalSince1970: 1_800_000_000)

    func ago(_ seconds: Double) -> String { PlainWords.relativeAge(from: now.addingTimeInterval(-seconds), now: now) }

    func testFolderNameIsTheLastPathComponent() {
        XCTAssertEqual(PlainWords.folderName("/Users/a/code/feature-login"), "feature-login")
        XCTAssertEqual(PlainWords.folderName("/Users/a/code/feature-login/"), "feature-login")
        XCTAssertEqual(PlainWords.folderName("/"), "/")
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
