import Foundation
import Observation
import TadpoleCore

/// The automatic finish after an update's relaunch (#909, owner decisions 2026-12-17; design sections 3 and 4). At launch
/// it looks (read-only), and when the programs in `~/.tadpole` are older than this app's it finishes the update by itself:
/// it checks the bundle, runs the bundle's own `tadpole setup --upgrade-only`, follows its progress and reads its result.
/// It asks a person only when a decision is needed (S10), and never runs again by itself after a failure it cannot retry.
///
/// Installing the update is the consent (decision 1). The finish never touches a shell file, a login item or a repository:
/// `--upgrade-only` refuses to (finish-updating.md section 13.2).
@MainActor
@Observable
public final class UpdateFinishController: UpdateFinishing {
    /// S7 to S12, or nil when there is nothing to finish or show.
    public private(set) var phase: UpdateFinishPhase?
    /// True while a helper run changes things. `WorkGuard` counts it: no quit, no relaunch, no Start service meanwhile.
    public private(set) var isRunning = false
    /// A developer build signed ad hoc: it never finishes by itself, and the Terminal guide stays its route.
    public private(set) var terminalOnly = false
    /// What the last run printed, for Copy Report. Paths under the home folder are shown as `~`.
    public private(set) var report = ""

    /// What the finish runs. Each is one helper run; the interpretation of its answer differs.
    enum Job: Equatable {
        case finish(releaseHold: Bool = false, git: String? = nil)
        case replace
        case retire
        case goBack
    }

    /// How long a refused, retryable finish waits before each automatic try (at most three, then S10).
    static let retryDelays: [Duration] = [.seconds(30), .seconds(60), .seconds(120)]
    /// How often a finish that waits for the app's own work looks again. Not counted as a try.
    static let workInAppDelay: Duration = .seconds(30)

    @ObservationIgnored private let bundle: URL
    @ObservationIgnored private let home: String
    @ObservationIgnored private let runner: any FinishProgramRunning
    @ObservationIgnored private let verifier: any BundleVerifying
    @ObservationIgnored private let appBusy: @MainActor () -> Bool
    @ObservationIgnored private let sleeper: @Sendable (Duration) async -> Void
    @ObservationIgnored private let copy: @MainActor (String) -> Void
    @ObservationIgnored private let gitCandidates: @Sendable () -> [String]
    @ObservationIgnored private let pinnedGit: @Sendable () -> String?

    /// True while the bundle check before a look or a run is under way: one at a time, and no choice starts another.
    @ObservationIgnored private var checking = false
    /// Which run owns the run state: a continuation of an older one (cancelled or superseded) changes nothing.
    @ObservationIgnored private var generation = 0
    @ObservationIgnored private var retriesUsed = 0
    @ObservationIgnored private var retriedAfterReplace = false
    @ObservationIgnored private var lookSawPending = false
    @ObservationIgnored private var lastFrom: String?
    /// The version this app's helper installs (`update.to`, `finish.to`): the version a rollback leaves.
    @ObservationIgnored private var lastTo: String?
    /// A rollback that went through but whose hold could not be written: Try again writes it (section 13.5).
    @ObservationIgnored private var unsavedHold: (from: String, to: String)?
    @ObservationIgnored private var lastJob: Job = .finish()
    /// The Gits the pinned-Git page offered; `useGit` takes only one of these.
    @ObservationIgnored private var offeredGits: [String] = []
    /// The run in progress, or the wait before an automatic retry.
    @ObservationIgnored private(set) var activeTask: Task<Void, Never>?

    public init(
        bundle: URL, home: String, runner: any FinishProgramRunning, verifier: any BundleVerifying,
        appBusy: @escaping @MainActor () -> Bool,
        sleeper: @escaping @Sendable (Duration) async -> Void = { try? await Task.sleep(for: $0) },
        copy: @escaping @MainActor (String) -> Void,
        gitCandidates: (@Sendable () -> [String])? = nil,
        pinnedGit: (@Sendable () -> String?)? = nil
    ) {
        self.bundle = bundle
        self.home = home
        self.runner = runner
        self.verifier = verifier
        self.appBusy = appBusy
        self.sleeper = sleeper
        self.copy = copy
        self.gitCandidates = gitCandidates ?? { GitChoices.found(fileManager: .default) }
        self.pinnedGit = pinnedGit ?? { GitChoices.pinned(home: home) }
    }

    // MARK: Launch

