import SwiftUI
import TadpoleClient
import TadpoleEnroll
import TadpoleRepos
import TadpoleUI

/// Title and buttons of the force sheet for each state (docs/design/app-ui.md 4.6.6). Pure. Force Remove
/// has a red trash symbol (its words are primary, issue #600), never answers Return, and stays disabled until the exact path is typed (`canConfirm` is
/// `ForceRemoveModel.canConfirm`). There is no keyboard shortcut for it anywhere.
public enum ForceRemoveSheet {
    /// 560 pt wide: the path is shown in full above the field.
    public static let width: CGFloat = 560

    public static func spec(phase: ForceRemoveModel.Phase, canConfirm: Bool) -> SheetSpec {
        switch phase {
        case .closed:
            return SheetSpec(title: "", buttons: [])
        case .previewing:
            return SheetSpec(title: "Force remove this worktree?", isWarning: true, buttons: [
                SheetButtonSpec("cancel", "Cancel", .cancel),
            ])
        case .reviewing(let review):
            return SheetSpec(title: ForceWarning.make(review).headline, isWarning: true, buttons: [
                SheetButtonSpec("cancel", "Cancel", .cancel),
                SheetButtonSpec("confirm", "Force Remove", .destructive, enabled: canConfirm && review.canConfirm,
                                help: canConfirm ? nil : "Type the full path first.",
                                accessibilityLabel: "Force remove worktree \(review.path)", symbol: SheetSymbol.deletes),
            ])
        case .removing:
            return SheetSpec(title: "Force remove this worktree?", isWarning: true, buttons: [
                SheetButtonSpec("cancel", "Cancel", .cancel, enabled: false, help: "Removal has started and cannot be cancelled."),
            ])
        case .finished:
            return SheetSpec(title: "Result", buttons: [SheetButtonSpec("done", "Done", .primary, returnKey: true, escapeKey: true)])
        }
    }
}

/// The force dialog, as a sheet. The destructive button stays disabled until the exact path is typed,
/// and the dialog says what it does and that it cannot be undone.
public struct ForceRemoveView: View {
    let model: ForceRemoveModel

    public init(model: ForceRemoveModel) { self.model = model }

    private func perform(_ id: String) {
        switch id {
        case "cancel": model.cancel()
        case "confirm": Task { await model.confirm() }
        case "done": model.close()
        default: break
        }
    }

    public var body: some View {
        if model.phase == .closed {
            Color.clear.frame(width: 1, height: 1)
        } else {
            UISheet(ForceRemoveSheet.spec(phase: model.phase, canConfirm: model.canConfirm),
                    width: ForceRemoveSheet.width, perform: perform) { content }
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
                    Text("Checking what is in this worktree. Nothing is deleted.").font(UIType.font(.body))
                        .foregroundStyle(UITextColor.content).uiWrapping()
                }
            case .reviewing(let review):
                let w = ForceWarning.make(review)
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    ForEach(Array(w.lines.enumerated()), id: \.offset) { Text($0.element).font(UIType.font(.callout)).uiWrapping() }
                    ForEach(review.blockers, id: \.self) { UIToneLabel($0, symbol: "exclamationmark.triangle", tone: .caution).uiWrapping() }
                }
                if review.canConfirm {
                    VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                        Text(w.typePrompt).font(UIType.font(.callout).weight(.medium)).uiWrapping().textSelection(.enabled)
                        TextField("Full path", text: Binding(get: { model.typed }, set: { model.typed = $0 }))
                            .textFieldStyle(.roundedBorder).font(UIType.font(.path))
                    }
                }
            case .removing:
                HStack(spacing: UISpacing.betweenRows) {
                    ProgressView().controlSize(.small)
                    Text("Removing").font(UIType.font(.body)).foregroundStyle(UITextColor.content)
                }
            case .finished(let outcome):
                RemoveOutcomeLabel(outcome: outcome)
            }
        }
    }
}

struct RemoveOutcomeLabel: View {
    let outcome: RepoActionOutcome

    var body: some View {
        UIToneLabel(outcome.message, symbol: outcome.isFailure ? "xmark.octagon" : "checkmark.circle",
                    tone: outcome.isFailure ? .critical : .good)
            .uiWrapping()
    }
}

/// The removal sheet for one worktree: the normal dialog, and after it failed, a separate and clearly
/// labelled step into the force dialog.
public struct RemoveFlowView: View {
    let flow: RemoveFlowModel

    public init(flow: RemoveFlowModel) { self.flow = flow }

    public var body: some View {
        if flow.force.isOpen {
            ForceRemoveView(model: flow.force)
        } else {
            RemoveWorktreeView(
                model: flow.normal, canEscalate: flow.canEscalate,
                onEscalate: { Task { await flow.escalateToForce() } })
        }
    }
}
