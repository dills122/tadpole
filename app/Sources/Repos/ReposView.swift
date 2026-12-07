import SwiftUI
import TreepoolClient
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

    /// `onSelect` receives a repository id when its row is clicked. Nil leaves rows inert.
    ///
    /// `onEnroll` and `onRowRequest` hand the enroll button and the row menu to the caller,
    /// which is how the menu bar window uses the full dialogs (`TreepoolEnroll`, which this
    /// target cannot import). Left nil, the view keeps its own inline confirmations.
    public init(
        model: ReposModel, onSelect: ((String) -> Void)? = nil,
        onEnroll: (() -> Void)? = nil, onRowRequest: ((RepoActionKind, String) -> Void)? = nil
    ) {
        self.model = model
        self.onSelect = onSelect
        self.onEnroll = onEnroll
        self.onRowRequest = onRowRequest
    }

    @State private var enrolling = false
    @State private var enrollPath = ""

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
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
                    Label("Working…", systemImage: "hourglass").font(.caption).foregroundStyle(.secondary)
                }
                enrollControls
            }
            ReposListView(
                presentation: model.presentation, hasLoaded: model.hasLoaded, loadError: model.loadError,
                onSelect: onSelect,
                onRowAction: model.canAct
                    ? (onRowRequest ?? { kind, id in model.request(kind, repoId: id) }) : nil)
        }
    }

    @ViewBuilder private var enrollControls: some View {
        if model.canAct, let onEnroll {
            Button(action: onEnroll) { Label("Enroll a repository…", systemImage: "plus") }
                .buttonStyle(.link)
        } else if model.canAct {
            if enrolling {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Path of a Git repository").font(.caption).foregroundStyle(.secondary)
                    TextField("/Users/you/code/project", text: $enrollPath)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit(submitEnroll)
                    HStack {
                        Button("Choose folder…", action: chooseFolder)
                        Spacer()
                        Button("Cancel") { enrolling = false; enrollPath = "" }
                        Button("Continue", action: submitEnroll)
                            .disabled(EnrollPath.normalized(enrollPath) == nil)
                    }
                }
            } else {
                Button { enrolling = true } label: { Label("Enroll a repository…", systemImage: "plus") }
                    .buttonStyle(.link)
            }
        }
    }

    private func submitEnroll() {
        guard let path = EnrollPath.normalized(enrollPath) else { return }
        model.request(.enroll(path: path))
        enrolling = false
        enrollPath = ""
    }

    private func chooseFolder() {
        #if canImport(AppKit)
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.prompt = "Choose"
        panel.message = "Choose a folder inside a Git repository."
        if panel.runModal() == .OK, let url = panel.url { enrollPath = url.path }
        #endif
    }
}

/// Turns what the user typed into an absolute path, or nil when it cannot be one. The
/// daemon refuses relative paths, so the app asks for an absolute one instead of guessing.
public enum EnrollPath {
    public static func normalized(_ raw: String, home: String = NSHomeDirectory()) -> String? {
        var text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if text == "~" { text = home } else if text.hasPrefix("~/") { text = home + String(text.dropFirst(1)) }
        guard text.hasPrefix("/"), text.count > 1 else { return nil }
        return URL(fileURLWithPath: text).standardizedFileURL.path
    }
}

/// The pure view over a presentation, so a render test needs no model or daemon.
public struct ReposListView: View {
    let presentation: ReposPresentation
    let hasLoaded: Bool
    let loadError: String?
    let onSelect: ((String) -> Void)?
    let onRowAction: ((RepoActionKind, String) -> Void)?

    public init(
        presentation: ReposPresentation, hasLoaded: Bool = true, loadError: String? = nil,
        onSelect: ((String) -> Void)? = nil, onRowAction: ((RepoActionKind, String) -> Void)? = nil
    ) {
        self.presentation = presentation
        self.hasLoaded = hasLoaded
        self.loadError = loadError
        self.onSelect = onSelect
        self.onRowAction = onRowAction
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let loadError {
                Label("Could not refresh: \(loadError)", systemImage: "exclamationmark.triangle")
                    .font(.caption).foregroundStyle(.orange)
            }
            if !hasLoaded {
                Text("Loading repositories").foregroundStyle(.secondary)
            } else if presentation.isEmpty {
                Text("No repositories yet. Enroll one to start managing its worktrees.").foregroundStyle(.secondary)
            } else {
                ForEach(presentation.groups) { group in VolumeGroupView(group: group, onSelect: onSelect, onRowAction: onRowAction) }
            }
        }
    }
}