    /// The look at launch, then the finish when it applies. Does nothing while a run or a wait is under way; a finished
    /// one does not block it.
    public func launch() {
        guard activeTask == nil, !isRunning else { return }
        start { await self.look() }
    }

    /// Waits until nothing runs and nothing is scheduled. For tests (their sleeper returns at once).
    func settled() async {
        while let task = activeTask {
            await task.value
            if activeTask == task { activeTask = nil }
        }
    }

    private func start(_ work: @escaping @MainActor () async -> Void) {
        activeTask?.cancel()
        track(Task { @MainActor in await work() })
    }

    /// Keeps `task` as the active one, and forgets it when it ends unless another took its place meanwhile.
    private func track(_ task: Task<Void, Never>) {
        activeTask = task
        Task { @MainActor [weak self] in
            await task.value
            if let self, self.activeTask == task { self.activeTask = nil }
        }
    }

    /// The read-only look. The bundle is checked first: no helper that has not passed the check ever runs, not even
    /// this one (review of #912). A look that cannot be read is shown (S12, with Copy Report and the Terminal route),
    /// never swallowed.
    private func look() async {
        guard !checking, !isRunning else { return }
        checking = true
        let checked = await checkBundle()
        checking = false
        // A look that was replaced while it checked stops here.
        guard !Task.isCancelled else { return }
        switch checked {
        case .unsignedBuild:
            terminalOnly = true
            phase = nil
            return
        case .failed(let detail):
            report = "The app's own bundle did not check out: \(detail)"
            phase = .needsAttention(UpdateAttention(kind: .bundleCheckFailed, reason: detail))
            return
        case .verified:
            break
        }
        let arguments = FinishCommand.look(app: bundle.path)
        let out: FinishRunOutput
        do {
            out = try await runner.run(arguments: arguments, onStderrLine: { _ in })
        } catch {
            report = "tadpole \(arguments.joined(separator: " "))\ncould not be started: \(error)"
            phase = .failedStuck(reason: Words.lookFailed, old: nil)
            return
        }
        guard let update = SetupReplyDocument.parse(out.stdout)?.update else {
            report = Self.report(arguments: arguments, output: out, home: home)
            phase = .failedStuck(reason: Words.lookFailed, old: nil)
            return
        }
        await decide(update)
    }

    /// The launch policy (design section 3.1, step 4): finish by itself only for an upgrade (or an interrupted one) that
    /// the person did not hold back by going back a version.
    func decide(_ update: UpdateCheck) async {
        lastFrom = update.from
        lastTo = update.to
        guard update.pending else {
            phase = nil
            return
        }
        lookSawPending = true
        if update.held || unsavedHold != nil {
            phase = .needsAttention(UpdateAttention(kind: .heldAfterRollback, old: update.from))
            return
        }
        if update.direction == "downgrade", !update.interrupted {
            phase = .needsAttention(UpdateAttention(kind: .downgrade, installed: update.from))
            return
        }
        // `same_version` (a development build with other bytes) is not an update to finish.
        guard update.direction == "upgrade" || update.interrupted else {
            phase = nil
            return
        }
        await run(.finish())
    }

    // MARK: The person's choices

    public func perform(_ action: UpdateFinishAction) {
        switch action {
        case .copyReport:
            copy(report)
            return
        case .dismissDone:
            if case .done = phase { phase = nil }
            return
        default:
            break
        }
        // Nothing new while a run, or the bundle check before one, is under way (review of #912).
        guard !isRunning, !checking else { return }
        // A choice is a fresh start: the automatic tries count again from zero.
        retriesUsed = 0
        retriedAfterReplace = false
        switch action {
        case .retryNow:
            guard case .waiting = phase else { return }
            let job = lastJob
            start { await self.run(job) }
        case .tryAgain:
            if let hold = unsavedHold {
                saveHold(hold)
                return
            }
            start { await self.run(.finish()) }
        case .replacePrograms:
            start { await self.run(.replace) }
        case .useGit(let path):
            guard offeredGits.contains(path) else { return }
            start { await self.run(.finish(git: path)) }
        case .retireOldCopy:
            start { await self.run(.retire) }
        case .updateNow:
            start { await self.run(.finish(releaseHold: true)) }
        case .goBack:
            start { await self.run(.goBack) }
        case .copyReport, .dismissDone:
            break
        }
    }

    // MARK: Running

