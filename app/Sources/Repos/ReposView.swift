import SwiftUI
import TadpoleClient
import TadpoleCore
import TadpoleUI
#if canImport(AppKit)
import AppKit
#endif

/// All repositories: grouped by volume, enabled or paused, free space, counts, coverage
/// and cleanup chips and an attention indicator. Rows have a menu with pause, resume and
/// remove, and the screen can enroll a repository. Every action is confirmed first, in
/// words that say what it does and does not do (see `ActionConfirmation`).
public struct ReposView: View {
    let model: ReposModel
    let onSelect: ((String) -> Void)?
    let onEnroll: (() -> Void)?
    let onRowRequest: ((RepoActionKind, String) -> Void)?
    /// False where the window's toolbar already has the Enroll button (the Overview).
    let showsEnrollRow: Bool

    /// `onSelect` receives a repository id when its row is clicked. Nil leaves rows inert.
    ///
    /// `onEnroll` and `onRowRequest` hand the enroll button and the row menu to the caller,
    /// which is how the menu bar window uses the full dialogs (`TadpoleEnroll`, which this
    /// target cannot import). Left nil, the view keeps its own inline confirmations.
    public init(
        model: ReposModel, onSelect: ((String) -> Void)? = nil,
        onEnroll: (() -> Void)? = nil, onRowRequest: ((RepoActionKind, String) -> Void)? = nil,
        showsEnrollRow: Bool = true
    ) {
        self.model = model
        self.onSelect = onSelect
        self.onEnroll = onEnroll
        self.onRowRequest = onRowRequest
        self.showsEnrollRow = showsEnrollRow
    }

    @State private var enrolling = false
    @State private var enrollPath = EnrollPath.typed("")

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            if let outcome = model.outcome {
                ActionOutcomeView(outcome: outcome, onDismiss: { model.dismissOutcome() })
            }
            if let confirmation = model.confirmation {
                ActionConfirmationView(
                    confirmation: confirmation,
                    onConfirm: { Task { await model.confirmPending() } },
                    onCancel: { model.cancelPending() })
            } else {
                if model.isPerforming {
                    Label("Working…", systemImage: "hourglass").font(UIType.font(.callout)).foregroundStyle(UITextColor.content)
                }
                enrollControls
            }
            ReposListView(
                presentation: model.presentation, hasLoaded: model.hasLoaded, loadError: model.loadError,
                loadErrorDetails: model.loadErrorDetails, onSelect: onSelect, onEnroll: model.canAct ? onEnroll : nil,
                onRowAction: model.canAct
                    ? (onRowRequest ?? { kind, id in model.request(kind, repoId: id) }) : nil,
                onRetry: { Task { await model.refresh() } })
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .updatedAt(model.lastUpdated)
    }

    @ViewBuilder private var enrollControls: some View {
        if !showsEnrollRow {
            EmptyView()
        } else if model.canAct, let onEnroll {
            UIActionRow("Enroll a repository…", symbol: "plus", action: onEnroll)
        } else if model.canAct {
            if enrolling {
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    Text("Path of a Git repository").font(UIType.font(.callout)).foregroundStyle(UITextColor.hint)
                    TextField("/Users/you/code/project", text: $enrollPath.text)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit(submitEnroll)
                    HStack(spacing: UISpacing.betweenRows) {
                        Button("Choose folder…", action: chooseFolder)
                        Spacer()
                        Button("Cancel") { enrolling = false; enrollPath = EnrollPath.typed("") }
                        Button("Continue", action: submitEnroll)
                            .disabled(!enrollPath.canSubmit)
                    }
                }
            } else {
                UIActionRow("Enroll a repository…", symbol: "plus") { enrolling = true }
            }
        }
    }

    private func submitEnroll() {
        guard let action = enrollPath.action else { return }
        model.request(action)
        enrolling = false
        enrollPath = EnrollPath.typed("")
    }

    private func chooseFolder() {
        #if canImport(AppKit)
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.prompt = "Choose"
        panel.message = "Choose a folder inside a Git repository."
        if panel.runModal() == .OK, let url = panel.url { enrollPath = .picked(url.path) }
        #endif
    }
}

