import SwiftUI

/// Proposes a definite height even when a self-sizing hosting view asks for the ideal size.
/// Unlike a max-height frame alone, the proposal reaches ViewThatFits before it chooses a child.
struct HeightBudgetLayout: Layout {
    let maxHeight: CGFloat
    /// A zero-height proposal is answered like a nil one: the ideal height, capped at `maxHeight`. AppKit takes a hosted
    /// window's minimum content size from a zero proposal; answering 0 there opened the menu-bar popover as a blank
    /// panel (#692) and left every sheet's minimum at 0 pt (#691). A scroll area that may shrink keeps `false`.
    let zeroProposalIsIdeal: Bool
    init(maxHeight: CGFloat, zeroProposalIsIdeal: Bool = false) {
        self.maxHeight = maxHeight
        self.zeroProposalIsIdeal = zeroProposalIsIdeal
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let child = subviews.first else { return .zero }
        let proposed = zeroProposalIsIdeal && proposal.height == 0 ? nil : proposal.height
        let height = max(0, min(maxHeight, proposed ?? maxHeight))
        let size = child.sizeThatFits(ProposedViewSize(width: proposal.width, height: height))
        return CGSize(width: size.width, height: min(height, size.height))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, anchor: .topLeading, proposal: ProposedViewSize(bounds.size))
    }
}

/// Measures the actual header and footer at the available width, then scrolls the body in what
/// remains. Content that already fits its own variants can pass `scrollsContent: false`. If the
/// chrome itself cannot fit, the whole column scrolls so every control is reachable.
/// Controls whose state must survive switching arrangements should receive state owned above
/// this container, such as an InlineBanner disclosure binding.
public struct BoundedColumn<Header: View, Content: View, Footer: View>: View {
    private let maxHeight: CGFloat
    private let scrollsContent: Bool
    private let header: Header
    private let content: Content
    private let footer: Footer

    public init(maxHeight: CGFloat, scrollsContent: Bool = true, @ViewBuilder header: () -> Header,
                @ViewBuilder content: () -> Content, @ViewBuilder footer: () -> Footer) {
        self.maxHeight = maxHeight
        self.scrollsContent = scrollsContent
        self.header = header()
        self.content = content()
        self.footer = footer()
    }

    public var body: some View {
        // Its minimum is its ideal: a column of title, body and buttons is never shown as insets only (#691).
        HeightBudgetLayout(maxHeight: maxHeight, zeroProposalIsIdeal: true) {
            ViewThatFits(in: .vertical) {
                ColumnLayout(maxHeight: maxHeight) {
                    header
                    if scrollsContent {
                        BoundedScroll(maxHeight: maxHeight) { content }
                    } else {
                        content
                    }
                    footer
                }
                BoundedScroll(maxHeight: maxHeight) {
                    VStack(alignment: .leading, spacing: 0) { header; content; footer }
                }
            }
        }
    }
}

private struct ColumnLayout: Layout {
    let maxHeight: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard subviews.count == 3 else { return .zero }
        let natural = ProposedViewSize(width: proposal.width, height: nil)
        let header = subviews[0].sizeThatFits(natural)
        let footer = subviews[2].sizeThatFits(natural)
        let chrome = header.height + footer.height
        let budget = min(maxHeight, proposal.height ?? maxHeight)
        // Keep a useful body viewport; report overflow to ViewThatFits if chrome takes it all.
        let room = max(44, budget - chrome)
        let content = subviews[1].sizeThatFits(ProposedViewSize(width: proposal.width, height: room))
        return CGSize(width: max(header.width, content.width, footer.width), height: chrome + content.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard subviews.count == 3 else { return }
        let natural = ProposedViewSize(width: bounds.width, height: nil)
        let header = subviews[0].sizeThatFits(natural).height
        let footer = subviews[2].sizeThatFits(natural).height
        subviews[0].place(at: bounds.origin, anchor: .topLeading,
                          proposal: ProposedViewSize(width: bounds.width, height: header))
        subviews[1].place(at: CGPoint(x: bounds.minX, y: bounds.minY + header), anchor: .topLeading,
                          proposal: ProposedViewSize(width: bounds.width, height: max(0, bounds.height - header - footer)))
        subviews[2].place(at: CGPoint(x: bounds.minX, y: bounds.maxY - footer), anchor: .topLeading,
                          proposal: ProposedViewSize(width: bounds.width, height: footer))
    }
}