    /// One helper run that changes things: the app's own work first, then the bundle check, then the run.
    func run(_ job: Job) async {
        lastJob = job
        if appBusy() {
            phase = .waiting(.workInApp)
            schedule(after: Self.workInAppDelay, job)
            return
        }
        guard !checking, !isRunning else { return }
        let helpers: [String: String]
        // Reserve the run before the check suspends: S7 shows (the previous state's buttons go away) and `perform`
        // refuses another choice until this run has ended (review of #912).
        generation += 1
        let mine = generation
        checking = true
        phase = .finishing(step: 0, of: 0)
        let checked = await checkBundle()
        // Only the run that owns the state goes on: a superseded continuation changes nothing, and a cancelled one gives
        // the state back (never leaves `checking` set).
        guard mine == generation, !Task.isCancelled else {
            if mine == generation {
                checking = false
                phase = nil
            }
            return
        }
        checking = false
        // The app's own work that started during the check is waited for, not raced. `isRunning` is still false here, so
        // `appBusy` does not count this finish.
        if appBusy() {
            phase = .waiting(.workInApp)
            schedule(after: Self.workInAppDelay, job)
            return
        }
        switch checked {
        case .unsignedBuild:
            terminalOnly = true
            phase = nil
            return
        case .failed(let detail):
            report = "The app's own bundle did not check out: \(detail)"
            phase = .needsAttention(UpdateAttention(kind: .bundleCheckFailed, reason: detail))
            return
        case .verified(let hashes):
            helpers = hashes
        }

        phase = .finishing(step: 0, of: 0)
        isRunning = true
        let arguments = Self.arguments(job, app: bundle.path)
        // Events arrive on a reading thread; one consumer on the main actor applies them in order, and is drained
        // before the result is read, so a late event never paints over the result.
        let (lines, sink) = AsyncStream<String>.makeStream()
        let consumer = Task { @MainActor [weak self] in
            for await line in lines { self?.apply(line) }
        }
        let output: FinishRunOutput?
        do {
            output = try await runner.run(arguments: arguments, onStderrLine: { sink.yield($0) })
        } catch {
            output = nil
        }
        sink.finish()
        await consumer.value
        // Only the owning run clears the busy flag.
        guard mine == generation else { return }
        isRunning = false

        guard let output else {
            report = "The helper inside the app could not be started."
            phase = .needsAttention(UpdateAttention(kind: .bundleCheckFailed, reason: report))
            return
        }
        report = Self.report(arguments: arguments, output: output, home: home)
        let doc = SetupReplyDocument.parse(output.stdout)
        switch job {
        case .finish: await interpretFinish(doc, job: job, helpers: helpers)
        case .replace: await interpretReplace(doc, helpers: helpers)
        case .retire: await interpretRetire(doc)
        case .goBack: interpretGoBack(doc)
        }
    }

    static func arguments(_ job: Job, app: String) -> [String] {
        switch job {
        case .finish(let releaseHold, let git): return FinishCommand.finish(app: app, releaseHold: releaseHold, git: git)
        case .replace: return FinishCommand.replace(app: app)
        case .retire: return FinishCommand.retireOldCopy
        case .goBack: return FinishCommand.goBack
        }
    }

    private func apply(_ line: String) {
        guard isRunning, let event = FinishEvent.parse(line) else { return }
        switch event {
        case .plan(let of): phase = .finishing(step: 0, of: of)
        case .step(let n, let of, _, let state) where state == "started": phase = .finishing(step: n, of: of)
        case .step, .waiting: break
        }
    }

    /// An automatic try later. The wait ends early when the person chooses something (the task is cancelled).
    private func schedule(after delay: Duration, _ job: Job) {
        let sleeper = self.sleeper
        track(Task { @MainActor [weak self] in
            await sleeper(delay)
            guard !Task.isCancelled, let self else { return }
            await self.run(job)
        })
    }

    // MARK: Reading the answers