struct VolumeGroupView: View {
    let group: ReposPresentation.VolumeGroup
    let onSelect: ((String) -> Void)?
    let onRowAction: ((RepoActionKind, String) -> Void)?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Image(systemName: group.online ? "externaldrive" : "externaldrive.badge.xmark")
                Text(group.title).font(.subheadline.bold())
                Text(group.freeSpace).font(.caption).foregroundStyle(.secondary)
                if let note = group.note { Text(note).font(.caption).foregroundStyle(.orange) }
                if group.hasAttention { AttentionDot() }
            }
            ForEach(group.rows) { row in RepoRowView(row: row, onSelect: onSelect, onRowAction: onRowAction) }
        }
    }
}

struct RepoRowView: View {
    let row: ReposPresentation.RepoRow
    let onSelect: ((String) -> Void)?
    let onRowAction: ((RepoActionKind, String) -> Void)?

    var body: some View {
        HStack(alignment: .top, spacing: 4) {
            if let onSelect {
                Button { onSelect(row.id) } label: {
                    HStack {
                        content
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.right").foregroundStyle(.secondary)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            } else {
                content
                Spacer(minLength: 0)
            }
            if let onRowAction { actionsMenu(onRowAction) }
        }
    }

    private func actionsMenu(_ perform: @escaping (RepoActionKind, String) -> Void) -> some View {
        Menu {
            if row.management == .enabled {
                Button("Pause…") { perform(.pause, row.id) }
            } else {
                Button("Resume…") { perform(.resume, row.id) }
            }
            Divider()
            Button("Remove from Tadpole…") { perform(.remove, row.id) }
        } label: {
            Image(systemName: "ellipsis.circle")
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .accessibilityLabel("Actions for \(row.name)")
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                Text(row.name).font(.body.weight(.medium))
                Text(row.managementLabel)
                    .font(.caption2)
                    .padding(.horizontal, 5)
                    .background(row.management == .enabled ? Color.green.opacity(0.18) : Color.gray.opacity(0.25),
                                in: Capsule())
                if let note = row.availabilityNote { Text(note).font(.caption).foregroundStyle(.orange) }
                if row.hasAttention { AttentionDot() }
            }
            Text(row.path).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            Text(row.worktreesText).font(.caption)
            if !row.coverageChips.isEmpty {
                Text(row.coverageChips.joined(separator: " · "))
                    .font(.caption).foregroundStyle(row.hasMissed ? .red : .secondary)
            }
            if !row.cleanupChips.isEmpty {
                Text(row.cleanupChips.joined(separator: " · ")).font(.caption).foregroundStyle(.secondary)
            }
        }
        .padding(.leading, 18)
        .accessibilityElement(children: .combine)
    }
}

struct AttentionDot: View {
    var body: some View {
        Image(systemName: "circle.fill").font(.system(size: 7)).foregroundStyle(.red)
            .accessibilityLabel("Needs attention")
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
        VStack(alignment: .leading, spacing: 6) {
            Text(confirmation.title).font(.headline)
            ForEach(confirmation.does, id: \.self) { Text($0).font(.caption) }
            ForEach(confirmation.doesNot, id: \.self) {
                Label($0, systemImage: "checkmark.shield").font(.caption).foregroundStyle(.secondary)
            }
            HStack {
                Spacer()
                Button("Cancel", action: onCancel).keyboardShortcut(.cancelAction)
                Button(confirmation.confirmLabel, action: onConfirm).keyboardShortcut(.defaultAction)
            }
        }
        .padding(10)
        .background(Color.accentColor.opacity(0.10), in: RoundedRectangle(cornerRadius: 8))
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
        HStack(alignment: .top, spacing: 6) {
            Image(systemName: outcome.isFailure ? "xmark.octagon" : "checkmark.circle")
                .foregroundStyle(outcome.isFailure ? Color.red : Color.green)
            Text(outcome.message).font(.caption)
            Spacer(minLength: 0)
            Button { onDismiss() } label: { Image(systemName: "xmark") }
                .buttonStyle(.plain).accessibilityLabel("Dismiss")
        }
        .padding(8)
        .background((outcome.isFailure ? Color.red : Color.green).opacity(0.10), in: RoundedRectangle(cornerRadius: 8))
    }
}
