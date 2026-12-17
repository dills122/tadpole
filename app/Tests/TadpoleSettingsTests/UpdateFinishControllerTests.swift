import Foundation
import TadpoleTestSupport
import XCTest
@testable import TadpoleSettings

/// The automatic finish (#909, design sections 3 and 4): the launch policy, the bundle check before any change, progress,
/// every result, the retries and the person's choices. A scripted fake runs instead of the helper; a disposable home
/// holds the installed programs for the after-check. Nothing real is run or touched.
@MainActor
final class UpdateFinishControllerTests: XCTestCase {
    var dir: URL!
    var home: String { dir.appendingPathComponent("home").path }
    let bundle = URL(fileURLWithPath: "/Applications/Fake Tadpole.app")
    var helpers: [String: String] = [:]

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("tp-finishc-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        // After a good finish the installed programs and the record are the new helpers.
        helpers = try FinishFixture.install(home: home, version: "new")
    }

    override func tearDownWithError() throws { try FileManager.default.removeItem(at: dir) }

    // MARK: Fakes

    /// Answers each run with the next scripted reply, and records what it was asked.
    final class ScriptedRunner: FinishProgramRunning, @unchecked Sendable {
        struct Reply {
            var stdout: String
            var events: [String] = []
            var exit: Int32 = 0
        }
        private let lock = NSLock()
        private var replies: [Reply]  // Protected by `lock`.
        private var asked: [[String]] = []  // Protected by `lock`.
        /// Called on the main actor in the middle of each changing run, after its events were handed over.
        var during: (@MainActor @Sendable () async -> Void)?

        init(_ replies: [Reply]) { self.replies = replies }

        var calls: [[String]] { lock.withLock { asked } }

        func run(arguments: [String], onStderrLine: @escaping @Sendable (String) -> Void) async throws -> FinishRunOutput {
            let reply: Reply? = lock.withLock {
                asked.append(arguments)
                return replies.isEmpty ? nil : replies.removeFirst()
            }
            guard let reply else { throw FinishRunError.programMissing }
            for line in reply.events { onStderrLine(line) }
            if !arguments.contains("--dry-run"), let during { await during() }
            return FinishRunOutput(exitCode: reply.exit, stdout: reply.stdout, stderr: reply.events.joined(separator: "\n"))
        }
    }

    struct FixedVerifier: BundleVerifying {
        let answer: @Sendable () -> BundleCheck
        func check(bundle: URL) -> BundleCheck { answer() }
    }

    final class Sleeps: @unchecked Sendable {
        private let lock = NSLock()
        private var all: [Duration] = []  // Protected by `lock`.
        func add(_ d: Duration) { lock.withLock { all.append(d) } }
        var durations: [Duration] { lock.withLock { all } }
    }

    // MARK: Replies, in the CLI's shapes

    static func look(pending: Bool = true, direction: String? = "upgrade", held: Bool = false, interrupted: Bool = false,
                     from: String? = "1.2.3") -> ScriptedRunner.Reply {
        let dir = direction.map { "\"\($0)\"" } ?? "null"
        let fromText = from.map { "\"\($0)\"" } ?? "null"
        return .init(stdout: """
            {"dry_run":true,"outcome":"would_change","update":{"pending":\(pending),"from":\(fromText),"to":"1.3.0",\
            "direction":\(pending ? dir : "null"),"interrupted":\(interrupted),"held":\(held)}}
            """)
    }

    static func finish(_ result: String, kind: String? = nil, retry: String? = nil, restarted: Bool = false,
                       reason: String? = "Something happened.", events: [String] = []) -> ScriptedRunner.Reply {
        func q(_ s: String?) -> String { s.map { "\"\($0)\"" } ?? "null" }
        return .init(stdout: """
            {"outcome":"x","finish":{"result":"\(result)","needs_attention_kind":\(q(kind)),"retry_reason":\(q(retry)),\
            "service_restarted":\(restarted),"reason":\(q(result == "done" || result == "up_to_date" ? nil : reason)),\
            "from":"1.2.3","to":"1.3.0"}}
            """, events: events)
    }

