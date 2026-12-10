import AppKit
import SwiftUI
import TadpoleClient
import TadpoleRepos
import TadpoleUI

/// The menu bar popover: a summary and four actions (item UI-2, docs/design/app-ui.md 4.6.1).
/// It shows what the service says and sends the person to the window for everything else: a row
/// opens that repository there, "Review" opens Attention, "Review cleanup" opens Cleanup. It has
/// no screen, dialog or scroll area of its own, so its height is its content's and it is never
/// cut at the foot.
public struct MenuBarContentView: View {
    let model: AppModel
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.windowLifecycle) private var lifecycle
    @Environment(\.openWindow) private var openWindow

    public init(model: AppModel) { self.model = model }

    /// Width of the menu bar window.
    static let width: CGFloat = PopoverLayout.width
    /// Space above and below a divider between two groups.
    static let groupGap: CGFloat = UISpacing.scale[2]

    private var summary: PopoverSummary {
        PopoverSummary.make(
            connected: model.connection.isConnected, status: model.status, repos: model.repos.presentation,
            hasLoaded: model.repos.hasLoaded, loadError: model.repos.loadError,
            usableScreenHeight: NSScreen.main?.visibleFrame.height ?? .infinity)
    }

    // MARK: Opening the window

    /// Opens the window on `section` (or where it was), or on a repository. The popover closes.
    private func openInWindow(_ section: MainSection?, repoId: String? = nil) {
        if let repoId { model.navigateToRepository(repoId, section: section ?? .worktrees) }
        guard let lifecycle else {
            if repoId == nil, let section { model.navigate(to: section) }
            return
        }
        // The popover is the key window now; remember it so it can be hidden.
        let popover = NSApp.keyWindow
        let open = openWindow
        Task {
            await TadpoleWindow.show(
                model: model, lifecycle: lifecycle, section: repoId == nil ? section : nil, popover: popover) {
                open(id: MainWindowMetrics.windowID)
            }
        }
    }

    /// "Review cleanup": one repository opens on its cleanup; several open the chooser.
    private func reviewCleanup() {
        let rows = model.repos.presentation.groups.flatMap(\.rows)
        if rows.count == 1, let only = rows.first {
            openInWindow(.cleanup, repoId: only.id)
        } else {
            openInWindow(.cleanup)
        }
    }

    // MARK: Body

    public var body: some View {
        let summary = self.summary
        VStack(alignment: .leading, spacing: Self.groupGap) {
            header(summary)
            if let banner = model.banner {
                ConnectionBannerView(banner: banner) { model.perform($0) }
            }
            if let error = model.actionError {
                InlineBanner(tone: .critical, message: error, details: model.actionErrorDetails)
            }
            if let held = model.updateHeldNotice {
                InlineBanner(tone: .neutral, message: held)
            }
            if let card = summary.attention {
                AttentionCardView(card: card) { openInWindow(.attention) }
            }
            repositories(summary)
            Divider()
            actions(summary)
        }
        .padding(UISpacing.popoverInset)
        .frame(width: Self.width)
        // The height is the content's own, however its sentences wrap: nothing is cut at the foot.
        .fixedSize(horizontal: false, vertical: true)
    }

    private func header(_ summary: PopoverSummary) -> some View {
        HStack(spacing: UISpacing.betweenRows) {
            // Decorative: the title next to it names the app.
            if let mark = BrandImages.mark(for: colorScheme) {
                Image(nsImage: mark).accessibilityHidden(true)
            }
            Text("Tadpole").font(UIType.font(.title)).accessibilityAddTraits(.isHeader)
            Spacer(minLength: UISpacing.betweenRows)
            if let state = summary.serviceState {
                Text(state).font(UIType.font(.callout)).foregroundStyle(.secondary)
            }
        }
        .frame(minHeight: 44)
        .accessibilityElement(children: .combine)
        .accessibilityValue(model.status.map { StatusSummary.counts(repos: $0.counts.repos, worktrees: $0.counts.worktrees) } ?? "")
    }

    @ViewBuilder private func repositories(_ summary: PopoverSummary) -> some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Text("Repositories")
                .font(UIType.font(.subheadline)).foregroundStyle(.secondary)
                .textCase(.uppercase)
                .accessibilityAddTraits(.isHeader)
            if let refreshError = summary.refreshError {
                RefreshFailedBanner(refreshError)
            }
            switch summary.body {
            case .serviceDown:
                Text(PopoverSummary.serviceDownNote).uiExplanation()
            case .loading:
                HStack(spacing: UISpacing.betweenRows) {
                    ProgressView().controlSize(.small)
                    Text("Reading repositories…").font(UIType.font(.body)).foregroundStyle(.secondary)
                }
            case .failed(let error):
                RefreshFailedBanner(error)
            case .empty:
                // Centred in the popover's width; the popover is as tall as its content, so no vertical centring.
                CenteredState(fillsHeight: false) {
                    VStack(spacing: UISpacing.betweenRows) {
                        Text("No repositories yet").font(UIType.font(.headline))
                        Text("Enroll a repository to start managing its worktrees.").uiExplanation()
                            .multilineTextAlignment(.center)
                        Button("Enroll Repository…") { model.startEnroll(); openInWindow(.overview) }
                            .padding(.top, UISpacing.scale[0])
                    }
                }
            case .rows(let shown, let more):
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(shown) { row in
                        PopoverRepoRow(row: row) { openInWindow(nil, repoId: row.id) }
                    }
                    if more > 0 {
                        UIActionRow("\(more) more in the window", symbol: "ellipsis", tint: .secondary, chevron: true) {
                            openInWindow(.overview)
                        }
                    }
                }
            }
        }
    }

    private func actions(_ summary: PopoverSummary) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            UIActionRow("Open Tadpole", symbol: "macwindow", hint: "↩") { openInWindow(nil) }
                .keyboardShortcut(.defaultAction)
            UIActionRow(summary.reviewCleanupTitle, symbol: "trash.slash") { reviewCleanup() }
            UIActionRow("Settings…", symbol: "gearshape", hint: "⌘,") { openInWindow(.settings) }
                .keyboardShortcut(",")
            UIActionRow("Quit Tadpole", symbol: "power", tint: .secondary, hint: "⌘Q") {
                NSApplication.shared.terminate(nil)
            }
            .keyboardShortcut("q")
        }
    }
}