/// The pure view over a presentation, so a render test needs no model or daemon.
public struct ReposListView: View {
    let presentation: ReposPresentation
    let hasLoaded: Bool
    let loadError: String?
    let loadErrorDetails: String?
    let onSelect: ((String) -> Void)?
    let onEnroll: (() -> Void)?
    let onRowAction: ((RepoActionKind, String) -> Void)?
    let onRetry: (() -> Void)?

    public init(
        presentation: ReposPresentation, hasLoaded: Bool = true, loadError: String? = nil, loadErrorDetails: String? = nil,
        onSelect: ((String) -> Void)? = nil, onEnroll: (() -> Void)? = nil,
        onRowAction: ((RepoActionKind, String) -> Void)? = nil, onRetry: (() -> Void)? = nil
    ) {
        self.presentation = presentation
        self.hasLoaded = hasLoaded
        self.loadError = loadError
        self.loadErrorDetails = loadErrorDetails
        self.onSelect = onSelect
        self.onEnroll = onEnroll
        self.onRowAction = onRowAction
        self.onRetry = onRetry
    }

    /// What the body shows: the one rule is `ListContent` in the shared kernel (issue #723; Space #669, Worktrees #526 F8).
    static func content(hasLoaded: Bool, loadError: String?, isEmpty: Bool) -> ListContent {
        ListContent.classify(hasLoaded: hasLoaded, loadError: loadError, isEmpty: isEmpty)
    }

    static func showsRefreshBanner(hasLoaded: Bool, loadError: String?) -> Bool {
        ListContent.showsRefreshBanner(hasLoaded: hasLoaded, loadError: loadError)
    }

    static func failedMessage(_ reason: String) -> String { "Could not load the repositories: \(reason)" }

