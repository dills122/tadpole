import AppKit
import SwiftUI
import TadpoleClient
import TadpoleRepos
import TadpoleSettings
import TadpoleUI

/// The menu bar popover: a summary and four actions (item UI-2, docs/design/app-ui.md 4.6.1).
/// It shows what the service says and sends the person to the window for everything else: a row
/// opens that repository there, "Review" opens Attention, "Review cleanup" opens Cleanup. It has
/// no screen or dialog of its own. It fits a repository prefix under measured chrome, with a
/// bounded scrolling fallback when the notices cannot fit above its actions.
public struct MenuBarContentView: View {
    let model: AppModel
    /// The screen height the popover may use; nil reads its hosting window's screen. Render
    /// tests pass a short screen to draw the row cap.
    let usableScreenHeight: CGFloat?
    @State private var presentationScreenHeight: CGFloat?
    @State private var showsActionErrorDetails = false
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.windowLifecycle) private var lifecycle
    @Environment(\.openWindow) private var openWindow

    public init(model: AppModel, usableScreenHeight: CGFloat? = nil) {
        self.model = model
        self.usableScreenHeight = usableScreenHeight
    }

    /// Width of the menu bar window.
    static let width: CGFloat = PopoverLayout.width
    /// Space above and below a divider between two groups.
    static let groupGap: CGFloat = UISpacing.scale[2]

    private var summary: PopoverSummary {
        PopoverSummary.make(
            connected: model.connection.isConnected, status: model.status, repos: model.repos.presentation,
            hasLoaded: model.repos.hasLoaded, loadError: model.repos.loadError,
            repositoryLimit: .max)
    }

    private var heightBudget: CGFloat {
        PopoverLayout.heightBudget(usableScreenHeight: usableScreenHeight ?? presentationScreenHeight ?? .infinity)
    }

    // MARK: Opening the window

    /// Opens the window on `section` (or where it was), or on a repository. The popover closes. With a sheet up in the window
    /// the window only comes forward: its screen and its sheet stay (swift audit W1). `mayNavigate` is read now unless the
    /// caller read it before opening a sheet itself.
    private func openInWindow(_ section: MainSection?, repoId: String? = nil, mayNavigate: Bool? = nil) {
        let navigates = mayNavigate ?? model.mayNavigate
        guard let lifecycle else {
            guard navigates else { return }
            if let repoId { model.navigateToRepository(repoId, section: section ?? .worktrees) }
            else if let section { model.navigate(to: section) }
            return
        }
        // The popover is the key window now; remember it so it can be hidden.
        let popover = NSApp.keyWindow
        let open = openWindow
        Task {
            await TadpoleWindow.show(
                model: model, lifecycle: lifecycle, section: section, repoId: repoId, navigates: navigates, popover: popover) {
                open(id: MainWindowMetrics.windowID)
            }
        }
    }

    /// "Review cleanup": one repository opens on its cleanup; several open the chooser (issue #724). The model picks the
    /// screen first, and changes nothing while a sheet is up in the window; the window then only comes forward.
    private func reviewCleanup() {
        model.reviewCleanupFromPopover()
        openInWindow(nil)
    }

    // MARK: Body

    public var body: some View {
        let summary = self.summary
        let counts = repositoryCounts(summary)
        BoundedColumn(maxHeight: max(0, heightBudget - 2 * UISpacing.popoverInset), scrollsContent: false) {
            chrome(summary).padding(.bottom, Self.groupGap).reportsFrame("popover-chrome")
        } content: {
            ViewThatFits(in: .vertical) {
                ForEach(counts, id: \.self) { count in
                    repositories(summary.repositoryPrefix(count))
                        .fixedSize(horizontal: false, vertical: true)
                }
                // Even one row and More may not fit with the refresh-failed notice.
                BoundedScroll(maxHeight: heightBudget) {
                    repositories(summary.repositoryPrefix(1))
                }
            }
        } footer: {
            footer(summary).reportsFrame("popover-footer")
        }
        .padding(UISpacing.popoverInset)
        .frame(width: Self.width)
        // The height is the content's own under the budget above, whatever the host proposes. The
        // menu bar panel takes its minimum size from a zero-height proposal; without this the
        // budgeted column answered 0 there and the popover opened as a blank 32 pt panel.
        .fixedSize(horizontal: false, vertical: true)
        .background(PopoverScreenReader { presentationScreenHeight = $0 })
        .onChange(of: model.actionError) { _, error in
            if error == nil { showsActionErrorDetails = false }
        }
    }

    /// The ordinary chrome and 48 pt row minimum bound the candidates we need to construct.
    /// The final choice measures the actual banners, attention card, wrapped facts and More row.
    private func repositoryCounts(_ summary: PopoverSummary) -> [Int] {
        guard case .rows(let rows, _) = summary.body, !rows.isEmpty else { return [0] }
        let upper = PopoverLayout.rows(total: rows.count,
            usableScreenHeight: heightBudget + PopoverLayout.screenMargin).shown
        return Array((1...upper).reversed())
    }

    private func chrome(_ summary: PopoverSummary) -> some View {
        VStack(alignment: .leading, spacing: Self.groupGap) {
            header(summary)
            if let banner = model.banner {
                ConnectionBannerView(banner: banner) { model.perform($0) }
            }
            if let error = model.actionError {
                InlineBanner(tone: .critical, message: error, details: model.actionErrorDetails,
                             showsDetails: $showsActionErrorDetails)
                    .reportsFrame("popover-banner-action-error")
            }
            // One line while an update concerns the person, the footer's words and its one button (#909). It replaces the
            // held-update banner: S6 "Updates after the current work finishes" says the same.
            if model.updateStatus.presentation.popoverLine {
                UpdatePopoverLine(model: model.updateStatus) { openInWindow(model.section) }
                    .reportsFrame("popover-update-line")
            } else if let held = model.updateHeldNotice {
                InlineBanner(tone: .neutral, message: held)
                    .reportsFrame("popover-banner-held-update")
            }
            if let card = summary.attention {
                AttentionCardView(card: card) { openInWindow(.attention) }
            }
        }
    }

    private func footer(_ summary: PopoverSummary) -> some View {
        VStack(spacing: Self.groupGap) {
            Divider()
            actions(summary)
        }
        .padding(.top, Self.groupGap)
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
                HStack(spacing: UISpacing.scale[0]) {
                    Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).accessibilityHidden(true)
                    Text(state).foregroundStyle(.primary)
                }
                .font(UIType.font(.callout))
            }
        }
        .frame(minHeight: 44)
        .accessibilityElement(children: .combine)
        .accessibilityValue(model.status.map { StatusSummary.counts(repos: $0.counts.repos, worktrees: $0.counts.worktrees) } ?? "")
    }

    @ViewBuilder private func repositories(_ summary: PopoverSummary) -> some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Text("Repositories")
                .font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint)
                .textCase(.uppercase)
                .accessibilityAddTraits(.isHeader)
            if let refreshError = summary.refreshError {
                RefreshFailedBanner(refreshError)
                    .reportsFrame("popover-banner-refresh-failed")
            }
            switch summary.body {
            case .serviceDown:
                Text(PopoverSummary.serviceDownNote).popoverSentence()
            case .loading:
                HStack(spacing: UISpacing.betweenRows) {
                    ProgressView().controlSize(.small)
                    Text("Reading repositories…").font(UIType.font(.body)).foregroundStyle(UITextColor.content)
                }
            case .failed(let error):
                RefreshFailedBanner(error)
            case .empty:
                // Centred in the popover's width; the popover is as tall as its content, so no vertical centring.
                CenteredState(fillsHeight: false) {
                    VStack(spacing: UISpacing.betweenRows) {
                        Text("No repositories yet").font(UIType.font(.headline))
                        Text("Enroll a repository to start managing its worktrees.").popoverSentence()
                            .multilineTextAlignment(.center)
                        Button("Enroll Repository…") {
                            // Whether the window may change screen is read before the sheet this click opens.
                            let navigates = model.mayNavigate
                            model.startEnroll()
                            openInWindow(.overview, mayNavigate: navigates)
                        }
                            // Off while a sheet is up in the window: one sheet at a time (#670).
                            .disabled(!model.mayOpen(.repoDialog))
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
            // Through the quit guard: a plain terminate is dropped while a sheet is open in the window.
            UIActionRow("Quit Tadpole", symbol: "power", tint: .secondary, hint: "⌘Q") {
                QuitRequest.shared.request(source: .popover)
            }
            .keyboardShortcut("q")
        }
    }
}