/// "7 worktrees in tadpole were made without Tadpole", up to three kinds, and a Review button.
struct AttentionCardView: View {
    let card: PopoverSummary.AttentionCard
    let onReview: () -> Void

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
                .frame(width: UIShape.iconColumn).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                ForEach(card.lines, id: \.self) { Text($0).font(UIType.font(.body).weight(.medium)).uiWrapping() }
                if let note = card.note { Text(note).uiExplanation() }
                Button("Review", action: onReview)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(UISpacing.scale[2])
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.orange.opacity(UIShape.tintOpacity), in: RoundedRectangle(cornerRadius: UIShape.cardRadius))
        .accessibilityElement(children: .contain)
    }
}

/// One repository: name, a chip if something needs a look, the worktree count, and its disk.
struct PopoverRepoRow: View {
    let row: PopoverSummary.Row
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(alignment: .center, spacing: UISpacing.betweenRows) {
                VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                    HStack(alignment: .center, spacing: UISpacing.betweenRows) {
                        Text(row.name).font(UIType.font(.body).weight(.medium)).uiPathLine()
                        Spacer(minLength: UISpacing.betweenRows)
                        if let chip = row.chip { StatusView(chip) }
                        Text(row.worktreesText).font(UIType.font(.callout)).foregroundStyle(.secondary).fixedSize()
                    }
                    Text(row.detail).font(UIType.font(.callout)).foregroundStyle(.secondary).uiPathLine()
                }
                Image(systemName: "chevron.right")
                    .font(UIType.font(.subheadline).weight(.semibold))
                    .foregroundStyle(.tertiary)
                    .frame(width: UIShape.iconColumn, alignment: .trailing)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, UISpacing.betweenRows)
            .padding(.vertical, UISpacing.scale[0])
            .frame(minHeight: PopoverLayout.rowHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(UIRowButtonStyle())
        .uiRowOutset()
        .accessibilityLabel(row.name)
        .accessibilityValue(([row.chip?.accessibilityLabel, row.worktreesText, row.detail].compactMap { $0 }).joined(separator: ", "))
        .accessibilityHint("Opens this repository in the window")
    }
}