    static let progress = [
        #"{"event":"plan","of":3,"ids":["upgrade-prep","binaries","upgrade-verify"]}"#,
        #"{"event":"step","n":1,"of":3,"id":"upgrade-prep","state":"started"}"#,
        #"{"event":"waiting","id":"upgrade-prep","for":"service_stop"}"#,
        #"{"event":"step","n":1,"of":3,"id":"upgrade-prep","state":"done"}"#,
        #"{"event":"step","n":2,"of":3,"id":"binaries","state":"started"}"#,
    ]

    func make(
        _ replies: [ScriptedRunner.Reply], check: BundleCheck? = nil, busy: @escaping @MainActor () -> Bool = { false },
        sleeps: Sleeps = Sleeps(), gate: Gate? = nil, copied: @escaping @MainActor (String) -> Void = { _ in },
        gits: [String] = ["/usr/bin/git", "/opt/homebrew/bin/git"]
    ) -> (UpdateFinishController, ScriptedRunner) {
        let runner = ScriptedRunner(replies)
        let answer = check ?? .verified(helpers: helpers)
        let controller = UpdateFinishController(
            bundle: bundle, home: home, runner: runner, verifier: FixedVerifier(answer: { answer }), appBusy: busy,
            sleeper: { sleeps.add($0); await gate?.pass() }, copy: copied, gitCandidates: { gits }, pinnedGit: { "/opt/old/git" })
        return (controller, runner)
    }

    func launched(_ controller: UpdateFinishController) async {
        controller.launch()
        await controller.settled()
    }

    var finishArgs: [String] { FinishCommand.finish(app: bundle.path) }

    // MARK: The launch policy

    func testNothingPendingRunsNothingButTheLook() async {
        let (c, runner) = make([Self.look(pending: false)])
        await launched(c)
        XCTAssertNil(c.phase)
        XCTAssertEqual(runner.calls, [FinishCommand.look(app: bundle.path)])
    }

    func testAnUpgradeFinishesByItselfWithNoClickAndEndsDone() async {
        let (c, runner) = make([Self.look(), Self.finish("done", events: Self.progress)])
        var seen: [UpdateFinishPhase?] = []
        var running: [Bool] = []
        runner.during = { @MainActor in
            // Wait (by yielding) until the last event has been applied, then look.
            for _ in 0..<1000 where c.phase != .finishing(step: 2, of: 3) { await Task.yield() }
            seen.append(c.phase)
            running.append(c.isRunning)
        }
        await launched(c)
        XCTAssertEqual(runner.calls, [FinishCommand.look(app: bundle.path), finishArgs])
        XCTAssertEqual(seen, [.finishing(step: 2, of: 3)], "S7 with the step that runs")
        XCTAssertEqual(running, [true], "WorkGuard sees it running")
        XCTAssertFalse(c.isRunning)
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
        c.perform(.dismissDone)
        XCTAssertNil(c.phase)
    }

    func testAnInterruptedUpgradeIsFinishedToo() async {
        let (c, runner) = make([Self.look(direction: "same_version", interrupted: true), Self.finish("done")])
        await launched(c)
        XCTAssertEqual(runner.calls.last, finishArgs)
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
    }

    func testAHeldInstallAndADowngradeAskAndRunNothing() async {
        let (held, heldRunner) = make([Self.look(held: true)])
        await launched(held)
        XCTAssertEqual(held.phase, .needsAttention(UpdateAttention(kind: .heldAfterRollback, old: "1.2.3")))
        XCTAssertEqual(heldRunner.calls.count, 1, "only the look")

        let (down, downRunner) = make([Self.look(direction: "downgrade", from: "1.4.0")])
        await launched(down)
        XCTAssertEqual(down.phase, .needsAttention(UpdateAttention(kind: .downgrade, installed: "1.4.0")))
        XCTAssertEqual(downRunner.calls.count, 1)
    }