    private func interpretFinish(_ doc: SetupReplyDocument?, job: Job, helpers: [String: String]) async {
        guard let finish = doc?.finish else {
            phase = .failedStuck(reason: doc?.firstProblem ?? Words.noAnswer, old: lastFrom)
            return
        }
        lastFrom = finish.from ?? lastFrom
        lastTo = finish.to
        let reason = finish.reason ?? Words.noReason
        switch finish.result {
        case .done:
            if let mismatch = await afterCheck(helpers) {
                phase = .failedStuck(reason: "\(Words.afterCheck) (\(mismatch)).", old: finish.from)
            } else {
                retriesUsed = 0
                retriedAfterReplace = false
                phase = .done(version: finish.to)
            }
        case .upToDate:
            phase = lookSawPending ? .done(version: finish.to) : nil
        case .refusedRetryable:
            if retriesUsed < Self.retryDelays.count {
                phase = .waiting(UpdateFinishContract.waitReason(finish.retryReason))
                let delay = Self.retryDelays[retriesUsed]
                retriesUsed += 1
                schedule(after: delay, job)
            } else {
                phase = .needsAttention(UpdateAttention(kind: .repeatedFailure, reason: reason))
            }
        case .refusedNeedsDecision:
            phase = attention(finish)
        case .failedBeforeReplace:
            phase = UpdateFinishContract.phase(for: finish)
        case .failedAfterReplace:
            // One automatic Try Again: the engine finishes a half-done run (#494). Then S12.
            if !retriedAfterReplace {
                retriedAfterReplace = true
                await run(job)
            } else {
                phase = .failedStuck(reason: reason, old: finish.from)
            }
        }
    }

    /// A result a person must decide on: the shared mapping, with the Gits found offered for a missing pin.
    private func attention(_ finish: FinishResult) -> UpdateFinishPhase? {
        if finish.needsAttentionKind == "pinned_git_missing" { offeredGits = gitCandidates() }
        return UpdateFinishContract.phase(for: finish, gitChoices: offeredGits, missingGit: pinnedGit())
    }

    private func interpretReplace(_ doc: SetupReplyDocument?, helpers: [String: String]) async {
        guard let doc, doc.outcome == "done" || doc.outcome == "nothing_to_do" else {
            phase = .failedStuck(reason: doc?.firstProblem ?? Words.noAnswer, old: lastFrom)
            return
        }
        if let mismatch = await afterCheck(helpers) {
            phase = .failedStuck(reason: "\(Words.afterCheck) (\(mismatch)).", old: lastFrom)
        } else {
            phase = .done(version: doc.update?.to ?? "")
        }
    }

    private func interpretRetire(_ doc: SetupReplyDocument?) async {
        guard doc?.outcome == "retired" else {
            phase = .needsAttention(UpdateAttention(
                kind: .keptVersionBlocks, old: lastFrom, reason: doc?.firstProblem ?? Words.noAnswer))
            return
        }
        await run(.finish())
    }

    private func interpretGoBack(_ doc: SetupReplyDocument?) {
        guard let doc, doc.outcome == "rolled_back" else {
            phase = .failedStuck(reason: doc?.firstProblem ?? Words.noAnswer, old: lastFrom)
            return
        }
        lastFrom = doc.version ?? lastFrom
        // The hold is what keeps the next launch from updating again (review of #912): claim it only when it was saved.
        guard doc.held == true else {
            let hold = (from: lastTo ?? "", to: doc.version ?? lastFrom ?? "")
            unsavedHold = hold
            phase = .failedRolledBack(reason: Words.holdNotSaved(hold.to), old: hold.to)
            return
        }
        unsavedHold = nil
        phase = .needsAttention(UpdateAttention(kind: .heldAfterRollback, old: doc.version))
    }

    /// The strict bundle check hashes the whole bundle: it runs on a thread of its own (`BlockingWork`), never on the
    /// main actor, so the app keeps drawing while it checks (review of #912).
    private func checkBundle() async -> BundleCheck {
        let verifier = self.verifier, bundle = self.bundle
        return await BlockingWork.run { verifier.check(bundle: bundle) }
    }

    /// The after-check reads and hashes the installed programs: off the main actor too.
    private func afterCheck(_ helpers: [String: String]) async -> String? {
        let home = self.home
        return await BlockingWork.run { InstalledProgramsCheck.mismatch(home: home, helpers: helpers) }
    }

    /// Try again after a rollback whose hold was not saved: write the hold the command line would have written.
    private func saveHold(_ hold: (from: String, to: String)) {
        do {
            try UpdateHoldFile.write(home: home, from: hold.from, to: hold.to)
            unsavedHold = nil
            phase = .needsAttention(UpdateAttention(kind: .heldAfterRollback, old: hold.to))
        } catch {
            report = "Saving the hold failed: \(error)"
            phase = .failedRolledBack(reason: Words.holdNotSaved(hold.to), old: hold.to)
        }
    }

