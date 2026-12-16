import SwiftUI

/// The one page container of the main window: every screen (Overview, Worktrees, Space, Cleanup, Attention,
/// Launchers, Settings, and their empty, loading and "choose a repository" states) is laid out in it.
///
/// The content column uses the full width of the pane, with `UISpacing.windowInset` on all four sides, so the
/// title and the content line up on the same left and right edges on every screen, at every window width
/// (FIX-PAGE-WIDTH, owner request 2026-12-11). There is no maximum width: prose wraps at the column's width, like
/// the tables beside it. A screen never sets a width of its own for its page.
///
/// `scrolls: true` (the default) scrolls the page vertically, and the column is at least as tall as the pane so
/// a `CenteredState` centres in the space under the title (issue #479). `scrolls: false` is for a screen whose
/// content scrolls itself and fills the pane, such as the Worktrees table.
public struct ScreenPage<Content: View>: View {
    /// The padding on each side of the column.
    public static var inset: CGFloat { UISpacing.windowInset }

    /// The narrowest a non-scrolling page is ever asked to be laid out at. The real pane is at least 580 pt (the
    /// window's 860 pt minimum less the sidebar's 280 pt maximum); the floor sits under that, so it never clips.
    public static var minimumPaneWidth: CGFloat { 480 }

    private let scrolls: Bool
    private let spacing: CGFloat
    private let content: Content

    public init(scrolls: Bool = true, spacing: CGFloat = UISpacing.betweenSections, @ViewBuilder content: () -> Content) {
        self.scrolls = scrolls
        self.spacing = spacing
        self.content = content()
    }

    public var body: some View {
        if scrolls {
            GeometryReader { viewport in
                ScrollView(.vertical) {
                    column.frame(maxWidth: .infinity, minHeight: viewport.size.height, alignment: .topLeading)
                }
            }
            .pageLayoutRole(.pane)
        } else {
            // A floor under the width the pane can be asked for. The window's split view sizes this pane from its
            // answer at a near-zero width, where every line of text wraps word by word and the column answers
            // hundreds of points; the split view then laid the whole window out that tall, centred (#694's family:
            // an answer at a proposal no test asked for). It is below every width the pane really gets.
            column
                .frame(minWidth: Self.minimumPaneWidth, maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .pageLayoutRole(.pane)
        }
    }

    private var column: some View {
        VStack(alignment: .leading, spacing: spacing) { content }
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .pageLayoutRole(.column)
            .padding(Self.inset)
    }
}

/// Where a main-window page was laid out, for layout tests: the pane the page was given, the content column
/// inside its padding and the screen's body, in the window's coordinates. Nothing in the layout reads it; the
/// app never sets one (the environment default is nil).
@MainActor
public final class PageLayoutProbe {
    /// The pane the page fills; the column inside its padding; the screen's own body under the title and notices.
    public enum Role: Sendable { case pane, column, body }

    public private(set) var pane: CGRect?
    public private(set) var column: CGRect?
    public private(set) var body: CGRect?

    public init() {}

    func record(_ role: Role, _ frame: CGRect) {
        switch role {
        case .pane: pane = frame
        case .column: column = frame
        case .body: body = frame
        }
    }
}

private struct PageLayoutProbeKey: EnvironmentKey {
    static let defaultValue: PageLayoutProbe? = nil
}

extension EnvironmentValues {
    /// A test sets this to read where the page and its column were laid out.
    public var pageLayoutProbe: PageLayoutProbe? {
        get { self[PageLayoutProbeKey.self] }
        set { self[PageLayoutProbeKey.self] = newValue }
    }
}

private struct PageLayoutReporter: ViewModifier {
    @Environment(\.pageLayoutProbe) private var probe
    let role: PageLayoutProbe.Role

    func body(content: Content) -> some View {
        // The column and body move in global coordinates on every scroll step. Only layout tests
        // need those updates, so skip observation itself when no probe is listening.
        if let probe {
            content.onGeometryChange(for: CGRect.self, of: { $0.frame(in: .global) }) { probe.record(role, $0) }
        } else {
            content
        }
    }
}

extension View {
    /// Reports this view's frame to the environment's `PageLayoutProbe`, if a test set one.
    public func pageLayoutRole(_ role: PageLayoutProbe.Role) -> some View {
        modifier(PageLayoutReporter(role: role))
    }
}
