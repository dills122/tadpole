import Foundation
import TadpoleCore
import Observation
import TadpoleUI

/// The screens of the first-run flow, in order.
public enum SetupScreen: Int, CaseIterable, Equatable, Sendable {
    case welcome, plan, pathLine, questions, repositories, review, working, result

    /// The screens that count as "Step n of 6".
    static let numbered = 6
}

/// Choosing folders and copying text are system controls: the model asks a protocol, the real one is built in one place
/// (`SetupModel.live`) and tests use a fake (review checklist 6.4).
@MainActor
public protocol FolderPicking {
    /// The folders the person chose, or none when they cancelled.
    func chooseFolders() -> [String]
}

@MainActor
public protocol ClipboardWriting {
    func write(_ text: String)
}

/// The state and rules of the first-run flow. It never does a setup step itself: it asks the `tadpole setup` program,
/// first for a plan and a look (dry runs, which change nothing), then once, after the person presses Set Up, for the
/// real run. Closing the window before that leaves the Mac exactly as it was.
@MainActor
@Observable
public final class SetupModel: MutatingFlow {
    /// Owner decision 2026-12-11 (#662): after five minutes the person may end the app's wait.
    nonisolated public static let stopWaitingDelay: Duration = .seconds(300)
    public private(set) var showsStopWaitingConfirmation = false
    /// The helper may still run after the app stops waiting. It must finish before another run starts.
    public private(set) var hasActiveRun = false
    public var isWaitingForSetup: Bool { screen == .working && isBusy }
    /// `MutatingFlow`: the app is waiting for the setup program (after Stop waiting, it no longer holds the quit, #662).
    public var mutationInProgress: Bool { isWaitingForSetup || shells?.phase == .applying }
    /// `MutatingFlow`: the setup sheet is up, at any screen.
    public var outcomeNeedsAcknowledgement: Bool { isOpen }
    private var waitWasStopped = false
    private var waitClockRevision = 0
    @ObservationIgnored private let waitNow: @MainActor () -> ContinuousClock.Instant
    @ObservationIgnored private let waitSleeper: @MainActor (Duration) async -> Void
    @ObservationIgnored private var waitStartedAt: ContinuousClock.Instant?
    @ObservationIgnored private var waitTimer: Task<Void, Never>?
    @ObservationIgnored private var activeRun: Task<Void, Never>?
    @ObservationIgnored private var appWait: CheckedContinuation<Void, Never>?
    @ObservationIgnored private var runGeneration = 0
    /// Which look (plan or review dry run) is the current one. Cancel abandons a look by moving this on (#725).
    @ObservationIgnored private var lookGeneration = 0

    public var canStopWaiting: Bool {
        _ = waitClockRevision // The deadline task invalidates the observed sheet spec once time has passed.
        guard isWaitingForSetup, hasActiveRun, let waitStartedAt else { return false }
        return waitNow() - waitStartedAt >= Self.stopWaitingDelay
    }

    public var waitingNotice: String? { waitWasStopped && hasActiveRun ? SetupWaitWording.waitingResult : nil }

    public func requestStopWaiting() {
        guard canStopWaiting else { return }
        showsStopWaitingConfirmation = true
    }

    /// Releases only the app's wait. The runner has no signal that proves a file is not mid-write,
    /// so its task and helper are left alone; the CLI continues to own the install-record lock.
    public func confirmStopWaiting() {
        guard showsStopWaitingConfirmation, canStopWaiting else { return }
        showsStopWaitingConfirmation = false
        waitWasStopped = true
        offerTaken = true
        screen = .result
        endAppWait()
    }

    func waitForActiveRun() async { await activeRun?.value }

    public private(set) var screen: SetupScreen = .welcome
    public private(set) var isOpen = false
    public var choices = SetupChoices()
    private(set) var shells: ShellChecklist?
    var supportsShells: Bool { plan?.shellPlanVersion == 1 }
    var usesLegacyShell: Bool { plan?.shellPlanVersion == nil }

