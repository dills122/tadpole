import SwiftUI
import TreepoolClient
import TreepoolUI

/// A repository's worktrees: compact rows, each expandable for paths, coverage, local
/// changes, merge status and activity. Read only; inspect, remove and force remove
/// arrive with 3.4 and 5.5.
public struct WorktreesView: View {
    let model: WorktreesModel
    let onRemove: ((String) -> Void)?
    let onForceRemove: ((String) -> Void)?

    /// `onRemove` and `onForceRemove` receive a worktree id when their button is pressed. Nil
    /// shows no button. The caller owns the confirmation; this view never removes anything.
    public init(
        model: WorktreesModel, onRemove: ((String) -> Void)? = nil, onForceRemove: ((String) -> Void)? = nil
    ) {
        self.model = model
        self.onRemove = onRemove
        self.onForceRemove = onForceRemove
    }

    public var body: some View {
        WorktreesListView(
            presentation: model.presentation, hasLoaded: model.hasLoaded, loadError: model.loadError,
            onRemove: onRemove, onForceRemove: onForceRemove)
    }
}

/// The pure view over a presentation, so a render test needs no model or daemon.
public struct WorktreesListView: View {
    let presentation: WorktreesPresentation
    let hasLoaded: Bool
    let loadError: String?
    let onRemove: ((String) -> Void)?
    let onForceRemove: ((String) -> Void)?

    public init(
        presentation: WorktreesPresentation, hasLoaded: Bool = true, loadError: String? = nil,
        onRemove: ((String) -> Void)? = nil, onForceRemove: ((String) -> Void)? = nil
    ) {
        self.presentation = presentation
        self.hasLoaded = hasLoaded
        self.loadError = loadError
        self.onRemove = onRemove
        self.onForceRemove = onForceRemove
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
            if let loadError {
                InlineBanner(tone: .caution, message: "Could not refresh: \(loadError)")
                    .padding(.bottom, UISpacing.betweenRows)
            }
            if !hasLoaded {
                HStack(spacing: UISpacing.betweenRows) {
                    ProgressView().controlSize(.small)
                    Text("Loading worktrees").font(UIType.font(.body)).foregroundStyle(.secondary)
                }
            } else if presentation.rows.isEmpty {
                Text("No worktrees").font(UIType.font(.body)).foregroundStyle(.secondary)
            } else {
                ForEach(presentation.rows) { row in WorktreeRowView(row: row, onRemove: onRemove, onForceRemove: onForceRemove) }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// One worktree: name and kind on the first line, state chips on the second, one size line on the
/// third, and a disclosure chevron on the trailing edge. The whole row opens and closes the
/// details. Healthy and neutral states are plain secondary text; chips are for what needs a look
/// (docs/design/app-ui.md 4.4).
struct WorktreeRowView: View {
    let row: WorktreesPresentation.Row
    let onRemove: ((String) -> Void)?
    let onForceRemove: ((String) -> Void)?
    @State private var expanded: Bool

    init(row: WorktreesPresentation.Row, onRemove: ((String) -> Void)?, onForceRemove: ((String) -> Void)?,
         startsExpanded: Bool = false) {
        self.row = row
        self.onRemove = onRemove
        self.onForceRemove = onForceRemove
        self._expanded = State(initialValue: startsExpanded)
    }

    private var statuses: [StatusDescriptor] {
        var out = [
            StatusMapping.coverage(row.coverageState, kind: row.kind, pendingReason: row.pendingReason),
            StatusMapping.localChanges(row.changesState),
            StatusMapping.cleanup(row.cleanupGroup),
        ]
        if let presence = StatusMapping.presence(row.presence) { out.append(presence) }
        return out
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button { expanded.toggle() } label: {
                HStack(alignment: .top, spacing: UISpacing.betweenRows) {
                    VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                            Text(row.title).font(UIType.font(.body).weight(.medium)).uiPathLine()
                            Text(row.kindLabel).font(UIType.font(.subheadline)).foregroundStyle(.secondary).fixedSize()
                            if row.isProtected {
                                Image(systemName: "lock.fill").font(UIType.font(.subheadline)).foregroundStyle(.secondary)
                                    .accessibilityLabel("Protected")
                            }
                        }
                        UIFlowLayout {
                            ForEach(Array(statuses.enumerated()), id: \.offset) { _, d in StatusView(d) }
                        }
                        Text(row.sizeText).font(UIType.font(.callout)).foregroundStyle(.secondary).uiWrapping()
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    Image(systemName: "chevron.right")
                        .font(UIType.font(.subheadline).weight(.semibold))
                        .foregroundStyle(.tertiary)
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                        .frame(width: UIShape.iconColumn, height: UIShape.minimumHitTarget)
                        .accessibilityHidden(true)
                }
                .padding(UISpacing.betweenRows)
                .contentShape(Rectangle())
            }
            .buttonStyle(UIRowButtonStyle())
            .accessibilityLabel(row.title)
            // The chips and the size are children of this button, so a label alone would hide them:
            // VoiceOver reads the state words, then the size, then whether the details are open.
            .accessibilityValue(Self.spokenValue(
                kind: row.kindLabel, isProtected: row.isProtected, statuses: statuses, sizeText: row.sizeText, expanded: expanded))
            .accessibilityHint("Shows or hides the details")
            if expanded { details }
        }
        .uiRowOutset()
    }

    /// "linked, Protected, Not covered, Clean, Needs review, 3.6 GB reclaimable, ..., Collapsed".
    static func spokenValue(kind: String = "", isProtected: Bool = false, statuses: [StatusDescriptor],
                            sizeText: String, expanded: Bool) -> String {
        ([kind].filter { !$0.isEmpty } + (isProtected ? ["Protected"] : []) + statuses.map(\.accessibilityLabel)
            + [sizeText, expanded ? "Expanded" : "Collapsed"]).joined(separator: ", ")
    }

    private static let monospacedLabels: Set<String> = ["path", "branch", "head"]

    private var details: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: UISpacing.betweenRows, verticalSpacing: UISpacing.scale[0]) {
                ForEach(row.details, id: \.label) { d in
                    GridRow {
                        Text(d.label).font(UIType.font(.callout)).foregroundStyle(.secondary)
                            .gridColumnAlignment(.trailing)
                        Text(d.value)
                            .font(UIType.font(Self.monospacedLabels.contains(d.label) ? .path : .callout))
                            .textSelection(.enabled).uiWrapping()
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
            if onRemove != nil || onForceRemove != nil {
                HStack(spacing: UISpacing.betweenRows) {
                    if let onRemove {
                        // Opens the review dialog; nothing is deleted until its own confirm button.
                        Button("Remove this worktree…", role: .destructive) { onRemove(row.id) }
                            .accessibilityLabel("Remove worktree \(row.title)…")
                    }
                    if let onForceRemove {
                        // Previews only; the force dialog needs the exact path typed before it deletes.
                        Button("Force remove…", role: .destructive) { onForceRemove(row.id) }
                            .accessibilityLabel("Force remove worktree \(row.title)…")
                    }
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
            }
        }
        .padding(.horizontal, UISpacing.betweenRows)
        .padding(.bottom, UISpacing.scale[2])
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