/// Reads only the screen containing this popover, including when macOS moves it to another display.
private struct PopoverScreenReader: NSViewRepresentable {
    let changed: (CGFloat) -> Void

    func makeNSView(context: Context) -> Probe { Probe(changed: changed) }
    func updateNSView(_ view: Probe, context: Context) { view.changed = changed }
    static func dismantleNSView(_ view: Probe, coordinator: ()) {
        NotificationCenter.default.removeObserver(view)
    }

    final class Probe: NSView {
        var changed: (CGFloat) -> Void
        init(changed: @escaping (CGFloat) -> Void) { self.changed = changed; super.init(frame: .zero) }
        required init?(coder: NSCoder) { nil }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            NotificationCenter.default.removeObserver(self)
            guard let window else { return }
            NotificationCenter.default.addObserver(self, selector: #selector(screenChanged(_:)),
                name: NSWindow.didChangeScreenNotification, object: window)
            NotificationCenter.default.addObserver(self, selector: #selector(screenChanged(_:)),
                name: NSApplication.didChangeScreenParametersNotification, object: nil)
            screenChanged()
        }

        @objc private func screenChanged(_ notification: Notification? = nil) {
            // Defer the state write until after the current SwiftUI layout/update has finished.
            Task { @MainActor [weak self] in
                guard let self, let height = window?.screen?.visibleFrame.height else { return }
                changed(height)
            }
        }
    }
}

