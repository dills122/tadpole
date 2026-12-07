import SwiftUI
import TreepoolClient
import TreepoolEnroll
import TreepoolRepos

/// The force dialog. The destructive button stays disabled until the exact path is typed,
/// and the dialog says what it does and that it cannot be undone.
public struct ForceRemoveView: View {
    let model: ForceRemoveModel

    public init(model: ForceRemoveModel) { self.model = model }

    public var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            switch model.phase {
            case .closed:
                EmptyView()
            case .previewing:
                Text("Checking what is in this worktree. Nothing is deleted.").foregroundStyle(.secondary)
            case .reviewing(let review):
                let w = ForceWarning.make(review)
                Text(w.headline).font(.headline)
                ForEach(Array(w.lines.enumerated()), id: \.offset) { Text($0.element).font(.caption) }
                ForEach(review.blockers, id: \.self) { Text($0).font(.caption).foregroundStyle(.orange) }
                if review.canConfirm {
                    Text(w.typePrompt).font(.caption.weight(.medium)).textSelection(.enabled)
                    TextField("Full path", text: Binding(get: { model.typed }, set: { model.typed = $0 }))
                        .textFieldStyle(.roundedBorder).font(.caption.monospaced())
                }
                HStack {
                    Spacer()
                    Button("Cancel") { model.cancel() }
                    Button("Force remove", role: .destructive) { Task { await model.confirm() } }
                        .disabled(!model.canConfirm)
                }
            case .removing:
                Text("Removing").foregroundStyle(.secondary)
            case .finished(let outcome):
                RemoveOutcomeLabel(outcome: outcome)
                HStack { Spacer(); Button("Done") { model.close() } }
            }
        }
        .padding(12)
    }
}

struct RemoveOutcomeLabel: View {
    let outcome: RepoActionOutcome

    var body: some View {
        Label(outcome.message, systemImage: outcome.isFailure ? "xmark.octagon" : "checkmark.circle")
            .font(.callout)
            .foregroundStyle(outcome.isFailure ? .red : .green)
    }
}

/// The removal screen for one worktree: the normal dialog, and after it failed, a separate
/// and clearly labelled step into the force dialog.
public struct RemoveFlowView: View {
    let flow: RemoveFlowModel

    public init(flow: RemoveFlowModel) { self.flow = flow }

    public var body: some View {
        if flow.force.isOpen {
            ForceRemoveView(model: flow.force)
        } else {
            VStack(alignment: .leading, spacing: 6) {
                RemoveWorktreeView(model: flow.normal)
                if flow.canEscalate {
                    Text("Git refused or the removal failed. Force removal is a separate step that skips Git's safety check.")
                        .font(.caption2).foregroundStyle(.secondary)
                    Button("Force remove…", role: .destructive) { Task { await flow.escalateToForce() } }
                        .padding(.horizontal, 12)
                }
            }
        }
    }
}
