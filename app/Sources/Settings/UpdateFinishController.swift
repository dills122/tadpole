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

    @ObservationIgnored private var retriesUsed = 0
    @ObservationIgnored private var retriedAfterReplace = false
    @ObservationIgnored private var lookSawPending = false
    @ObservationIgnored private var lastFrom: String?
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

    /// The look at launch, then the finish when it applies. Does nothing while a run is already under way.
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
        activeTask = Task { @MainActor in await work() }
    }

    private func look() async {
        guard let out = try? await runner.run(arguments: FinishCommand.look(app: bundle.path), onStderrLine: { _ in }),
              let update = SetupReplyDocument.parse(out.stdout)?.update
        else { return }
        await decide(update)
    }

    /// The launch policy (design section 3.1, step 4): finish by itself only for an upgrade (or an interrupted one) that
    /// the person did not hold back by going back a version.
    func decide(_ update: UpdateCheck) async {
        lastFrom = update.from
        guard update.pending else {
            phase = nil
            return
        }
        lookSawPending = true
        if update.held {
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
        guard !isRunning else { return }
        // A choice is a fresh start: the automatic tries count again from zero.
        retriesUsed = 0
        retriedAfterReplace = false
        switch action {
        case .retryNow:
            guard case .waiting = phase else { return }
            let job = lastJob
            start { await self.run(job) }
        case .tryAgain:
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
        let helpers: [String: String]
        switch verifier.check(bundle: bundle) {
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
        case .replace: interpretReplace(doc, helpers: helpers)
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
        activeTask = Task { @MainActor [weak self] in
            await sleeper(delay)
            guard !Task.isCancelled, let self else { return }
            await self.run(job)
        }
    }

    // MARK: Reading the answers

    private func interpretFinish(_ doc: SetupReplyDocument?, job: Job, helpers: [String: String]) async {
        guard let finish = doc?.finish else {
            phase = .failedStuck(reason: doc?.firstProblem ?? Words.noAnswer, old: lastFrom)
            return
        }
        lastFrom = finish.from ?? lastFrom
        let reason = finish.reason ?? Words.noReason
        switch finish.result {
        case .done:
            if let mismatch = InstalledProgramsCheck.mismatch(home: home, helpers: helpers) {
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
                phase = .waiting(Self.waitReason(finish.retryReason))
                let delay = Self.retryDelays[retriesUsed]
                retriesUsed += 1
                schedule(after: delay, job)
            } else {
                phase = .needsAttention(UpdateAttention(kind: .repeatedFailure, reason: reason))
            }
        case .refusedNeedsDecision:
            phase = attention(finish, reason: reason)
        case .failedBeforeReplace:
            phase = finish.serviceRestarted
                ? .failedRolledBack(reason: reason, old: finish.from)
                : .failedStuck(reason: reason, old: finish.from)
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

    private func attention(_ finish: FinishResult, reason: String) -> UpdateFinishPhase? {
        switch finish.needsAttentionKind {
        case "changed_outside_tadpole":
            return .needsAttention(UpdateAttention(kind: .changedOutsideTadpole, reason: reason))
        case "held_after_rollback":
            return .needsAttention(UpdateAttention(kind: .heldAfterRollback, old: finish.from))
        case "downgrade":
            return .needsAttention(UpdateAttention(kind: .downgrade, installed: finish.from))
        case "pinned_git_missing":
            offeredGits = gitCandidates()
            return .needsAttention(UpdateAttention(
                kind: .pinnedGitMissing, missingGit: pinnedGit(), gitChoices: offeredGits, reason: reason))
        case "kept_version_blocks":
            return .needsAttention(UpdateAttention(kind: .keptVersionBlocks, old: finish.from, reason: reason))
        case "not_set_up":
            // First setup is the Set Up screen's job, not the finish's.
            return nil
        default:
            // `other` (a refusal with nothing changed, such as preflight): the previous programs still run (S11).
            return .failedRolledBack(reason: reason, old: finish.from)
        }
    }

    private func interpretReplace(_ doc: SetupReplyDocument?, helpers: [String: String]) {
        guard let doc, doc.outcome == "done" || doc.outcome == "nothing_to_do" else {
            phase = .failedStuck(reason: doc?.firstProblem ?? Words.noAnswer, old: lastFrom)
            return
        }
        if let mismatch = InstalledProgramsCheck.mismatch(home: home, helpers: helpers) {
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
        phase = .needsAttention(UpdateAttention(kind: .heldAfterRollback, old: doc.version))
    }

    static func waitReason(_ raw: String?) -> UpdateWaitReason {
        switch raw {
        case "worktree_being_created": return .worktreeBeingCreated
        case "another_setup_running": return .anotherSetup
        case "service_did_not_stop": return .serviceStopping
        default: return .other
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
