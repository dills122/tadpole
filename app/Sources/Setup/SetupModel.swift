import Foundation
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
public final class SetupModel {
    public private(set) var screen: SetupScreen = .welcome
    public private(set) var isOpen = false
    public var choices = SetupChoices()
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

    @ObservationIgnored private let runner: SetupRunner
    @ObservationIgnored private let picker: FolderPicking
    @ObservationIgnored private let clipboard: ClipboardWriting
    @ObservationIgnored private let appPath: String?
    @ObservationIgnored private let need: SetupNeed
    @ObservationIgnored private var offerTaken = false

    public init(runner: SetupRunner, picker: FolderPicking, clipboard: ClipboardWriting, appPath: String?, need: SetupNeed) {
        self.runner = runner
        self.picker = picker
        self.clipboard = clipboard
        self.appPath = appPath
        self.need = need
    }

    // MARK: Opening and closing

    /// Opens at the welcome screen. Runs nothing. The answers already chosen are kept.
    public func open() {
        isOpen = true
        screen = .welcome
        plan = nil
        review = nil
        result = nil
        problem = nil
        copyNotice = nil
    }

    /// Closes the sheet. Refused while setup is working: finished steps are recorded as they go, but a half-run window
    /// would hide what is happening.
    @discardableResult
    public func close() -> Bool {
        guard !isBusy, screen != .working else { return false }
        isOpen = false
        return true
    }

    /// The app opens the screen by itself at most once per launch, and only when the record is missing or older.
    public var launchOfferDue: Bool { need != .notNeeded && !offerTaken && !isOpen }

    @discardableResult
    public func takeLaunchOffer() -> Bool {
        guard launchOfferDue else { return false }
        offerTaken = true
        open()
        return true
    }

    public var welcomeIntro: String {
        need == .finishUpdating ? SetupStrings.welcomeUpdateIntro.text : SetupStrings.welcomeIntro.text
    }

    // MARK: Walking

    /// Whether the person can go on from this screen.
    public var canContinue: Bool {
        guard !isBusy else { return false }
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
        guard isOpen, screen == .review, canContinue else { return }
        screen = .working
        isBusy = true
        problem = nil
        let arguments = choices.arguments(dryRun: false, appPath: appPath)
        switch await ask(arguments) {
        case .report(let report): result = report
        case .problem(let words): problem = words
        }
        isBusy = false
        screen = .result
    }

    /// After a stopped run: look again from the plan, with the same answers. Finished steps show as already done.
    public func runAgain() async {
        guard isOpen, !isBusy else { return }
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

    public var planRows: [SetupRow] { plan.map(SetupPresentation.planRows) ?? [] }
    public var reviewRows: [SetupRow] { review.map(SetupPresentation.planRows) ?? [] }
    public var runningRows: [SetupRow] { review.map(SetupPresentation.runningRows(from:)) ?? [] }
    public var resultRows: [SetupRow] { result.map(SetupPresentation.resultRows) ?? [] }
    public var pathLineOffer: PathLineOffer { plan.map(SetupPresentation.pathLineOffer) ?? .unavailable(line: nil) }
    public var repositoryLooks: [RepositoryLook] { review.map(SetupPresentation.repositoryLooks) ?? [] }

    /// True when the PATH line is in the shell file after this run (added now, or already there).
    public var pathLineAdded: Bool {
        guard let status = result?.step("path-line")?.status else { return false }
        return status == .done || status == .alreadyDone
    }

    public var summary: SetupSummary? { result.map { SetupPresentation.summary($0, pathLineAdded: pathLineAdded) } }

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
            return SheetSpec(title: title, buttons: [
                SheetButtonSpec("cancel", SetupStrings.buttonCancel.text, .cancel, enabled: false, help: SetupStrings.workingCannotClose.text),
            ])
        case .result:
            var buttons: [SheetButtonSpec] = []
            if result != nil {
                buttons.append(SheetButtonSpec("copyReport", SetupStrings.buttonCopyReport.text, .secondary, leading: true))
            }
            if result == nil || summary?.needsAttention == true {
                buttons.append(SheetButtonSpec("runAgain", SetupStrings.buttonRunAgain.text, .secondary))
            }
            buttons.append(SheetButtonSpec("done", SetupStrings.buttonDone.text, .primary, returnKey: true))
            return SheetSpec(title: title, buttons: buttons)
        }
    }

    public var title: String {
        switch screen {
        case .welcome: return SetupStrings.welcomeTitle.text
        case .plan: return SetupStrings.planTitle.text
        case .pathLine: return SetupStrings.pathTitle.text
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
        switch id {
        case "cancel", "done": close()
        case "back": back()
        case "continue": Task { await next() }
        case "setUp": Task { await setUp() }
        case "runAgain": Task { await runAgain() }
        case "copyReport": copyHealthReport()
        default: break
        }
    }

    // MARK: Asking the program

    private enum Asked {
        case report(SetupReport)
        case problem(String)
    }

    private func loadPlan() async {
        isBusy = true
        plan = nil
        problem = nil
        switch await ask(SetupChoices.planArguments(appPath: appPath)) {
        case .report(let report):
            plan = report
            if report.outcome == .refused || report.outcome == .unknown { problem = SetupStrings.problemCannotContinue.text }
        case .problem(let words): problem = words
        }
        isBusy = false
    }

    private func loadReview() async {
        isBusy = true
        review = nil
        problem = nil
        switch await ask(choices.arguments(dryRun: true, appPath: appPath)) {
        case .report(let report):
            review = report
            if report.outcome == .refused || report.outcome == .unknown { problem = SetupStrings.problemCannotContinue.text }
        case .problem(let words): problem = words
        }
        isBusy = false
    }

    private func ask(_ arguments: [String]) async -> Asked {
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
