import SwiftUI

/// A vertical scroll area that takes its content's height, up to `maxHeight`.
///
/// A bare `ScrollView` has no height of its own: it takes its content's whole height, and a
/// `frame(maxHeight:)` around it only caps what it reports, not what it paints, so a long
/// list drew over the header above it and the footer below it (owner screenshot 2026-12-08,
/// #224). Here an invisible copy of the content, capped at `maxHeight`, sets the height (the
/// window always has room for it, and no measuring pass is needed), and the real scroll
/// area is an overlay that gets exactly that size and is clipped to it.
public struct BoundedScroll<Content: View>: View {
    let maxHeight: CGFloat
    @ViewBuilder let content: () -> Content

    public init(maxHeight: CGFloat, @ViewBuilder content: @escaping () -> Content) {
        self.maxHeight = maxHeight
        self.content = content
    }

    public var body: some View {
        HeightBudgetLayout(maxHeight: maxHeight) {
            content()
                .fixedSize(horizontal: false, vertical: true)
                .hidden()
                .accessibilityHidden(true)
                .allowsHitTesting(false)
                // The invisible copy is not a place the keyboard can go, so it cannot take the focus
                // that would scroll the real area to a text field when a screen opens.
                .disabled(true)
                .frame(maxWidth: .infinity, alignment: .topLeading)
        }
        .overlay(alignment: .top) {
            // A screen always opens at its top, never part-way down.
            ScrollViewReader { proxy in
                ScrollView {
                    content().id(Self.topID)
                }
                .onAppear { proxy.scrollTo(Self.topID, anchor: .top) }
            }
        }
        .clipped()
    }

    private static var topID: String { "bounded-scroll-top" }
}