    /// Control-Return on the focused card: the same menu as its "…".
    /// It opens at the card, not at the pointer (swift-audit A4).
    private func showMenu(_ id: String, _ anchor: UIRowMenu.Anchor, _ perform: @escaping (RepoActionKind, String) -> Void) {
        guard let row = presentation.groups.lazy.flatMap(\.rows).first(where: { $0.id == id }) else { return }
        UIRowMenu.popUp(UIRowMenu.make(RepoRowView.menuItems(row, perform)), at: anchor)
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            if let loadError, Self.showsRefreshBanner(hasLoaded: hasLoaded, loadError: loadError) {
                RefreshFailedBanner(loadError, details: loadErrorDetails)
            }
            switch Self.content(hasLoaded: hasLoaded, loadError: loadError, isEmpty: presentation.isEmpty) {
            case .loading:
                CenteredLoading("Loading repositories")
            case .failed(let reason):
                InlineBanner(
                    tone: .caution, message: Self.failedMessage(reason), details: loadErrorDetails,
                    actionTitle: onRetry == nil ? nil : "Retry", action: onRetry)
            case .empty:
                // docs/design/app-ui.md 4.7: the empty state, with the one button that fixes it.
                EmptyStateView(
                    symbol: "tray", title: "No repositories yet",
                    message: "Enroll a repository to start managing its worktrees.",
                    actionTitle: onEnroll == nil ? nil : "Enroll Repository…", action: onEnroll)
            case .rows:
                // The standard long list (issue #699): lazy, lean cards (the card opens on click, the "…" menu is built
                // only when clicked, no AppKit view per card), one keyboard stop. Volume groups keep a section's gap.
                UILongList(
                    "Repositories",
                    sections: presentation.groups.map { UIListSection(id: $0.id, rows: $0.rows) },
                    onActivate: onSelect, onMenu: onRowAction.map { perform in { id, anchor in showMenu(id, anchor, perform) } },
                    // What a card's builder captures, so a card is redrawn when it becomes (or stops being) actionable (Y).
                    rowInputs: [onSelect != nil, onRowAction != nil], expands: false,
                    rowHeight: .selfSizing(minimum: RepoRowView.minHeight),
                    rowSpacing: UISpacing.betweenRows, sectionSpacing: UISpacing.betweenSections - UISpacing.betweenRows
                ) { section in
                    if let group = presentation.groups.first(where: { $0.id == section.id }) { VolumeGroupHeading(group: group) }
                } row: { row, context in
                    RepoRowView(
                        row: row, isHovered: context.isHovered,
                        onSelect: onSelect.map { open in { open(row.id) } }, onRowAction: onRowAction)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// A volume's heading over its repository cards: the disk, its free space and any note.
struct VolumeGroupHeading: View {
    let group: ReposPresentation.VolumeGroup

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
            Image(systemName: group.online ? "externaldrive" : "externaldrive.badge.xmark")
                .foregroundStyle(UITextColor.hint)
                .frame(width: UIShape.iconColumn)
                .accessibilityHidden(true)
            Text(group.title).font(UIType.font(.body).weight(.semibold)).uiPathLine()
            Text(group.freeSpace).font(UIType.font(.callout)).foregroundStyle(UITextColor.content).fixedSize()
            if let note = group.note { UIToneLabel(note, symbol: "exclamationmark.triangle", tone: .caution).fixedSize() }
            if group.hasAttention { NeedsAttentionLabel() }
            Spacer(minLength: 0)
        }
        .accessibilityElement(children: .combine)
    }
}

/// The frames of a repository card, its actions menu and its chevron, by repository id and part, in
/// the window's coordinates. Layout tests read it; nothing in the app does.
struct RepoCardFramesKey: PreferenceKey {
    static let defaultValue: [String: CGRect] = [:]
    static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
        value.merge(nextValue()) { $1 }
    }
}

private extension View {
    func reportFrame(_ key: String) -> some View {
        background(GeometryReader { proxy in
            Color.clear.preference(key: RepoCardFramesKey.self, value: [key: proxy.frame(in: .global)])
        })
    }
}

extension ReposPresentation.RepoRow {
    /// What VoiceOver reads after the name: the status chips, the path, the worktree count and the
    /// coverage and cleanup counts, in the order they are drawn.
    var spokenValue: String {
        let chips = StatusMapping.repository(management: management, availability: availability).map(\.accessibilityLabel)
        return (chips + [path, worktreesText] + coverageChips + cleanupChips).joined(separator: ", ")
    }
}

/// What a repository row's coverage and cleanup counts look like, in the 4.4 vocabulary: a
/// "missed" count and a "needs review" count are worth a look (orange chips), "ready to remove"
/// is the accent chip, and everything else is a plain label (primary words). Red is for real errors, so
/// none of these is red. The words are the presentation's own.
enum RepoCountStyle {
    static func descriptor(_ text: String) -> StatusDescriptor {
        if text.hasSuffix("not covered") {
            return StatusDescriptor(text, symbol: "exclamationmark.triangle", tone: .caution, style: .chip)
        }
        if text.hasSuffix("needs review") {
            return StatusDescriptor(text, symbol: "eye", tone: .caution, style: .chip)
        }
        if text.hasSuffix("ready to remove") {
            return StatusDescriptor(text, symbol: "trash.circle", tone: .accent, style: .chip)
        }
        return StatusDescriptor(text)
    }
}

/// One repository as a card (docs/design/app-ui.md 4.6.2): its name and a chip if it is paused, moved
/// or offline, its path, then the worktree count and the counts that need a look as chips. The whole
/// card opens the repository; the `…` menu keeps Pause, Resume and Remove from Tadpole, each of which
/// opens its review sheet. The chevron is always on the trailing edge.
///
/// A lean row of the standard long list (issue #699): the list opens the card on click (and on Return), draws the
/// hover from `isHovered`, and the "…" is a drawn `UIRowMenuButton`; no AppKit view is built per card.
struct RepoRowView: View {
    let row: ReposPresentation.RepoRow
    var isHovered = false
    /// Opens the repository; nil leaves the card inert.
    let onSelect: (() -> Void)?
    let onRowAction: ((RepoActionKind, String) -> Void)?

