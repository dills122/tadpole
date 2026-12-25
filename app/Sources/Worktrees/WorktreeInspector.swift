import SwiftUI
import TadpoleClient
import TadpoleUI

/// The inspector of the selected worktree (docs/design/app-ui.md 4.6.3): its details as a labelled
/// list with selectable text, in the words of the table and its chips (`InspectorWords`); the service's own
/// words (`WorktreesPresentation.Detail`, unchanged) are behind a Details line. Then Reveal in Finder,
/// Copy Path and Remove…, and Force remove… behind Advanced with its warning.
struct WorktreeInspector: View {
    let row: WorktreeTableRow?
    let onRemove: ((String) -> Void)?
    let onForceRemove: ((String) -> Void)?
    /// The row changed, or may have, and the new list is not here yet: its removal controls wait.
    var isWaiting = false
    /// The list is not current (a failed refresh): force removal waits, the single review does not.
    var isStale = false
    /// The storage part, while the table shows storage (#1002).
    var storage: AnyView?
    @State private var advancedOpen = false
    @State private var showsDetails = false

    static let emptyText = "Select a worktree to see its details."
    static let forceNote = "Force removal is a separate step that skips Git's safety check."
    static let waitingNote = "Removing waits for an updated list."
    static let staleForceNote = "Force removal waits until the list updates."

    /// The detail lines, with "Measuring…" in place of a space line for a worktree not measured yet
    /// (issue #260): the same word as the table.
    static func lines(_ row: WorktreeTableRow) -> [WorktreesPresentation.Detail] {
        row.inspectorLines.map { d in
            d.label == "space" && row.space.isMeasuring
                ? WorktreesPresentation.Detail(label: d.label, value: SpaceDisplay.measuringWords) : d
        }
    }

    /// The service's words, behind the Details line: path, branch and head are shown above already.
    static func rawLines(_ row: WorktreeTableRow) -> [WorktreesPresentation.Detail] {
        row.details.filter { !["path", "branch", "head"].contains($0.label) }
    }

    static func detailsToggleTitle(open: Bool) -> String { open ? "Hide details" : "Details" }

    var body: some View {
        if let row {
            ScrollView {
                VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
                    header(row)
                    details(row)
                    storage
                    serviceWords(row)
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

    /// Technical words, like Cleanup's Details: a person does not need them, a bug report might.
    private func serviceWords(_ row: WorktreeTableRow) -> some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Button(Self.detailsToggleTitle(open: showsDetails)) { showsDetails.toggle() }
                // A bordered button with primary words: a secondary-coloured toggle measured 3.84:1 in light (design 4.9).
                .buttonStyle(.bordered).controlSize(.small).uiPointer()
                .accessibilityLabel(showsDetails ? "Hide the service's own words" : "Show the service's own words")
            if showsDetails {
                Text("The service's own words for these facts:").uiExplanation()
                Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: UISpacing.betweenRows, verticalSpacing: UISpacing.betweenRows) {
                    ForEach(Self.rawLines(row), id: \.label) { d in
                        GridRow {
                            Text(d.label).font(UIType.font(.callout)).foregroundStyle(UITextColor.hint).gridColumnAlignment(.trailing)
                            Text(d.value).font(UIType.font(.callout)).textSelection(.enabled).uiWrapping()
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                }
            }
        }
    }

    private func actions(_ row: WorktreeTableRow) -> some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Button { PathActions.reveal(row.path) } label: { Label("Reveal in Finder", systemImage: "folder") }
            Button { PathActions.copy(row.path) } label: { Label("Copy Path", systemImage: "doc.on.doc") }
            // The main checkout is never removable: the header says so, and no removal control is drawn.
            if let onRemove, !row.isMainCheckout {
                // Opens the review sheet; nothing is deleted until its own confirm button.
                Button(role: .destructive) { onRemove(row.id) } label: { Label("Remove…", systemImage: "trash") }
                    .disabled(row.removeBlockedReason != nil || isWaiting)
                    .help(row.removeBlockedReason ?? (isWaiting ? Self.waitingNote : "Review what would be removed"))
                    .accessibilityLabel("Remove worktree \(row.title)…")
            }
            if let onForceRemove, !row.isMainCheckout {
                DisclosureGroup("Advanced", isExpanded: $advancedOpen) {
                    VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                        Text(Self.forceNote).uiExplanation()
                        // Previews only; the force sheet needs the exact path typed before it deletes.
                        Button(role: .destructive) { onForceRemove(row.id) } label: {
                            Label("Force remove…", systemImage: "exclamationmark.triangle")
                        }
                        .disabled(row.removeBlockedReason != nil || isWaiting || isStale)
                        .accessibilityLabel("Force remove worktree \(row.title)…")
                        if isStale, !isWaiting { Text(Self.staleForceNote).uiExplanation() }
                    }
                    .padding(.top, UISpacing.betweenRows)
                }
                .font(UIType.font(.body))
            }
            if isWaiting, row.removeBlockedReason == nil, !row.isMainCheckout, onRemove != nil || onForceRemove != nil {
                Text(Self.waitingNote).uiExplanation()
            }
        }
        .buttonStyle(.bordered)
        .controlSize(.regular)
    }
}
