import SwiftUI
import TreepoolClient
import TreepoolRepos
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
        VStack(alignment: .leading, spacing: 10) {
            switch model.phase {
            case .closed:
                EmptyView()
            case .choosingPath(let error):
                Text("Enroll a repository").font(.headline)
                Text("Path of a Git repository").font(.caption).foregroundStyle(.secondary)
                TextField("/Users/you/code/project", text: $path)
                    .textFieldStyle(.roundedBorder)
                    .onSubmit { Task { await model.submitPath(path) } }
                if let error { Text(error).font(.caption).foregroundStyle(.red) }
                HStack {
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
                HStack {
                    Spacer()
                    Button("Cancel") { model.cancel() }.disabled(model.phase == .performing)
                    Button(model.confirmation?.confirmLabel ?? "OK") { Task { await model.confirm() } }
                        .keyboardShortcut(.defaultAction)
                        .disabled(model.phase == .performing)
                }
            case .finished(let outcome, let coverage):
                OutcomeBlock(outcome: outcome)
                ForEach(coverage, id: \.self) { Text($0).font(.caption).foregroundStyle(.secondary) }
                HStack { Spacer(); Button("Done") { model.close() } }
            }
        }
        .padding(12)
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
        VStack(alignment: .leading, spacing: 10) {
            switch model.phase {
            case .closed:
                EmptyView()
            case .previewing:
                Text("Checking what is in this worktree…").foregroundStyle(.secondary)
            case .reviewing(let review):
                Text("Remove this worktree?").font(.headline)
                Text(review.path).font(.caption.monospaced())
                Label(model.choice.files, systemImage: "trash").font(.callout).foregroundStyle(.red)
                if review.atRisk.isEmpty {
                    Text("The daemon found no uncommitted files or unique commits.").font(.caption)
                } else {
                    Text("You would lose:").font(.caption.bold())
                    ForEach(review.atRisk, id: \.self) { Text("• \($0)").font(.caption) }
                }
                ForEach(review.nested, id: \.self) { Text("Contains another repository: \($0)").font(.caption) }
                if let reclaim = review.reclaimText { Text(reclaim).font(.caption).foregroundStyle(.secondary) }
                ForEach(review.blockers, id: \.self) { Text($0).font(.caption).foregroundStyle(.orange) }
                if let note = review.processNote {
                    Label(note, systemImage: "info.circle").font(.callout)
                }
                OtherChoicesBlock(choices: model.otherChoices)
                HStack {
                    Spacer()
                    Button("Cancel") { model.cancel() }
                    Button("Remove worktree", role: .destructive) { Task { await model.confirm() } }
                        .disabled(!review.canConfirm)
                }
            case .removing:
                Text("Removing…").foregroundStyle(.secondary)
            case .finished(let outcome):
                OutcomeBlock(outcome: outcome)
                HStack { Spacer(); Button("Done") { model.close() } }
            }
        }
        .padding(12)
    }
}

struct ConfirmationBlock: View {
    let confirmation: ActionConfirmation

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(confirmation.title).font(.headline)
            ForEach(confirmation.does, id: \.self) { Label($0, systemImage: "checkmark").font(.callout) }
            ForEach(confirmation.doesNot, id: \.self) {
                Label($0, systemImage: "xmark").font(.callout).foregroundStyle(.secondary)
            }
        }
    }
}

struct CoverageBlock: View {
    let explanation: CoverageExplanation?
    let error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Coverage").font(.subheadline.bold())
            if let e = explanation {
                Text(e.headline).font(.callout)
                ForEach(e.repoLines, id: \.self) { Text($0).font(.caption).foregroundStyle(.secondary) }
                ForEach(e.launchers) { l in
                    VStack(alignment: .leading, spacing: 0) {
                        HStack(spacing: 4) {
                            Image(systemName: l.isCovered ? "checkmark.circle" : "questionmark.circle")
                                .foregroundStyle(l.isCovered ? .green : .orange)
                            Text(l.launcher).font(.caption.bold())
                            Text(l.label).font(.caption)
                        }
                        Text(l.detail).font(.caption2).foregroundStyle(.secondary)
                    }
                    .accessibilityElement(children: .combine)
                }
                if !e.delegations.isEmpty {
                    Text("Handed to plain Git").font(.caption.bold())
                    ForEach(e.delegations) { Text($0.text).font(.caption2).foregroundStyle(.secondary) }
                }
                if let m = e.missed {
                    Text(m.title).font(.caption.bold()).foregroundStyle(.orange)
                    Text(m.text).font(.caption2).foregroundStyle(.secondary)
                }
                Text(e.footnote).font(.caption2).foregroundStyle(.secondary)
            } else if let error {
                Text(error).font(.caption).foregroundStyle(.orange)
            } else {
                Text("Reading coverage…").font(.caption).foregroundStyle(.secondary)
            }
        }
    }
}

/// "Pause, remove from Tadpole and remove a worktree are three different things."
struct OtherChoicesBlock: View {
    let choices: [RemovalChoice]

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Not what you meant?").font(.caption.bold())
            ForEach(choices) { c in
                VStack(alignment: .leading, spacing: 0) {
                    Text(c.title).font(.caption2.bold())
                    Text("\(c.does) \(c.files) \(c.undo)").font(.caption2).foregroundStyle(.secondary)
                }
            }
        }
    }
}

struct OutcomeBlock: View {
    let outcome: RepoActionOutcome

    var body: some View {
        Label(outcome.message, systemImage: outcome.isFailure ? "xmark.octagon" : "checkmark.circle")
            .font(.callout)
            .foregroundStyle(outcome.isFailure ? .red : .green)
    }
}
