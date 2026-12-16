import Foundation
import Observation
import TadpoleClient
import TadpoleCore

/// The Launchers section's state and rules (docs/design/launcher-setup.md 7). It never edits a file itself: it runs the
/// bundled `tadpole launchers` program, first `list` and dry runs (which change nothing), and a real `setup` or `undo`
/// only after the person presses the confirm button of a sheet that showed what would change. Tadpole never quits,
/// starts or signals another program; the sheet says what to do.
@MainActor
@Observable
public final class LaunchersModel: MutatingFlow {
    /// The last list the program gave. Kept on screen when a later read fails (review checklist 6.5).
    public private(set) var list: LauncherList?
    /// Plain words about the last read that failed.
    public private(set) var problem: String?
    public private(set) var isLoading = false
    /// The row disclosures that are open ("Details" of a program, by its id, and "Other programs"). Every one starts
    /// folded and folds again each time the page is shown: nothing is remembered (owner decision 2026-12-15).
    public private(set) var openDetails: Set<String> = []
    /// The open Set Up or Undo sheet.
    public private(set) var sheet: LauncherSheet?
    private(set) var shells: ShellChecklist?
    /// Only a successful Check Again in this sheet can vouch for the cached row.
    public private(set) var sheetChecked = false
    public private(set) var sheetCheckProblem: String?

    @ObservationIgnored private let runner: SetupRunner
    /// Bumped on every begin and close; an answer asked for by an earlier sheet is dropped. Without it, a Cancel and a
    /// reopen of the same program and action let the old dry run fill the new sheet, and the confirm would run over a
    /// preview that was not this request's.
    @ObservationIgnored private var session = 0
    /// Only the newest list read applies its answer and clears `isLoading` (swift-audit B1).
    @ObservationIgnored private var newest = NewestAnswer()

    public init(runner: SetupRunner) {
        self.runner = runner
    }

    public var presentation: LaunchersPresentation? { list.map { LaunchersPresentation.make(list: $0, showAll: false) } }

    /// The page's one list: each program once, with what the service saw (`seen`, from the coverage explanation).
    /// Before the first read answers there is no page; when it failed, the page still shows what the service saw.
    public func page(seen: [LauncherSeen]) -> LauncherPagePresentation? {
        if let list { return LauncherPagePresentation.make(list: list, seen: seen) }
        guard problem != nil, !seen.isEmpty else { return nil }
        return LauncherPagePresentation.make(list: nil, seen: seen)
    }

    public func detailsOpen(_ id: String) -> Bool { openDetails.contains(id) }

    public func setDetails(_ id: String, open: Bool) {
        if open { openDetails.insert(id) } else { openDetails.remove(id) }
    }

    /// The page was shown again: every disclosure starts folded.
    public func foldDetails() { openDetails = [] }
    public var isOpen: Bool { sheet != nil }
    /// The real run is changing a file: the sheet cannot be closed and the app should not quit under it.
    public var isWorking: Bool { sheet?.phase == .working || shells?.phase == .applying }
    /// `MutatingFlow`: a launcher set up or undo edits a shell file, so it counts as work in flight while it runs.
    public var mutationInProgress: Bool { isWorking }
    /// `MutatingFlow`: its sheet is up.
    public var outcomeNeedsAcknowledgement: Bool { isOpen }

    // MARK: The list

    static let listArguments = ["launchers", "list", "--all", "--json"]

    public func refresh() async { await readList() }

    /// Apply the list and its sheet feedback under the same newest-answer guard.
    private func readList(checking sheetSession: Int? = nil) async {
        let ticket = newest.begin()
        isLoading = true
        // An older read that ends first leaves "loading" on: the newer one is still running.
        defer { if newest.accepts(ticket) { isLoading = false } }
        let answer = await ask(Self.listArguments, as: LauncherList.self)
        guard newest.accepts(ticket) else { return }
        switch answer {
        case .success(let value):
            list = value
            problem = nil
        case .failure(let words):
            problem = words.text
        }
        guard sheetSession == session, sheet != nil else { return }
        sheetChecked = problem == nil
        sheetCheckProblem = problem
    }

    // MARK: Sheets

    static func dryRunArguments(_ kind: LauncherChangeKind, id: String) -> [String] {
        switch kind {
        case .setUp: return ["launchers", "setup", id, "--dry-run", "--json"]
        case .undo: return ["launchers", "undo", id, "--dry-run", "--json"]
        }
    }

    /// The real run, built from the preview the person confirmed. For a set up, `--add-path-line` is their yes to the
    /// line, so it is passed only when that preview showed the line being added (`path-line` would do); for an undo,
    /// `--expect-line` says whether that preview removed the line or kept it. The dry run and the real run are two processes:
    /// if the line went away in between, the run without the flag adds nothing and comes back `skipped`, and the sheet
    /// says why. `--yes` alone never adds the line.
    static func realArguments(_ kind: LauncherChangeKind, id: String, preview: LauncherChange) -> [String] {
        switch kind {
        case .setUp:
            let showsLine = preview.steps.contains { $0.id == "path-line" && $0.status == .wouldDo }
            return ["launchers", "setup", id, "--yes"] + (showsLine ? ["--add-path-line"] : []) + ["--json"]
        case .undo:
            // Tied to the preview too: the program stops, changing nothing, when its own plan for the line is not
            // the one the person confirmed (the dry run and the real run are two processes).
            let removesLine = preview.steps.contains { $0.id == "path-line" && $0.status == .wouldDo }
            return ["launchers", "undo", id, "--yes", "--expect-line", removesLine ? "remove" : "keep", "--json"]
        }
    }