    func testASameVersionDevelopmentBuildIsNotAnUpdate() async {
        let (c, runner) = make([Self.look(direction: "same_version")])
        await launched(c)
        XCTAssertNil(c.phase)
        XCTAssertEqual(runner.calls.count, 1)
    }

    func testABundleThatDoesNotCheckOutRunsNothingThatChanges() async {
        let (c, runner) = make([Self.look()], check: .failed(detail: "tadpoled: the signature does not check out"))
        await launched(c)
        XCTAssertEqual(c.phase, .needsAttention(UpdateAttention(
            kind: .bundleCheckFailed, reason: "tadpoled: the signature does not check out")))
        XCTAssertEqual(runner.calls, [], "no helper ran at all, not even the read-only look")
        XCTAssertFalse(c.terminalOnly)
    }

    /// Review of #912: the strict check hashes the whole bundle. It runs off the main actor, at launch and before a run,
    /// so the app keeps drawing meanwhile.
    func testTheBundleCheckNeverRunsOnTheMainThread() async {
        final class Threads: @unchecked Sendable {
            private let lock = NSLock()
            private var seen: [Bool] = []  // Protected by `lock`.
            func add(_ main: Bool) { lock.withLock { seen.append(main) } }
            var all: [Bool] { lock.withLock { seen } }
        }
        let threads = Threads()
        let helpers = self.helpers
        let runner = ScriptedRunner([Self.look(), Self.finish("done")])
        let c = UpdateFinishController(
            bundle: bundle, home: home, runner: runner,
            verifier: FixedVerifier(answer: { threads.add(Thread.isMainThread); return .verified(helpers: helpers) }),
            appBusy: { false }, sleeper: { _ in }, copy: { _ in })
        await launched(c)
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
        XCTAssertEqual(threads.all, [false, false], "the look's check and the finish's check, both off the main thread")
    }

    /// A verifier whose `hold`-th call (and later ones) waits until the test releases it, as a slow check would.
    final class SlowVerifier: BundleVerifying, @unchecked Sendable {
        private let lock = NSLock()
        private var count = 0  // Protected by `lock`.
        private let gate = DispatchSemaphore(value: 0)
        let hold: Int
        let answer: BundleCheck
        init(hold: Int, answer: BundleCheck) { self.hold = hold; self.answer = answer }
        var calls: Int { lock.withLock { count } }
        func release() { for _ in 0..<8 { gate.signal() } }
        func check(bundle: URL) -> BundleCheck {
            let n: Int = lock.withLock { count += 1; return count }
            if n >= hold { gate.wait() }
            return answer
        }
    }

    /// Review of #912: a choice made while the bundle check of a scheduled retry is under way starts no second run.
    func testAChoiceDuringTheCheckStartsNoSecondRun() async {
        let verifier = SlowVerifier(hold: 3, answer: .verified(helpers: helpers))
        let runner = ScriptedRunner([
            Self.look(), Self.finish("refused_retryable", retry: "another_setup_running"), Self.finish("done"), Self.finish("done"),
        ])
        let c = UpdateFinishController(
            bundle: bundle, home: home, runner: runner, verifier: verifier, appBusy: { false }, sleeper: { _ in }, copy: { _ in })
        c.launch()
        // The scheduled retry is inside its check (the third one).
        for _ in 0..<100_000 where verifier.calls < 3 { await Task.yield() }
        XCTAssertEqual(verifier.calls, 3)
        c.perform(.retryNow)
        c.perform(.tryAgain)
        verifier.release()
        await c.settled()
        XCTAssertEqual(runner.calls.filter { $0.contains("--upgrade-only") }.count, 2, "the first try and ONE retry")
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
        XCTAssertFalse(c.isRunning)
    }