    /// Room kept inside a selectable card, left of the chevron, for the actions menu.
    private static let menuColumn: CGFloat = UIShape.iconColumn + UISpacing.betweenRows

    var body: some View {
        cardBody
            .background(
                RoundedRectangle(cornerRadius: UIShape.cardRadius).fill(Color.primary.opacity(0.05))
            )
            .overlay(RoundedRectangle(cornerRadius: UIShape.cardRadius).strokeBorder(Color.primary.opacity(0.08)))
            .clipShape(RoundedRectangle(cornerRadius: UIShape.cardRadius))
            .reportFrame("card:\(row.id)")
    }

    @ViewBuilder private var cardBody: some View {
        if let onSelect {
            ZStack(alignment: .topTrailing) {
                HStack(alignment: .center, spacing: UISpacing.betweenRows) {
                    content.padding(.trailing, onRowAction == nil ? 0 : Self.menuColumn)
                    Image(systemName: "chevron.right")
                        .font(UIType.font(.subheadline).weight(.semibold))
                        .foregroundStyle(.tertiary)
                        .frame(width: UIShape.iconColumn, alignment: .trailing)
                        .accessibilityHidden(true)
                        .reportFrame("chevron:\(row.id)")
                }
                .padding(UISpacing.scale[2])
                .frame(minHeight: Self.minHeight)
                .contentShape(Rectangle())
                // The look of a clickable row (`UIRowButtonStyle`): a faint highlight under the pointer.
                .background(
                    RoundedRectangle(cornerRadius: UIShape.rowRadius).fill(Color.primary.opacity(isHovered ? 0.07 : 0)))
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(row.name)
                // The path, counts and chips, which a label alone would hide.
                .accessibilityValue(row.spokenValue)
                .accessibilityHint("Opens this repository")
                .accessibilityAddTraits(.isButton)
                .accessibilityAction { onSelect() }
                if let onRowAction {
                    // Top of the card, left of the chevron.
                    actionsMenu(onRowAction)
                        .padding(.top, UISpacing.scale[2])
                        .padding(.trailing, UISpacing.scale[2] + UIShape.iconColumn + UISpacing.betweenRows)
                }
            }
        } else {
            HStack(alignment: .top, spacing: UISpacing.betweenRows) {
                content
                if let onRowAction { actionsMenu(onRowAction) }
            }
            .padding(UISpacing.scale[2])
            .frame(minHeight: Self.minHeight)
        }
    }

    /// 64 pt (docs/design/app-ui.md 4.6.2).
    static let minHeight: CGFloat = 64

    /// The "…" menu: Pause or Resume, then Remove from Tadpole, each opening its review sheet.
    static func menuItems(_ row: ReposPresentation.RepoRow, _ perform: @escaping (RepoActionKind, String) -> Void) -> [UIRowMenuItem?] {
        let id = row.id
        return [
            row.management == .enabled
                ? UIRowMenuItem("Pause…") { perform(.pause, id) } : UIRowMenuItem("Resume…") { perform(.resume, id) },
            nil,
            UIRowMenuItem("Remove from Tadpole…") { perform(.remove, id) },
        ]
    }