/// A sentence the person reads in the popover: callout size in the primary colour. The system's
/// secondary colour measured about 3:1 in light offscreen, under the 4.5:1 floor (design 4.9), so
/// grey is kept for labels and hints only (docs/usability/popover-readability).
private extension View {
    func popoverSentence() -> some View {
        font(UIType.font(.callout))
            .foregroundStyle(.primary)
            .uiWrapping()
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// Reports this view's frame under `key` (`UIRowFramesKey`), so the layout tests can check that
    /// a row's text is drawn whole. Nothing in the app reads it.
    func reportsFrame(_ key: String) -> some View {
        background(GeometryReader { proxy in
            Color.clear.preference(key: UIRowFramesKey.self, value: [key: proxy.frame(in: .global)])
        })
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
                ForEach(Array(card.lines.enumerated()), id: \.offset) { index, line in
                    VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                        Text(line).font(UIType.font(.body).weight(.medium)).uiWrapping()
                        // Under the line it explains, not under the whole card.
                        if index == card.noteFollowsLine, let note = card.note { Text(note).popoverSentence() }
                    }
                }
                Button("Review", action: onReview)
                    .accessibilityHint("Opens Needs attention in the window")
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(UISpacing.scale[2])
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.orange.opacity(UIShape.tintOpacity), in: RoundedRectangle(cornerRadius: UIShape.cardRadius))
        .accessibilityElement(children: .contain)
    }
}

/// One repository: the name on its own line; under it a chip if something needs a look, the
/// worktree count, the free space and, when it fits whole, the disk.
struct PopoverRepoRow: View {
    let row: PopoverSummary.Row
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(alignment: .center, spacing: UISpacing.betweenRows) {
                VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                    // The name has the whole width, so a long one is not cut to make room for a chip.
                    Text(row.name).font(UIType.font(.body).weight(.medium)).uiPathLine()
                        .reportsFrame("popover-row-name:\(row.id)")
                    HStack(alignment: .center, spacing: UISpacing.betweenRows) {
                        if let chip = row.chip { StatusView(chip) }
                        // The count and free space always in full; the disk only when it fits whole.
                        // If even the short line has no room, it wraps rather than being cut.
                        ViewThatFits(in: .horizontal) {
                            Text(row.factsWithDisk).reportsFrame("popover-row-facts:\(row.id)")
                            Text(row.facts).uiWrapping().reportsFrame("popover-row-facts:\(row.id)")
                        }
                        .font(UIType.font(.callout))
                        .foregroundStyle(.primary)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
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
        .help(row.tooltip)
        .accessibilityLabel(row.name)
        .accessibilityValue(row.accessibilityValue)
        .accessibilityHint("Opens this repository in the window")
    }
}
