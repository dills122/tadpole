import SwiftUI
import TadpoleClient
import TadpoleRepos
import TadpoleUI
#if canImport(AppKit)
import AppKit
#endif

/// What the sheet of the repository dialog is called and which buttons it has, for each state
/// (docs/design/app-ui.md 4.6.6, 4.6.10). Pure: tested without a view.
public enum RepoDialogSheet {
    public static func spec(
        phase: RepoDialogModel.Phase, confirmation: ActionConfirmation?, action: RepoAction?, pathIsValid: Bool
    ) -> SheetSpec {
        switch phase {
        case .closed:
            return SheetSpec(title: "", buttons: [])
        case .choosingPath:
            return SheetSpec(title: "Enroll a repository", buttons: [
                SheetButtonSpec("cancel", "Cancel", .cancel),
                SheetButtonSpec("continue", "Continue", .primary, enabled: pathIsValid, returnKey: true),
            ])
        case .reviewing, .performing:
            let working = phase == .performing
            // Remove from Tadpole forgets a repository (no file is deleted) but is a removal, so Return
            // does not confirm it; Pause, Resume and Enroll are undoable and Return does.
            var isRemoval = false
            if case .remove? = action { isRemoval = true }
            return SheetSpec(title: confirmation?.title ?? "Review", buttons: [
                SheetButtonSpec("cancel", "Cancel", .cancel, enabled: !working,
                                help: working ? "It has started and cannot be cancelled." : nil),
                SheetButtonSpec("confirm", confirmation?.confirmLabel ?? "Confirm", isRemoval ? .destructive : .primary,
                                enabled: !working, returnKey: !isRemoval),
            ])
        case .finished:
            return SheetSpec(title: "Result", buttons: [SheetButtonSpec("done", "Done", .primary, returnKey: true)])
        }
    }
}

/// The dialog for enroll, pause, resume and remove-from-Tadpole, as a sheet. No logic: every sentence
/// comes from `RepoDialogModel`, `ActionConfirmation` and `CoverageExplanation`.
public struct RepoDialogView: View {
    let model: RepoDialogModel
    @State private var path = ""

    public init(model: RepoDialogModel) { self.model = model }

    private var spec: SheetSpec {
        RepoDialogSheet.spec(
            phase: model.phase, confirmation: model.confirmation, action: model.action,
            pathIsValid: EnrollPath.normalized(path) != nil)
    }

    private func perform(_ id: String) {
        switch id {
        case "cancel": model.cancel()
        case "continue": Task { await model.submitPath(path) }
        case "confirm": Task { await model.confirm() }
        case "done": model.close()
        default: break
        }
    }

    public var body: some View {
        if model.phase == .closed {
            Color.clear.frame(width: 1, height: 1)
        } else {
            UISheet(spec, perform: perform) { content }
        }
    }

    @ViewBuilder private var content: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            switch model.phase {
            case .closed:
                EmptyView()
            case .choosingPath(let error):
                // The folder picker is the main way in; the path field is for a path you already have.
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    Button("Choose folder…", action: chooseFolder).buttonStyle(.borderedProminent)
                    Text("Path of a Git repository").uiExplanation()
                    TextField("/Users/you/code/project", text: $path)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit { Task { await model.submitPath(path) } }
                    if let error { Text(error).font(UIType.font(.callout)).foregroundStyle(.red).uiWrapping() }
                }
            case .reviewing, .performing:
                if let c = model.confirmation { ConfirmationBlock(confirmation: c) }
                CoverageBlock(explanation: model.coverage, error: model.coverageError)
                if !model.otherChoices.isEmpty { OtherChoicesBlock(choices: model.otherChoices) }
            case .finished(let outcome, let coverage):
                OutcomeBlock(outcome: outcome)
                ForEach(coverage, id: \.self) { Text($0).uiExplanation() }
            }
        }
    }

    private func chooseFolder() {
        #if canImport(AppKit)
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.prompt = "Choose"
        panel.message = "Choose a folder inside a Git repository."
        if panel.runModal() == .OK, let url = panel.url { path = url.path }
        #endif
    }
}

