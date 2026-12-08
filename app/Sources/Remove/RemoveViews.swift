import SwiftUI
import TreepoolClient
import TreepoolEnroll
import TreepoolRepos
import TreepoolUI

/// The force dialog. The destructive button stays disabled until the exact path is typed,
/// and the dialog says what it does and that it cannot be undone.
public struct ForceRemoveView: View {
    let model: ForceRemoveModel

    public init(model: ForceRemoveModel) { self.model = model }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            switch model.phase {
            case .closed:
                EmptyView()
            case .previewing:
                HStack(spacing: UISpacing.betweenRows) {
                    ProgressView().controlSize(.small)
                    Text("Checking what is in this worktree. Nothing is deleted.").font(UIType.font(.body))
                        .foregroundStyle(.secondary).uiWrapping()
                }
            case .reviewing(let review):
                let w = ForceWarning.make(review)
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    UISectionHeading(w.headline)
                    ForEach(Array(w.lines.enumerated()), id: \.offset) { Text($0.element).font(UIType.font(.callout)).uiWrapping() }
                    ForEach(review.blockers, id: \.self) { Text($0).font(UIType.font(.callout)).foregroundStyle(.orange).uiWrapping() }
                }
                if review.canConfirm {
                    VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                        Text(w.typePrompt).font(UIType.font(.callout).weight(.medium)).uiWrapping().textSelection(.enabled)
                        TextField("Full path", text: Binding(get: { model.typed }, set: { model.typed = $0 }))
                            .textFieldStyle(.roundedBorder).font(UIType.font(.path))
                    }
                }
                HStack(spacing: UISpacing.betweenRows) {
                    Spacer()
                    Button("Cancel") { model.cancel() }
                    Button("Force remove", role: .destructive) { Task { await model.confirm() } }
                        .disabled(!model.canConfirm)
                }
            case .removing:
                HStack(spacing: UISpacing.betweenRows) {
                    ProgressView().controlSize(.small)
                    Text("Removing").font(UIType.font(.body)).foregroundStyle(.secondary)
                }
            case .finished(let outcome):
                RemoveOutcomeLabel(outcome: outcome)
                HStack { Spacer(); Button("Done") { model.close() } }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        // Vertical only: the host sets the sides, so the dialog lines up with the screens around it.
        .padding(.vertical, UISpacing.scale[0])
    }
}

struct RemoveOutcomeLabel: View {
    let outcome: RepoActionOutcome

    var body: some View {
        Label(outcome.message, systemImage: outcome.isFailure ? "xmark.octagon" : "checkmark.circle")
            .font(UIType.font(.callout))
            .foregroundStyle(outcome.isFailure ? .red : .green)
            .uiWrapping()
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
            VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                RemoveWorktreeView(model: flow.normal)
                if flow.canEscalate {
                    VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                        Text("Git refused or the removal failed. Force removal is a separate step that skips Git's safety check.")
                            .uiExplanation()
                        Button("Force remove…", role: .destructive) { Task { await flow.escalateToForce() } }
                            .buttonStyle(.bordered)
                    }
                }
            }
        }
    }
}