    private func installationArguments(dryRun: Bool) -> [String] {
        var install = choices
        if !usesLegacyShell { install.addPathLine = false }
        return install.arguments(dryRun: dryRun, appPath: appPath)
    }

    var shellCandidates: [ShellCandidate] {
        let candidates = plan?.inventory ?? []
        guard Set(candidates.map(\.shell)).count == candidates.count else { return [] }
        return candidates
    }

    var proposedFiles: [ShellCandidate] {
        shellCandidates.filter { $0.canChoose && choices.shellFiles.contains($0.shell) }
    }

    func reviewShells() async {
        guard isOpen, screen == .result, supportsShells, !hasActiveRun, !isBusy,
              shells == nil, result?.outcome.installationReady == true else { return }
        let model = ShellChecklist(runner: runner)
        shells = model
        let proposed = proposedFiles
        await model.load()
        guard shells === model else { return }
        for file in model.rows where proposed.contains(where: {
            $0.shell == file.shell && $0.file == file.file && $0.line == file.line && $0.action == file.action
        }) {
            model.select(file, enabled: true)
        }
    }

    /// The plan: a dry run with every optional step switched on, so each step's exact words are known.
    public private(set) var plan: SetupReport?
    /// The look at the chosen answers, shown on the last screen before anything changes.
    public private(set) var review: SetupReport?
    /// What the real run printed.
    public private(set) var result: SetupReport?
    /// Plain words about something that went wrong. The program's own text is never shown raw.
    public private(set) var problem: String?
    public private(set) var isBusy = false
    public private(set) var copyNotice: String?
    /// The app holds newer programs than the ones set up. Known at once when the versions differ, and from a read-only
    /// look by the command line when `checksForUpdates` is on.
    public private(set) var updatePending: Bool
    public private(set) var finishGuideOpen = false

    @ObservationIgnored private let runner: SetupRunner
    @ObservationIgnored private let picker: FolderPicking
    @ObservationIgnored private let clipboard: ClipboardWriting
    @ObservationIgnored private let appPath: String?
    @ObservationIgnored private let need: SetupNeed
    @ObservationIgnored private let checksForUpdates: Bool
    @ObservationIgnored private var offerTaken = false

    /// `checksForUpdates`: this app is packaged with its own program and a setup record exists, so a launch may ask the
    /// program, read-only, whether an update is waiting.
    public convenience init(
        runner: SetupRunner, picker: FolderPicking, clipboard: ClipboardWriting, appPath: String?, need: SetupNeed,
        checksForUpdates: Bool = false
    ) {
        self.init(runner: runner, picker: picker, clipboard: clipboard, appPath: appPath, need: need,
                  checksForUpdates: checksForUpdates, now: { ContinuousClock.now })
    }

    public init(
        runner: SetupRunner, picker: FolderPicking, clipboard: ClipboardWriting, appPath: String?, need: SetupNeed,
        checksForUpdates: Bool = false,
        now: @escaping @MainActor () -> ContinuousClock.Instant,
        waitSleeper: @escaping @MainActor (Duration) async -> Void = { try? await Task.sleep(for: $0) }
    ) {
        self.waitNow = now
        self.waitSleeper = waitSleeper
        self.checksForUpdates = checksForUpdates
        self.updatePending = need == .finishUpdating
        self.runner = runner
        self.picker = picker
        self.clipboard = clipboard
        self.appPath = appPath
        self.need = need
    }

    // MARK: Opening and closing

    /// Opens at the welcome screen. Runs nothing. The answers already chosen are kept.
    public func open() {
        guard shells?.phase != .applying else { return }
        shells?.cancel()
        shells = nil
        isOpen = true
        if hasActiveRun || waitWasStopped { return }
        screen = .welcome
        plan = nil
        review = nil
        result = nil
        problem = nil
        copyNotice = nil
    }