/// Title and buttons of the one-worktree removal sheet for each state (docs/design/app-ui.md 4.6.6).
/// Pure. Remove Worktree is red and never answers Return, whatever is at risk; Cancel answers Escape; a
/// failed removal offers Force Remove… as its own, separate button (`canEscalate`).
public enum RemoveWorktreeSheet {
    public static let title = "Remove this worktree?"

    public static func spec(phase: RemoveWorktreeModel.Phase, canEscalate: Bool = false) -> SheetSpec {
        switch phase {
        case .closed:
            return SheetSpec(title: "", buttons: [])
        case .previewing:
            // The check changes nothing, so it can be cancelled.
            return SheetSpec(title: title, buttons: [SheetButtonSpec("cancel", "Cancel", .cancel)])
        case .reviewing(let review):
            return SheetSpec(title: title, buttons: [
                SheetButtonSpec("cancel", "Cancel", .cancel),
                SheetButtonSpec("confirm", "Remove Worktree", .destructive, enabled: review.canConfirm,
                                accessibilityLabel: "Remove worktree \(review.path)"),
            ])
        case .removing:
            return SheetSpec(title: title, buttons: [
                SheetButtonSpec("cancel", "Cancel", .cancel, enabled: false, help: "Removal has started and cannot be cancelled."),
            ])
        case .finished:
            var buttons = [SheetButtonSpec("done", "Done", .primary, returnKey: true)]
            if canEscalate { buttons.insert(SheetButtonSpec("force", "Force Remove…", .destructive, leading: true), at: 0) }
            return SheetSpec(title: "Result", buttons: buttons)
        }
    }
}

/// The dialog for removing one worktree, as a sheet: preview, then confirm.
public struct RemoveWorktreeView: View {
    let model: RemoveWorktreeModel
    /// Set by the flow: a failed removal offers Force Remove… (a separate step).
    let canEscalate: Bool
    let onEscalate: () -> Void

    public init(model: RemoveWorktreeModel, canEscalate: Bool = false, onEscalate: @escaping () -> Void = {}) {
        self.model = model
        self.canEscalate = canEscalate
        self.onEscalate = onEscalate
    }

    private func perform(_ id: String) {
        switch id {
        case "cancel": model.cancel()
        case "confirm": Task { await model.confirm() }
        case "done": model.close()
        case "force": onEscalate()
        default: break
        }
    }

    public var body: some View {
        if model.phase == .closed {
            Color.clear.frame(width: 1, height: 1)
        } else {
            UISheet(RemoveWorktreeSheet.spec(phase: model.phase, canEscalate: canEscalate), perform: perform) { content }
        }
    }

    @ViewBuilder private var content: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            switch model.phase {
            case .closed:
                EmptyView()
            case .previewing:
                HStack(spacing: UISpacing.betweenRows) {
                    ProgressView().controlSize(.small)
                    Text("Checking what is in this worktree…").font(UIType.font(.body)).foregroundStyle(.secondary)
                }
            case .reviewing(let review):
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    Text(review.path).font(UIType.font(.path)).uiPathLine()
                    Label(model.choice.files, systemImage: "trash").font(UIType.font(.callout)).foregroundStyle(.red).uiWrapping()
                }
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    if review.atRisk.isEmpty {
                        Text("The daemon found no uncommitted files or unique commits.").font(UIType.font(.callout)).uiWrapping()
                    } else {
                        Text("You would lose:").font(UIType.font(.callout).weight(.semibold))
                        ForEach(review.atRisk, id: \.self) { Text("• \($0)").font(UIType.font(.callout)).uiWrapping() }
                    }
                    ForEach(review.nested, id: \.self) { Text("Contains another repository: \($0)").font(UIType.font(.callout)).uiWrapping() }
                    if let reclaim = review.reclaimText { Text(reclaim).uiExplanation() }
                    ForEach(review.blockers, id: \.self) { Text($0).font(UIType.font(.callout)).foregroundStyle(.orange).uiWrapping() }
                    if let note = review.processNote {
                        Label(note, systemImage: "info.circle").font(UIType.font(.callout)).uiWrapping()
                    }
                }
                OtherChoicesBlock(choices: model.otherChoices)
            case .removing:
                HStack(spacing: UISpacing.betweenRows) {
                    ProgressView().controlSize(.small)
                    Text("Removing…").font(UIType.font(.body)).foregroundStyle(.secondary)
                }
            case .finished(let outcome):
                OutcomeBlock(outcome: outcome)
                if canEscalate {
                    Text("Git refused or the removal failed. Force removal is a separate step that skips Git's safety check.")
                        .uiExplanation()
                }
            }
        }
    }
}

