import SwiftUI
import TadpoleClient
import TadpoleUI

/// The inspector of the selected worktree (docs/design/app-ui.md 4.6.3): its details as a labelled
/// list with selectable text (`WorktreesPresentation.Detail`, unchanged), then Reveal in Finder,
/// Copy Path and Remove…, and Force remove… behind Advanced with its warning.
struct WorktreeInspector: View {
    let row: WorktreeTableRow?
    let onRemove: ((String) -> Void)?
    let onForceRemove: ((String) -> Void)?
    @State private var advancedOpen = false

    static let emptyText = "Select a worktree to see its details."
    static let forceNote = "Force removal is a separate step that skips Git's safety check."

    /// The detail lines, with "Measuring…" in place of a space line for a worktree not measured yet
    /// (issue #260): the same word as the table.
    static func lines(_ row: WorktreeTableRow) -> [WorktreesPresentation.Detail] {
        row.details.map { d in
            d.label == "space" && row.space.isMeasuring
                ? WorktreesPresentation.Detail(label: d.label, value: SpaceDisplay.measuringWords) : d
        }
    }

    var body: some View {
        if let row {
            ScrollView {
                VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
                    header(row)
                    details(row)
                    actions(row)
                }
                .padding(UISpacing.popoverInset)
                .frame(maxWidth: .infinity, alignment: .topLeading)
            }
        } else {
            // Not shown with nothing selected (`WorktreeTableState.inspectorVisible`); centred in the panel if it ever is.
            CenteredState {
                Text(Self.emptyText).font(UIType.font(.callout)).foregroundStyle(UITextColor.content).uiWrapping()
            }
        }
    }

    private func header(_ row: WorktreeTableRow) -> some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
            Text(row.title).font(UIType.font(.headline)).uiWrapping().textSelection(.enabled)
                .accessibilityAddTraits(.isHeader)
            if let note = row.detachedNote { Text(note).uiExplanation() }
            if let reason = row.removeBlockedReason { UIToneLabel(reason, symbol: "hand.raised", tone: .caution).uiWrapping() }
        }
    }

    private func details(_ row: WorktreeTableRow) -> some View {
        Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: UISpacing.betweenRows, verticalSpacing: UISpacing.betweenRows) {
            ForEach(Self.lines(row), id: \.label) { d in
                GridRow {
                    Text(d.label).font(UIType.font(.callout)).foregroundStyle(UITextColor.hint).gridColumnAlignment(.trailing)
                    Text(d.value)
                        .font(UIType.font(["path", "branch", "head"].contains(d.label) ? .path : .callout))
                        .textSelection(.enabled).uiWrapping()
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }

    private func actions(_ row: WorktreeTableRow) -> some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Button { PathActions.reveal(row.path) } label: { Label("Reveal in Finder", systemImage: "folder") }
            Button { PathActions.copy(row.path) } label: { Label("Copy Path", systemImage: "doc.on.doc") }
            if let onRemove {
                // Opens the review sheet; nothing is deleted until its own confirm button.
                Button(role: .destructive) { onRemove(row.id) } label: { Label("Remove…", systemImage: "trash") }
                    .disabled(row.removeBlockedReason != nil)
                    .help(row.removeBlockedReason ?? "Review what would be removed")
                    .accessibilityLabel("Remove worktree \(row.title)…")
            }
            if let onForceRemove {
                DisclosureGroup("Advanced", isExpanded: $advancedOpen) {
                    VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                        Text(Self.forceNote).uiExplanation()
                        // Previews only; the force sheet needs the exact path typed before it deletes.
                        Button(role: .destructive) { onForceRemove(row.id) } label: {
                            Label("Force remove…", systemImage: "exclamationmark.triangle")
                        }
                        .disabled(row.removeBlockedReason != nil)
                        .accessibilityLabel("Force remove worktree \(row.title)…")
                    }
                    .padding(.top, UISpacing.betweenRows)
                }
                .font(UIType.font(.body))
            }
        }
        .buttonStyle(.bordered)
        .controlSize(.regular)
    }
}