    /// Closes the sheet. Refused while setup is working: finished steps are recorded as they go, but a half-run window
    /// would hide what is happening. A look at the Mac (the plan or the review, a dry run) changes nothing, so closing
    /// during one abandons it: its late answer is dropped (#725).
    @discardableResult
    public func close() -> Bool {
        if isBusy, screen != .working { abandonLook() }
        guard !isBusy, screen != .working, shells?.phase != .applying else { return false }
        shells?.cancel()
        shells = nil
        isOpen = false
        return true
    }

    /// The app opens the screen by itself at most once per launch, and only for a first setup. An update is not offered
    /// here: finishing one quits the app, so the banner and its guide handle it.
    public var launchOfferDue: Bool { need == .firstTime && !offerTaken && !isOpen }

    @discardableResult
    public func takeLaunchOffer() -> Bool {
        guard launchOfferDue else { return false }
        offerTaken = true
        open()
        return true
    }

    public var welcomeIntro: String { SetupStrings.welcomeIntro.text }

    // MARK: Walking

    /// Whether the person can go on from this screen.
    public var canContinue: Bool {
        guard !isBusy, !hasActiveRun else { return false }
        switch screen {
        case .plan: return plan.map { $0.outcome != .refused && $0.outcome != .unknown } == true && problem == nil
        case .review: return review.map { $0.outcome != .refused && $0.outcome != .unknown } == true && problem == nil
        case .welcome, .pathLine, .questions, .repositories: return true
        case .working, .result: return false
        }
    }

    public var canGoBack: Bool { !isBusy && screen != .welcome && screen != .working && screen != .result }

    public func next() async {
        guard isOpen, !isBusy else { return }
        switch screen {
        case .welcome:
            screen = .plan
            await loadPlan()
        case .plan:
            guard canContinue else { return }
            screen = .pathLine
        case .pathLine: screen = .questions
        case .questions: screen = .repositories
        case .repositories:
            screen = .review
            await loadReview()
        case .review, .working, .result: break
        }
    }

    public func back() {
        guard canGoBack, let previous = SetupScreen(rawValue: screen.rawValue - 1) else { return }
        problem = nil
        screen = previous
    }

    /// The one place that changes the Mac: after Set Up, run once with `--yes` and show the answer.
    public func setUp() async {
        guard isOpen, screen == .review, canContinue, !hasActiveRun else { return }
        waitWasStopped = false
        waitStartedAt = waitNow()
        screen = .working
        isBusy = true
        hasActiveRun = true
        problem = nil
        result = nil
        runGeneration += 1
        let generation = runGeneration
        let arguments = installationArguments(dryRun: false)
        let runner = self.runner, sleeper = self.waitSleeper
        // The caller returns on completion OR confirmed Stop waiting. The helper's task has its
        // own lifetime and never gets cancelled when that app-side continuation is resumed.
        await withCheckedContinuation { continuation in
            appWait = continuation
            activeRun = Task { [weak self] in
                let answer = await Self.ask(arguments, runner: runner)
                guard let self, self.runGeneration == generation else { return }
                self.activeRun = nil
                self.hasActiveRun = false
                self.showsStopWaitingConfirmation = false
                switch answer {
                case .report(let report): self.result = report
                case .problem(let words): self.problem = words
                }
                self.screen = .result
                self.endAppWait()
            }
            waitTimer = Task { [weak self] in
                await sleeper(Self.stopWaitingDelay)
                guard !Task.isCancelled, let self, self.runGeneration == generation, self.isWaitingForSetup else { return }
                self.waitClockRevision += 1
            }
        }
    }

    private func endAppWait() {
        waitTimer?.cancel()
        waitTimer = nil
        isBusy = false
        let continuation = appWait
        appWait = nil
        continuation?.resume()
    }

    /// After a stopped run: look again from the plan, with the same answers. Finished steps show as already done.
    public func runAgain() async {
        guard isOpen, !isBusy, !hasActiveRun, shells == nil else { return }
        waitWasStopped = false
        result = nil
        review = nil
        problem = nil
        copyNotice = nil
        screen = .plan
        await loadPlan()
    }

    // MARK: Repositories

    public func addFolders() {
        for path in picker.chooseFolders() { choices.add(repository: path) }
    }