struct ConfirmationBlock: View {
    let confirmation: ActionConfirmation

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            ForEach(confirmation.does, id: \.self) { Label($0, systemImage: "checkmark").font(UIType.font(.callout)).uiWrapping() }
            ForEach(confirmation.doesNot, id: \.self) {
                Label($0, systemImage: "xmark").font(UIType.font(.callout)).foregroundStyle(.secondary).uiWrapping()
            }
        }
    }
}

struct CoverageBlock: View {
    let explanation: CoverageExplanation?
    let error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            if let e = explanation {
                UISection("Coverage") {
                    Text(e.headline).font(UIType.font(.body)).uiWrapping().frame(maxWidth: .infinity, alignment: .leading)
                    ForEach(e.repoLines, id: \.self) { Text($0).uiExplanation() }
                }
                if !e.launchers.isEmpty {
                    VStack(alignment: .leading, spacing: UISpacing.scale[2]) {
                        ForEach(e.launchers) { l in
                            VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                                HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                                    Image(systemName: l.isCovered ? "checkmark.circle" : "questionmark.circle")
                                        .foregroundStyle(l.isCovered ? .green : .orange)
                                        .frame(width: UIShape.iconColumn)
                                        .accessibilityHidden(true)
                                    Text(l.launcher).font(UIType.font(.body).weight(.medium))
                                    Text(l.label).font(UIType.font(.body)).foregroundStyle(.secondary)
                                }
                                Text(l.detail).uiExplanation().padding(.leading, UIShape.iconColumn + UISpacing.betweenRows)
                            }
                            .accessibilityElement(children: .combine)
                        }
                    }
                }
                if !e.delegations.isEmpty {
                    UISection("Handed to plain Git") {
                        ForEach(e.delegations) { Text($0.text).uiExplanation() }
                    }
                }
                if let m = e.missed {
                    UISection {
                        Text(m.title).font(UIType.font(.headline)).foregroundStyle(.orange).uiWrapping()
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Text(m.text).uiExplanation()
                    }
                }
                Text(e.footnote).uiExplanation()
            } else if let error {
                Text(error).font(UIType.font(.callout)).foregroundStyle(.orange).uiWrapping()
            } else {
                Text("Reading coverage…").uiExplanation()
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// "Pause, remove from Tadpole and remove a worktree are three different things."
struct OtherChoicesBlock: View {
    let choices: [RemovalChoice]

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Text("Not what you meant?").font(UIType.font(.callout).weight(.semibold))
            ForEach(choices) { c in
                VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                    Text(c.title).font(UIType.font(.subheadline).weight(.semibold))
                    Text("\(c.does) \(c.files) \(c.undo)").font(UIType.font(.subheadline)).foregroundStyle(.secondary).uiWrapping()
                }
            }
        }
    }
}

struct OutcomeBlock: View {
    let outcome: RepoActionOutcome

    var body: some View {
        Label(outcome.message, systemImage: outcome.isFailure ? "xmark.octagon" : "checkmark.circle")
            .font(UIType.font(.callout))
            .foregroundStyle(outcome.isFailure ? .red : .green)
            .uiWrapping()
    }
}