    /// A row's button was pressed.
    public func perform(_ action: LauncherAction, id: String) {
        switch action {
        case .setUp, .reviewShells: Task { await begin(.setUp, id: id) }
        case .undo: Task { await begin(.undo, id: id) }
        case .checkAgain: Task { await refresh() }
        }
    }

    /// Opens the sheet and asks for a dry run. Changes nothing. Refused while another sheet is open.
    public func begin(_ kind: LauncherChangeKind, id: String) async {
        guard sheet == nil else { return }
        session += 1
        let mine = session
        sheetChecked = false
        sheetCheckProblem = nil
        let name = list?.launchers.first { $0.id == id }?.name ?? id
        sheet = LauncherSheet(kind: kind, id: id, name: name, phase: .loading)
        if let version = list?.shellPlanVersion {
            guard version == 1 else {
                sheet?.phase = .problem("This helper uses a different shell plan version. Review the files in Terminal.")
                return
            }
            let model = ShellChecklist(runner: runner, launcher: id, undo: kind == .undo)
            shells = model
            await model.load()
            return
        }
        let answer = await ask(Self.dryRunArguments(kind, id: id), as: LauncherChange.self)
        // The person may have pressed Cancel while the dry run ran, and opened a sheet again.
        guard mine == session else { return }
        switch answer {
        case .success(let change):
            // The program's own name for it, when the list was not read yet.
            if let name = change.names.first { sheet?.name = name }
            sheet?.phase = .preview(change)
        case .failure(let words): sheet?.phase = .problem(words.text)
        }
    }

    /// The confirm button: the real run, only over a dry run that said something would change.
    public func confirm() async {
        guard let current = sheet, current.canConfirm, case .preview(let preview) = current.phase else { return }
        sheet?.phase = .working
        let arguments = Self.realArguments(current.kind, id: current.id, preview: preview)
        let answer = await ask(arguments, as: LauncherChange.self)
        switch answer {
        case .success(let change): sheet?.phase = .result(change)
        case .failure(let words): sheet?.phase = .problem(words.text)
        }
        await refresh()
    }

    /// Closes the sheet. Refused while the real run is changing a file.
    @discardableResult
    public func close() -> Bool {
        guard !isWorking else { return false }
        session += 1
        shells?.cancel()
        shells = nil
        sheet = nil
        return true
    }

    /// A sheet button was pressed.
    public func sheetPerform(_ id: String) {
        if let shells, id != "cancel", id != "done" {
            Task { [weak self] in
                guard self?.shells === shells else { return }
                await shells.perform(id)
                if id == "shellApply" { await self?.refresh() }
            }
            return
        }
        switch id {
        case "cancel", "done": close()
        case "confirm": Task { await confirm() }
        case "checkAgain": Task { await checkAgain() }
        default: break
        }
    }

    /// The sheet's Check Again: read the list again (tiers 1 and 2 of `verify` run inside it) and show the row.
    public func checkAgain() async {
        guard case .result = sheet?.phase else { return }
        sheetChecked = false
        sheetCheckProblem = nil
        await readList(checking: session)
    }

    /// The row of the open sheet's program in the latest list, for "Check Again" after a set up.
    public var sheetRow: LauncherRowPresentation? {
        guard let id = sheet?.id, let item = list?.launchers.first(where: { $0.id == id }) else { return nil }
        return LaunchersPresentation.row(item)
    }

    // MARK: Asking the program

    private enum Words: Error {
        case missing, couldNotStart, unreadable
        case said(String)

        var text: String {
            switch self {
            case .missing: return LauncherStrings.problemProgramMissing.text
            case .couldNotStart: return LauncherStrings.problemCouldNotStart.text
            case .unreadable: return LauncherStrings.problemUnreadable.text
            case .said(let message): return message
            }
        }
    }

    private func ask<Value: Decodable & Equatable & Sendable>(_ arguments: [String], as: Value.Type) async -> Result<Value, Words> {
        do {
            // The exit code is not used: a refusal (4) carries its reasons in the same JSON.
            let output = try await runner.run(arguments: arguments)
            switch LauncherReply<Value>.parse(stdout: output.stdout) {
            case .value(let value): return .success(value)
            case .failure(let message): return .failure(.said(message))
            case .unreadable: return .failure(.unreadable)
            }
        } catch SetupRunError.programMissing {
            return .failure(.missing)
        } catch {
            return .failure(.couldNotStart)
        }
    }
}

/// Stands in where nothing real is wired (tests, previews): there is no program, so nothing is listed or changed.
private struct NoLauncherProgram: SetupRunner {
    func run(arguments: [String]) async throws -> SetupRunOutput { throw SetupRunError.programMissing }
}

extension LaunchersModel {
    public static var unavailable: LaunchersModel { LaunchersModel(runner: NoLauncherProgram()) }

    /// The only place the real runner for this section is built: the same bundled `tadpole` program the setup screens
    /// use. Building it starts nothing. NO TEST may call it (it points at the real home folder).
    public static func live(bundle: Bundle = .main, home: String = NSHomeDirectory()) -> LaunchersModel {
        let bundleURL = bundle.bundleURL
        let program = SetupProgramLocator.locate(bundleURL: bundleURL, home: home)
            ?? bundleURL.appendingPathComponent("Contents/Helpers/tadpole")
        return LaunchersModel(runner: ProcessSetupRunner(program: program, home: home))
    }
}