    public func remove(repository path: String) { choices.remove(repository: path) }

    // MARK: What the screens read

    public var planRows: [SetupRow] {
        let rows = plan.map(SetupPresentation.planRows) ?? []
        return usesLegacyShell ? rows : rows.filter { $0.id != "path-line" }
    }
    public var reviewRows: [SetupRow] { review.map(SetupPresentation.planRows) ?? [] }
    public var runningRows: [SetupRow] { review.map(SetupPresentation.runningRows(from:)) ?? [] }
    public var resultRows: [SetupRow] { result.map(SetupPresentation.resultRows) ?? [] }
    public var pathLineOffer: PathLineOffer { plan.map(SetupPresentation.pathLineOffer) ?? .unavailable(line: nil) }
    public var repositoryLooks: [RepositoryLook] { review.map(SetupPresentation.repositoryLooks) ?? [] }

    /// What the shell files still need after this run.
    private var shellOutcome: ShellOutcome {
        guard supportsShells else { return .ready }
        let lineInPlace = pathLineAdded || shellCandidates.contains { $0.action == "present" }
        if !proposedFiles.isEmpty { return .pending(lineElsewhere: lineInPlace) }
        return lineInPlace ? .ready : .unchanged
    }

    /// True when the PATH line is in the shell file after this run (added now, or already there).
    public var pathLineAdded: Bool {
        guard let status = result?.step("path-line")?.status else { return false }
        return status == .done || status == .alreadyDone
    }

    public var summary: SetupSummary? {
        result.map {
            SetupPresentation.summary(
                $0, pathLineAdded: pathLineAdded, usesLegacyShell: usesLegacyShell, shell: shellOutcome)
        }
    }

    // MARK: Finishing an update

    /// One read-only look by the command line, at launch: is an update waiting? Quiet on any failure: no banner, no error.
    public func checkForUpdate() async {
        guard checksForUpdates, !updatePending, let appPath else { return }
        let arguments = ["--json", "setup", "--dry-run", "--app", appPath]
        if case .report(let report) = await ask(arguments), SetupPresentation.upgradePending(report) { updatePending = true }
    }

    public func openFinishGuide() {
        copyNotice = nil
        finishGuideOpen = true
    }

    public func closeFinishGuide() { finishGuideOpen = false }

    /// The line the guide shows, nil when the app is not a packaged bundle.
    public var updateCommand: String? { appPath.map(UpdateGuide.command(appPath:)) }

    public func copyUpdateCommand() {
        guard let command = updateCommand else { return }
        clipboard.write(command)
        copyNotice = SetupStrings.copied.text
    }

    public var finishGuideSpec: SheetSpec {
        SheetSpec(title: SetupStrings.finishGuideTitle.text, buttons: [
            SheetButtonSpec("copyCommand", SetupStrings.buttonCopyCommand.text, .secondary, enabled: updateCommand != nil, leading: true),
            SheetButtonSpec("close", SetupStrings.buttonDone.text, .cancel),
        ])
    }

    public func performFinishGuide(_ id: String) {
        switch id {
        case "copyCommand": copyUpdateCommand()
        case "close": closeFinishGuide()
        default: break
        }
    }

    // MARK: Copying

    public func copyHealthReport() {
        guard let result else { return }
        clipboard.write(SetupPresentation.copyableReport(result))
        copyNotice = SetupStrings.copied.text
    }

    public func copyPathLine() {
        guard let line = pathLineOffer.line else { return }
        clipboard.write(line)
        copyNotice = SetupStrings.copied.text
    }

    // MARK: The sheet's title and buttons

