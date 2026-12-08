import SwiftUI
import TreepoolClient
import TreepoolRepos
import TreepoolUI
#if canImport(AppKit)
import AppKit
#endif

/// The dialog for enroll, pause, resume and remove-from-Tadpole. No logic: every sentence
/// comes from `RepoDialogModel`, `ActionConfirmation` and `CoverageExplanation`.
public struct RepoDialogView: View {
    let model: RepoDialogModel
    @State private var path = ""

    public init(model: RepoDialogModel) { self.model = model }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            switch model.phase {
            case .closed:
                EmptyView()
            case .choosingPath(let error):
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    UISectionHeading("Enroll a repository")
                    Text("Path of a Git repository").uiExplanation()
                    TextField("/Users/you/code/project", text: $path)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit { Task { await model.submitPath(path) } }
                    if let error { Text(error).font(UIType.font(.callout)).foregroundStyle(.red).uiWrapping() }
                }
                HStack(spacing: UISpacing.betweenRows) {
                    Button("Choose folder…", action: chooseFolder)
                    Spacer()
                    Button("Cancel") { model.cancel() }
                    Button("Continue") { Task { await model.submitPath(path) } }
                        .disabled(EnrollPath.normalized(path) == nil)
                }
            case .reviewing, .performing:
                if let c = model.confirmation { ConfirmationBlock(confirmation: c) }
                CoverageBlock(explanation: model.coverage, error: model.coverageError)
                if !model.otherChoices.isEmpty { OtherChoicesBlock(choices: model.otherChoices) }
                HStack(spacing: UISpacing.betweenRows) {
                    Spacer()
                    Button("Cancel") { model.cancel() }.disabled(model.phase == .performing)
                    Button(model.confirmation?.confirmLabel ?? "OK") { Task { await model.confirm() } }
                        .keyboardShortcut(.defaultAction)
                        .disabled(model.phase == .performing)
                }
            case .finished(let outcome, let coverage):
                OutcomeBlock(outcome: outcome)
                ForEach(coverage, id: \.self) { Text($0).uiExplanation() }
                HStack { Spacer(); Button("Done") { model.close() } }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        // Vertical only: the host sets the sides, so the dialog lines up with the screens around it.
        .padding(.vertical, UISpacing.scale[0])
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

/// The dialog for removing one worktree: preview, then confirm.
public struct RemoveWorktreeView: View {
    let model: RemoveWorktreeModel

    public init(model: RemoveWorktreeModel) { self.model = model }

    public var body: some View {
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
                    UISectionHeading("Remove this worktree?")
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
                HStack(spacing: UISpacing.betweenRows) {
                    Spacer()
                    Button("Cancel") { model.cancel() }
                    Button("Remove worktree", role: .destructive) { Task { await model.confirm() } }
                        .disabled(!review.canConfirm)
                }
            case .removing:
                HStack(spacing: UISpacing.betweenRows) {
                    ProgressView().controlSize(.small)
                    Text("Removing…").font(UIType.font(.body)).foregroundStyle(.secondary)
                }
            case .finished(let outcome):
                OutcomeBlock(outcome: outcome)
                HStack { Spacer(); Button("Done") { model.close() } }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        // Vertical only: the host sets the sides, so the dialog lines up with the screens around it.
        .padding(.vertical, UISpacing.scale[0])
    }
}

struct ConfirmationBlock: View {
    let confirmation: ActionConfirmation

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            UISectionHeading(confirmation.title)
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