    /// Review of #912 (Codex): Try again, then Go back while Try again's bundle check runs, launches exactly one helper,
    /// and the phase is S7 from the moment the run is reserved, so the old buttons are gone during the check.
    func testTryAgainThenGoBackDuringTheCheckLaunchesExactlyOneHelper() async {
        let failed = Self.finish("failed_after_replace", reason: "Broken.")
        // Checks 1 to 3 (look, first try, automatic retry) pass at once; the 4th (Try again's) is held.
        let verifier = SlowVerifier(hold: 4, answer: .verified(helpers: helpers))
        let runner = ScriptedRunner([Self.look(), failed, failed, Self.finish("done"),
                                     .init(stdout: #"{"outcome":"rolled_back","version":"1.2.3","held":true}"#)])
        let c = UpdateFinishController(
            bundle: bundle, home: home, runner: runner, verifier: verifier, appBusy: { false }, sleeper: { _ in }, copy: { _ in })
        c.launch()
        for _ in 0..<100_000 where c.phase != .failedStuck(reason: "Broken.", old: "1.2.3") { await Task.yield() }
        XCTAssertEqual(c.phase, .failedStuck(reason: "Broken.", old: "1.2.3"))
        let before = runner.calls.count
        c.perform(.tryAgain)
        for _ in 0..<100_000 where verifier.calls < 4 { await Task.yield() }
        XCTAssertEqual(c.phase, .finishing(step: 0, of: 0), "reserved: S7 shows during the check, the failure's buttons are gone")
        c.perform(.goBack)
        verifier.release()
        await c.settled()
        let launched = Array(runner.calls.dropFirst(before))
        XCTAssertEqual(launched, [finishArgs], "exactly one helper, the finish; no rollback")
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
        XCTAssertFalse(c.isRunning)
    }

    /// Review of #912: the app's own work that started during the check is waited for, not raced.
    func testWorkThatStartedDuringTheCheckIsWaitedFor() async {
        let verifier = SlowVerifier(hold: 2, answer: .verified(helpers: helpers))
        var busy = false
        let gate = Gate()
        let runner = ScriptedRunner([Self.look(), Self.finish("done")])
        let c = UpdateFinishController(
            bundle: bundle, home: home, runner: runner, verifier: verifier, appBusy: { busy },
            sleeper: { _ in await gate.pass() }, copy: { _ in })
        c.launch()
        for _ in 0..<100_000 where verifier.calls < 2 { await Task.yield() }
        busy = true  // a removal starts while the finish's check runs
        verifier.release()
        // Bounded: code that raced the work would run the finish instead of waiting (and never reach the gate).
        for _ in 0..<100_000 where c.phase != .waiting(.workInApp) && runner.calls.count < 2 { await Task.yield() }
        XCTAssertEqual(c.phase, .waiting(.workInApp))
        XCTAssertEqual(runner.calls.filter { $0.contains("--upgrade-only") }.count, 0, "nothing ran under the work")
        busy = false
        gate.open()
        await c.settled()
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
    }

    func testADeveloperBuildNeverFinishesByItself() async {
        let (c, runner) = make([Self.look()], check: .unsignedBuild)
        await launched(c)
        XCTAssertNil(c.phase)
        XCTAssertTrue(c.terminalOnly, "the Terminal guide stays its route")
        XCTAssertEqual(runner.calls, [], "an unchecked helper never runs by itself")
    }

    func testTheAppsOwnWorkIsWaitedForWithoutCountingATry() async {
        var busy = true
        let sleeps = Sleeps()
        let gate = Gate()
        let (c, runner) = make([Self.look(), Self.finish("done")], busy: { busy }, sleeps: sleeps, gate: gate)
        c.launch()
        await gate.reached()
        XCTAssertEqual(c.phase, .waiting(.workInApp))
        XCTAssertFalse(c.isRunning, "nothing runs while it waits")
        busy = false
        gate.open()
        await c.settled()
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
        XCTAssertEqual(runner.calls.filter { $0.contains("--upgrade-only") }.count, 1)
        XCTAssertEqual(sleeps.durations.first, UpdateFinishController.workInAppDelay)
    }

    // MARK: Results

    func testTheAfterCheckTurnsADoneThatDoesNotMatchIntoStuck() async throws {
        try Data("someone else".utf8).write(to: URL(fileURLWithPath: home + "/.tadpole/shimbin/git"))
        let (c, _) = make([Self.look(), Self.finish("done")])
        await launched(c)
        guard case .failedStuck(let reason, let old) = c.phase else { return XCTFail("\(String(describing: c.phase))") }
        XCTAssertTrue(reason.contains("~/.tadpole/shimbin/git"), reason)
        XCTAssertEqual(old, "1.2.3")
    }

    func testRetryableRefusalsRetryThreeTimesThenAsk() async {
        let sleeps = Sleeps()
        let refused = Self.finish("refused_retryable", retry: "worktree_being_created", reason: "A worktree is being created.")
        let (c, runner) = make([Self.look(), refused, refused, refused, refused], sleeps: sleeps)
        await launched(c)
        XCTAssertEqual(sleeps.durations, [.seconds(30), .seconds(60), .seconds(120)])
        XCTAssertEqual(runner.calls.filter { $0.contains("--upgrade-only") }.count, 4)
        XCTAssertEqual(c.phase, .needsAttention(UpdateAttention(kind: .repeatedFailure, reason: "A worktree is being created.")))
    }

    func testARetryableRefusalWaitsWithItsReasonAndThenFinishes() async {
        let gate = Gate()
        var phases: [UpdateFinishPhase?] = []
        let (c, _) = make(
            [Self.look(), Self.finish("refused_retryable", retry: "another_setup_running"), Self.finish("done")], gate: gate)
        c.launch()
        await gate.reached()
        phases.append(c.phase)
        gate.open()
        await c.settled()
        XCTAssertEqual(phases, [.waiting(.anotherSetup)])
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
        XCTAssertEqual(UpdateFinishContract.waitReason("worktree_being_created"), .worktreeBeingCreated)
        XCTAssertEqual(UpdateFinishContract.waitReason("service_did_not_stop"), .serviceStopping)
        XCTAssertEqual(UpdateFinishContract.waitReason("app_did_not_quit"), .other)
    }

    func testAFailureAfterReplacingIsRetriedOnceThenStuck() async {
        let failed = Self.finish("failed_after_replace", reason: "The new service does not answer.")
        let (c, runner) = make([Self.look(), failed, failed])
        await launched(c)
        XCTAssertEqual(runner.calls.filter { $0.contains("--upgrade-only") }.count, 2, "one automatic retry")
        XCTAssertEqual(c.phase, .failedStuck(reason: "The new service does not answer.", old: "1.2.3"))

        let (ok, okRunner) = make([Self.look(), failed, Self.finish("done")])
        await launched(ok)
        XCTAssertEqual(okRunner.calls.count, 3)
        XCTAssertEqual(ok.phase, .done(version: "1.3.0"))
    }

    func testAFailureBeforeReplacingSaysWhetherTheOldServiceRunsAgain() async {
        let (c, _) = make([Self.look(), Self.finish("failed_before_replace", restarted: true, reason: "No room.")])
        await launched(c)
        XCTAssertEqual(c.phase, .failedRolledBack(reason: "No room.", old: "1.2.3"))
        let (s, _) = make([Self.look(), Self.finish("failed_before_replace", restarted: false, reason: "No room.")])
        await launched(s)
        XCTAssertEqual(s.phase, .failedStuck(reason: "No room.", old: "1.2.3"))
    }

    func testEachDecisionKindBecomesItsPage() async {
        let cases: [(String, UpdateFinishPhase?)] = [
            ("changed_outside_tadpole", .needsAttention(UpdateAttention(kind: .changedOutsideTadpole, reason: "R."))),
            ("held_after_rollback", .needsAttention(UpdateAttention(kind: .heldAfterRollback, old: "1.2.3"))),
            ("downgrade", .needsAttention(UpdateAttention(kind: .downgrade, installed: "1.2.3"))),
            ("kept_version_blocks", .needsAttention(UpdateAttention(kind: .keptVersionBlocks, old: "1.2.3", reason: "R."))),
            ("pinned_git_missing", .needsAttention(UpdateAttention(
                kind: .pinnedGitMissing, missingGit: "/opt/old/git", gitChoices: ["/usr/bin/git", "/opt/homebrew/bin/git"],
                reason: "R."))),
            ("not_set_up", nil),
            ("other", .failedRolledBack(reason: "R.", old: "1.2.3")),
        ]
        for (kind, want) in cases {
            let (c, _) = make([Self.look(), Self.finish("refused_needs_decision", kind: kind, reason: "R.")])
            await launched(c)
            XCTAssertEqual(c.phase, want, kind)
        }
    }

    func testAnAnswerItCannotReadIsStuckNotDone() async {
        let (c, _) = make([Self.look(), .init(stdout: "garbage")])
        await launched(c)
        XCTAssertEqual(c.phase, .failedStuck(reason: UpdateFinishController.Words.noAnswer, old: "1.2.3"))
    }

    func testUpToDateAfterAPendingLookIsDone() async {
        let (c, _) = make([Self.look(), Self.finish("up_to_date")])
        await launched(c)
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
    }

    // MARK: The person's choices

    func testALookThatCannotBeReadSurfacesWithTheTerminalRouteAndCanRunAgain() async {
        for reply in [ScriptedRunner.Reply(stdout: "garbage"), nil] {
            let (c, runner) = make(reply.map { [$0] } ?? [])
            c.launch()
            for _ in 0..<10_000 where c.phase == nil { await Task.yield() }
            guard case .failedStuck(let reason, _) = c.phase else { return XCTFail("\(String(describing: c.phase))") }
            XCTAssertEqual(reason, UpdateFinishController.Words.lookFailed)
            XCTAssertTrue(TerminalFinishRoute.offered(c), "Finish Updating… (the Terminal guide) is offered")
            XCTAssertFalse(c.report.isEmpty, "Copy Report has something to copy")
            XCTAssertEqual(runner.calls.count, 1)
            // A later launch looks again: the controller forgets a finished task by itself (not only `settled()`).
            for _ in 0..<10_000 where c.activeTask != nil { await Task.yield() }
            XCTAssertNil(c.activeTask)
            c.launch()
            for _ in 0..<10_000 where runner.calls.count < 2 { await Task.yield() }
            XCTAssertEqual(runner.calls.count, 2)
            await c.settled()
        }
    }

    func testARollbackWhoseHoldWasNotSavedWarnsAndCanSaveItAgain() async throws {
        let failed = Self.finish("failed_after_replace", reason: "Broken.")
        let (c, _) = make([
            Self.look(), failed, failed,
            .init(stdout: #"{"outcome":"rolled_back","version":"1.2.3","state_restored":false,"held":false}"#),
        ])
        await launched(c)
        // The hold file cannot be written: a folder stands where it goes.
        let holdPath = home + "/.tadpole/update-hold.json"
        try FileManager.default.createDirectory(atPath: holdPath, withIntermediateDirectories: true)
        c.perform(.goBack)
        await c.settled()
        guard case .failedRolledBack(let reason, let old) = c.phase else { return XCTFail("\(String(describing: c.phase))") }
        XCTAssertEqual(old, "1.2.3")
        XCTAssertTrue(reason.contains("could not save that choice"), reason)
        XCTAssertNotEqual(c.phase, .needsAttention(UpdateAttention(kind: .heldAfterRollback, old: "1.2.3")), "never claims a hold it has not")
        // Try again saves the hold, while the folder is still in the way: it says so again.
        c.perform(.tryAgain)
        await c.settled()
        guard case .failedRolledBack = c.phase else { return XCTFail("\(String(describing: c.phase))") }
        // Once the path is free, Try again writes the hold in the command line's format and the page is the held one.
        try FileManager.default.removeItem(atPath: holdPath)
        c.perform(.tryAgain)
        await c.settled()
        XCTAssertEqual(c.phase, .needsAttention(UpdateAttention(kind: .heldAfterRollback, old: "1.2.3")))
        let hold = try JSONSerialization.jsonObject(with: Data(contentsOf: URL(fileURLWithPath: holdPath))) as? [String: Any]
        XCTAssertEqual(hold?["schema"] as? Int, 1)
        XCTAssertEqual(hold?["rolled_back_from"] as? String, "1.3.0")
        XCTAssertEqual(hold?["rolled_back_to"] as? String, "1.2.3")
        XCTAssertNotNil(hold?["at"] as? String)
    }

    func testGoBackRunsTheRollbackKeepingTheAppOpenAndThenHolds() async {
        let failed = Self.finish("failed_after_replace", reason: "Broken.")
        let (c, runner) = make([
            Self.look(), failed, failed,
            .init(stdout: #"{"outcome":"rolled_back","version":"1.2.3","state_restored":false,"held":true}"#),
        ])
        await launched(c)
        c.perform(.goBack)
        await c.settled()
        XCTAssertEqual(runner.calls.last, ["--json", "setup", "--rollback", "--keep-app", "--yes"])
        XCTAssertEqual(c.phase, .needsAttention(UpdateAttention(kind: .heldAfterRollback, old: "1.2.3")))
    }

    func testAGoBackThatIsRefusedSaysWhy() async {
        let (c, _) = make([
            Self.look(direction: "downgrade"),
            .init(stdout: #"{"outcome":"refused","reason":"There is no previous version to go back to."}"#),
        ])
        await launched(c)
        c.perform(.goBack)
        await c.settled()
        XCTAssertEqual(c.phase, .failedStuck(reason: "There is no previous version to go back to.", old: "1.2.3"))
    }

    func testUpdateNowReleasesTheHold() async {
        let (c, runner) = make([Self.look(held: true), Self.finish("done")])
        await launched(c)
        c.perform(.updateNow)
        await c.settled()
        XCTAssertEqual(runner.calls.last, FinishCommand.finish(app: bundle.path, releaseHold: true))
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
    }

    func testOnlyAnOfferedGitIsUsed() async {
        let (c, runner) = make([Self.look(), Self.finish("refused_needs_decision", kind: "pinned_git_missing"), Self.finish("done")])
        await launched(c)
        c.perform(.useGit("/tmp/evil/git"))
        await c.settled()
        XCTAssertEqual(runner.calls.count, 2, "a Git that was not offered is ignored")
        c.perform(.useGit("/opt/homebrew/bin/git"))
        await c.settled()
        XCTAssertEqual(runner.calls.last, FinishCommand.finish(app: bundle.path, git: "/opt/homebrew/bin/git"))
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
    }

    func testRetireTheOldCopyThenFinish() async {
        let (c, runner) = make([
            Self.look(), Self.finish("refused_needs_decision", kind: "kept_version_blocks"),
            .init(stdout: #"{"outcome":"retired","dry_run":false,"version":"0.1.0-alpha.1","retired_to":"/x"}"#),
            Self.finish("done"),
        ])
        await launched(c)
        c.perform(.retireOldCopy)
        await c.settled()
        XCTAssertEqual(Array(runner.calls.suffix(2)), [FinishCommand.retireOldCopy, finishArgs])
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
    }

    func testReplaceRunsAFullSetupThatAddsNoConsent() async {
        let (c, runner) = make([
            Self.look(), Self.finish("refused_needs_decision", kind: "changed_outside_tadpole"),
            .init(stdout: #"{"outcome":"done","update":{"pending":true,"from":"1.2.3","to":"1.3.0","direction":"upgrade","interrupted":false,"held":false}}"#),
        ])
        await launched(c)
        c.perform(.replacePrograms)
        await c.settled()
        XCTAssertEqual(runner.calls.last, FinishCommand.replace(app: bundle.path))
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
    }

    func testTryAgainAndRetryNowStartAFreshFinish() async {
        let sleeps = Sleeps()
        let (c, runner) = make(
            [Self.look(), Self.finish("failed_before_replace", restarted: true), Self.finish("done")], sleeps: sleeps)
        await launched(c)
        c.perform(.retryNow)
        await c.settled()
        XCTAssertEqual(runner.calls.count, 2, "Retry now only applies while waiting")
        c.perform(.tryAgain)
        await c.settled()
        XCTAssertEqual(runner.calls.last, finishArgs)
        XCTAssertEqual(c.phase, .done(version: "1.3.0"))
    }

    func testChoicesWhileRunningAreIgnoredAndCopyReportHidesTheHome() async {
        var copied: [String] = []
        let (c, runner) = make([Self.look(), Self.finish("failed_after_replace", reason: "At \(home)/.tadpole."),
                                Self.finish("failed_after_replace", reason: "At \(home)/.tadpole.")],
                               copied: { copied.append($0) })
        runner.during = { @MainActor in c.perform(.tryAgain) }
        await launched(c)
        XCTAssertEqual(runner.calls.count, 3, "the choice made while it ran started nothing")
        c.perform(.copyReport)
        XCTAssertEqual(copied.count, 1)
        XCTAssertTrue(copied[0].hasPrefix("tadpole --json setup --yes --keep-app --upgrade-only"), copied[0])
        XCTAssertFalse(copied[0].contains(home), "the home folder is shown as ~")
        XCTAssertTrue(copied[0].contains("~/.tadpole"))
    }
}

/// Where the Terminal line still shows (#909 decisions 2 and 5).
@MainActor
final class TerminalFinishRouteTests: XCTestCase {
    func testTheTerminalLineShowsOnlyWhereTheFinishCannotRunOrNeedsThePerson() {
        let scripted = ScriptedUpdateFinishing()
        XCTAssertFalse(TerminalFinishRoute.onlyRoute(scripted))
        for (phase, offered) in [
            (nil, false),
            (.finishing(step: 1, of: 3), false),
            (.waiting(.anotherSetup), false),
            (.done(version: "5"), false),
            (.needsAttention(UpdateAttention(kind: .downgrade)), true),
            (.failedRolledBack(reason: "R", old: nil), true),
            (.failedStuck(reason: "R", old: nil), true),
        ] as [(UpdateFinishPhase?, Bool)] {
            scripted.phase = phase
            XCTAssertEqual(TerminalFinishRoute.offered(scripted), offered, String(describing: phase))
        }
    }

    func testADeveloperBuildKeepsTheTerminalAsItsOnlyRoute() async {
        let runner = UpdateFinishControllerTests.ScriptedRunner([UpdateFinishControllerTests.look()])
        let c = UpdateFinishController(
            bundle: URL(fileURLWithPath: "/A.app"), home: "/nonexistent", runner: runner,
            verifier: UpdateFinishControllerTests.FixedVerifier(answer: { .unsignedBuild }), appBusy: { false },
            sleeper: { _ in }, copy: { _ in })
        XCTAssertFalse(TerminalFinishRoute.onlyRoute(c))
        c.launch()
        await c.settled()
        XCTAssertTrue(TerminalFinishRoute.onlyRoute(c))
        XCTAssertTrue(TerminalFinishRoute.offered(c))
    }
}