    private func actionsMenu(_ perform: @escaping (RepoActionKind, String) -> Void) -> some View {
        UIRowMenuButton(label: "Actions for \(row.name)", help: "Pause, resume or remove this repository") {
            Self.menuItems(row, perform)
        }
        .reportFrame("menu:\(row.id)")
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
            HStack(spacing: UISpacing.betweenRows) {
                Text(row.name).font(UIType.font(.headline)).uiPathLine()
                ForEach(Array(StatusMapping.repository(management: row.management, availability: row.availability).enumerated()),
                        id: \.offset) { _, d in StatusView(d) }
            }
            Text(row.path).font(UIType.font(.path)).foregroundStyle(UITextColor.content).uiPathLine()
            // The count and the chips that need a look share one wrapping line (4.6.2).
            let counts = (row.coverageChips + row.cleanupChips).map(RepoCountStyle.descriptor)
            UIFlowLayout {
                Text(row.worktreesText).font(UIType.font(.callout)).fixedSize()
                ForEach(Array(counts.enumerated()), id: \.offset) { _, d in StatusView(d) }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

/// An orange "needs a look" marker with words, for a volume that has an attention item. Never a
/// bare dot: a coloured dot with no words explains nothing.
struct NeedsAttentionLabel: View {
    var body: some View {
        UIToneLabel("Needs attention", symbol: "exclamationmark.triangle", tone: .caution)
            .fixedSize()
    }
}

/// The confirmation, inline in the list so it cannot be lost when the menu bar window
/// closes. Shows what the action does and, separately, what it does not do.
public struct ActionConfirmationView: View {
    let confirmation: ActionConfirmation
    let onConfirm: () -> Void
    let onCancel: () -> Void

    public init(confirmation: ActionConfirmation, onConfirm: @escaping () -> Void, onCancel: @escaping () -> Void) {
        self.confirmation = confirmation
        self.onConfirm = onConfirm
        self.onCancel = onCancel
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Text(confirmation.title).font(UIType.font(.headline)).uiWrapping()
            ForEach(confirmation.does, id: \.self) { Text($0).font(UIType.font(.callout)).uiWrapping() }
            ForEach(confirmation.doesNot, id: \.self) {
                Label($0, systemImage: "checkmark.shield").font(UIType.font(.callout)).foregroundStyle(UITextColor.content).uiWrapping()
            }
            HStack(spacing: UISpacing.betweenRows) {
                Spacer()
                Button("Cancel", action: onCancel).keyboardShortcut(.cancelAction)
                // Return confirms Start managing, Pause and Resume; it never confirms a removal.
                if confirmation.isDestructive {
                    Button(confirmation.confirmLabel, action: onConfirm)
                } else {
                    Button(confirmation.confirmLabel, action: onConfirm).keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding(UISpacing.scale[2])
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.accentColor.opacity(UIShape.tintOpacity), in: RoundedRectangle(cornerRadius: UIShape.cardRadius))
        .accessibilityElement(children: .contain)
    }
}

public struct ActionOutcomeView: View {
    let outcome: RepoActionOutcome
    let onDismiss: () -> Void

    public init(outcome: RepoActionOutcome, onDismiss: @escaping () -> Void) {
        self.outcome = outcome
        self.onDismiss = onDismiss
    }

    public var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
            Image(systemName: outcome.isFailure ? "xmark.octagon" : "checkmark.circle")
                .foregroundStyle(outcome.isFailure ? Color.red : Color.green)
                .frame(width: UIShape.iconColumn)
                .accessibilityHidden(true)
            Text(outcome.message).font(UIType.font(.callout)).uiWrapping().frame(maxWidth: .infinity, alignment: .leading)
            Button { onDismiss() } label: {
                Image(systemName: "xmark").frame(width: UIShape.iconColumn, height: UIShape.iconColumn).contentShape(Rectangle())
            }
            .buttonStyle(.plain).uiPointer().help("Dismiss").accessibilityLabel("Dismiss")
        }
        .padding(UISpacing.betweenRows)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background((outcome.isFailure ? Color.red : Color.green).opacity(UIShape.tintOpacity),
                    in: RoundedRectangle(cornerRadius: UIShape.cardRadius))
    }
}