    /// The text Copy Report puts on the clipboard: the command, its exit status and what it printed, with the home
    /// folder shown as `~`.
    static func report(arguments: [String], output: FinishRunOutput, home: String) -> String {
        let text = "tadpole \(arguments.joined(separator: " "))\nexit status \(output.exitCode)\n\n\(output.stdout)\n\(output.stderr)"
        return home.isEmpty ? text : text.replacingOccurrences(of: home, with: "~")
    }

    enum Words {
        static let noAnswer = "The update helper did not give an answer Tadpole could read. Git still works."
        static let noReason = "The update did not finish."
        static let afterCheck = "The update ran, but the programs in ~/.tadpole are not exactly this app's"
        static let lookFailed =
            "Tadpole could not check whether its programs in ~/.tadpole need updating. Git still works. Try again, or finish the update in Terminal (Finish Updating… in Settings)."
        static func holdNotSaved(_ version: String) -> String {
            "Tadpole went back to version \(version), but could not save that choice, so it may update again the next time it starts. Try again to save it."
        }
    }
}

/// The Gits a person may choose from when the pinned one is gone (S10 `pinnedGitMissing`), and the pinned one.
public enum GitChoices {
    /// The usual places for a real Git, in this order. A folder that holds a Tadpole shim config is never a real Git.
    public static let places = [
        "/usr/bin/git", "/opt/homebrew/bin/git", "/usr/local/bin/git",
        "/Library/Developer/CommandLineTools/usr/bin/git", "/Applications/Xcode.app/Contents/Developer/usr/bin/git",
    ]

    public static func found(fileManager: FileManager, places: [String] = GitChoices.places) -> [String] {
        places.filter { path in
            let folder = (path as NSString).deletingLastPathComponent
            return fileManager.isExecutableFile(atPath: path)
                && !fileManager.fileExists(atPath: (folder as NSString).appendingPathComponent("git-shim.conf"))
        }
    }

    /// The Git `~/.tadpole/shimbin/git-shim.conf` pins (`real_git = <path>`), or nil.
    public static func pinned(home: String) -> String? {
        let conf = URL(fileURLWithPath: home).appendingPathComponent(".tadpole/shimbin/git-shim.conf")
        guard let text = try? String(contentsOf: conf, encoding: .utf8) else { return nil }
        for line in text.split(separator: "\n") {
            let parts = line.split(separator: "=", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
            if parts.count == 2, parts[0] == "real_git", !parts[1].isEmpty { return parts[1] }
        }
        return nil
    }
}

/// Where the Terminal line still shows, now that the finish runs by itself (#909: decision 2 retires the banner and the
/// self-opening page; decision 5 keeps the Terminal line one more release, behind Settings' and About's Finish
/// Updating…, and as the only route for a build that cannot finish by itself).
public enum TerminalFinishRoute {
    /// Nothing can finish by itself here: no finish controller (a build run from the command line), or a developer build
    /// signed ad hoc.
    @MainActor
    public static func onlyRoute(_ finishing: UpdateFinishing) -> Bool {
        if finishing is NoUpdateFinishing { return true }
        return (finishing as? UpdateFinishController)?.terminalOnly ?? false
    }

    /// Finish Updating… (the Terminal guide) is offered: as the only route, or while a finish needs the person or failed.
    /// Never while it runs, waits or is done: the sidebar footer is the update's one home then.
    @MainActor
    public static func offered(_ finishing: UpdateFinishing) -> Bool {
        if onlyRoute(finishing) { return true }
        switch finishing.phase {
        case .needsAttention?, .failedRolledBack?, .failedStuck?: return true
        case .finishing?, .waiting?, .done?, nil: return false
        }
    }
}

/// The hold a rollback writes, `~/.tadpole/update-hold.json` (finish-updating.md section 13.5). The command line writes
/// it; the app writes the same file only when the person asks again after the command line could not.
public enum UpdateHoldFile {
    public static func write(home: String, from: String, to: String, now: Date = Date()) throws {
        let formatter = ISO8601DateFormatter()
        formatter.timeZone = TimeZone(identifier: "UTC")
        let body: [String: Any] = ["schema": 1, "rolled_back_from": from, "rolled_back_to": to, "at": formatter.string(from: now)]
        let data = try JSONSerialization.data(withJSONObject: body, options: [.prettyPrinted, .sortedKeys])
        let url = URL(fileURLWithPath: home).appendingPathComponent(".tadpole/update-hold.json")
        try (data + Data("\n".utf8)).write(to: url, options: .atomic)
    }
}