    public var spec: SheetSpec {
        if let shells { return shells.spec(title: "Shell files") }
        if showsStopWaitingConfirmation {
            return SheetSpec(title: SetupWaitWording.confirmTitle, buttons: [
                SheetButtonSpec("keepWaiting", "Keep waiting", .cancel),
                SheetButtonSpec("stopWaiting", "Stop waiting", .primary),
            ])
        }
        switch screen {
        case .welcome:
            return SheetSpec(title: SetupStrings.welcomeTitle.text, buttons: [
                SheetButtonSpec("cancel", SetupStrings.buttonNotNow.text, .cancel),
                SheetButtonSpec("continue", SetupStrings.buttonContinue.text, .primary, returnKey: true),
            ])
        case .plan, .pathLine, .questions, .repositories:
            return SheetSpec(title: title, buttons: [
                SheetButtonSpec("back", SetupStrings.buttonBack.text, .secondary, enabled: canGoBack, leading: true),
                SheetButtonSpec("cancel", SetupStrings.buttonCancel.text, .cancel),
                SheetButtonSpec("continue", SetupStrings.buttonContinue.text, .primary, enabled: canContinue, returnKey: true),
            ])
        case .review:
            return SheetSpec(title: title, buttons: [
                SheetButtonSpec("back", SetupStrings.buttonBack.text, .secondary, enabled: canGoBack, leading: true),
                SheetButtonSpec("cancel", SetupStrings.buttonCancel.text, .cancel),
                // Set Up changes the Mac, so it is pressed on purpose: it never answers Return.
                SheetButtonSpec("setUp", SetupStrings.buttonSetUp.text, .primary, enabled: canContinue, returnKey: false),
            ])
        case .working:
            var buttons = [SheetButtonSpec("cancel", SetupStrings.buttonCancel.text, .cancel, enabled: false,
                                          help: SetupStrings.workingCannotClose.text)]
            if canStopWaiting { buttons.insert(SheetButtonSpec("askStopWaiting", "Stop waiting…", .secondary, leading: true), at: 0) }
            return SheetSpec(title: title, buttons: buttons)
        case .result:
            var buttons: [SheetButtonSpec] = []
            if result != nil {
                buttons.append(SheetButtonSpec("copyReport", SetupStrings.buttonCopyReport.text, .secondary, leading: true))
            }
            if waitWasStopped || result == nil || summary?.needsAttention == true {
                buttons.append(SheetButtonSpec("runAgain", SetupStrings.buttonRunAgain.text, .secondary, enabled: !hasActiveRun))
            }
            let review = SetupStrings.buttonReviewShells.text
            if case .pending? = summary?.shell {
                // The step that is left is the one Return takes; Done still closes on Escape.
                buttons.append(SheetButtonSpec("done", SetupStrings.buttonDone.text, .cancel))
                buttons.append(SheetButtonSpec("reviewShells", review, .primary, returnKey: true))
            } else {
                if supportsShells, summary?.needsAttention == false {
                    buttons.append(SheetButtonSpec("reviewShells", review, .secondary))
                }
                buttons.append(SheetButtonSpec("done", SetupStrings.buttonDone.text, .primary, returnKey: true, escapeKey: true))
            }
            return SheetSpec(title: title, buttons: buttons)
        }
    }

    public var title: String {
        if showsStopWaitingConfirmation { return SetupWaitWording.confirmTitle }
        if waitingNotice != nil { return SetupWaitWording.waitingTitle }
        switch screen {
        case .welcome: return SetupStrings.welcomeTitle.text
        case .plan: return SetupStrings.planTitle.text
        case .pathLine: return supportsShells ? "Which shells should use Tadpole’s Git?" : SetupStrings.pathTitle.text
        case .questions: return SetupStrings.questionsTitle.text
        case .repositories: return SetupStrings.reposTitle.text
        case .review: return SetupStrings.reviewTitle.text
        case .working: return SetupStrings.workingTitle.text
        case .result: return summary?.title ?? SetupStrings.resultStoppedTitle.text
        }
    }

    /// "Step 3 of 6" for the screens before the run.
    public var stepCount: String? {
        guard screen.rawValue <= SetupScreen.numbered - 1 else { return nil }
        return SetupStrings.stepCount.filled(["n": "\(screen.rawValue + 1)", "total": "\(SetupScreen.numbered)"])
    }

    /// A button of the sheet was pressed.
    public func perform(_ id: String) {
        if let shells, id != "cancel", id != "done" {
            Task { [weak self] in
                guard self?.shells === shells else { return }
                await shells.perform(id)
            }
            return
        }
        switch id {
        case "askStopWaiting": requestStopWaiting()
        case "keepWaiting": showsStopWaitingConfirmation = false
        case "stopWaiting": confirmStopWaiting()
        case "cancel", "done": close()
        case "back": back()
        case "continue": Task { await next() }
        case "setUp": Task { await setUp() }
        case "runAgain": Task { await runAgain() }
        case "copyReport": copyHealthReport()
        case "reviewShells": Task { await reviewShells() }
        default: break
        }
    }

    // MARK: Asking the program

    private enum Asked: Sendable {
        case report(SetupReport)
        case problem(String)
    }

    /// Stops waiting for the current look. The helper may finish on its own; a dry run changes nothing.
    private func abandonLook() {
        lookGeneration += 1
        isBusy = false
    }

    private func loadPlan() async {
        isBusy = true
        plan = nil
        problem = nil
        lookGeneration += 1
        let look = lookGeneration
        let arguments = SetupChoices.planArguments(appPath: appPath)
        var answer = await ask(arguments)
        guard look == lookGeneration else { return }
        // A single managed or redirected profile cannot prevent installing the shim.
        // Ask for the other steps without that edit, preserving every other refusal.
        if case .report(let initial) = answer, initial.shellPlanVersion == 1,
           initial.step("path-line")?.status == .refused {
            answer = await ask(arguments.filter { $0 != "--add-path-line" })
            guard look == lookGeneration else { return }
        }
        switch answer {
        case .report(let report):
            plan = report
            choices.shellFiles = []
            if !usesLegacyShell { choices.addPathLine = false }
            if SetupPresentation.upgradePending(report) {
                // The run would quit this app: not from here.
                updatePending = true
                problem = SetupStrings.problemUpdateInTerminal.text
            } else if report.outcome == .refused || report.outcome == .unknown {
                problem = SetupStrings.problemCannotContinue.text
            }
        case .problem(let words): problem = words
        }
        isBusy = false
    }

    private func loadReview() async {
        isBusy = true
        review = nil
        problem = nil
        lookGeneration += 1
        let look = lookGeneration
        let asked = await ask(installationArguments(dryRun: true))
        guard look == lookGeneration else { return }
        switch asked {
        case .report(let report):
            review = report
            if report.outcome == .refused || report.outcome == .unknown { problem = SetupStrings.problemCannotContinue.text }
        case .problem(let words): problem = words
        }
        isBusy = false
    }

    private func ask(_ arguments: [String]) async -> Asked { await Self.ask(arguments, runner: runner) }

    private static func ask(_ arguments: [String], runner: SetupRunner) async -> Asked {
        do {
            let output = try await runner.run(arguments: arguments)
            switch SetupReply.parse(stdout: output.stdout) {
            case .report(let report): return .report(report)
            case .failure(let message): return .problem(message)
            case .unreadable: return .problem(SetupStrings.problemUnreadable.text)
            }
        } catch SetupRunError.programMissing {
            return .problem(SetupStrings.problemProgramMissing.text)
        } catch {
            return .problem(SetupStrings.problemCouldNotStart.text)
        }
    }
}

/// Stands in where nothing real is wired (tests, previews): there is no program, so setup says so and changes nothing.
private struct NoProgramRunner: SetupRunner {
    func run(arguments: [String]) async throws -> SetupRunOutput { throw SetupRunError.programMissing }
}

@MainActor
private struct NoPicker: FolderPicking { func chooseFolders() -> [String] { [] } }

@MainActor
private struct NoClipboard: ClipboardWriting { func write(_ text: String) {} }

extension SetupModel {
    /// The default where nothing real is wired: never offers itself, and says why if opened.
    public static var unavailable: SetupModel {
        SetupModel(runner: NoProgramRunner(), picker: NoPicker(), clipboard: NoClipboard(), appPath: nil, need: .notNeeded)
    }
}
