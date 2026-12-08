import SwiftUI

/// A vertical scroll area that takes its content's height, up to `maxHeight`.
///
/// A bare `ScrollView` has no height of its own: it takes its content's whole height, and a
/// `frame(maxHeight:)` around it only caps what it reports, not what it paints, so a long
/// list drew over the header above it and the footer below it (owner screenshot 2026-12-08,
/// #224). Here an invisible copy of the content, capped at `maxHeight`, sets the height (the
/// window always has room for it, and no measuring pass is needed), and the real scroll
/// area is an overlay that gets exactly that size and is clipped to it.
struct BoundedScroll<Content: View>: View {
    let maxHeight: CGFloat
    @ViewBuilder let content: () -> Content

    var body: some View {
        content()
            .hidden()
            .accessibilityHidden(true)
            .allowsHitTesting(false)
            .frame(maxWidth: .infinity, maxHeight: maxHeight, alignment: .topLeading)
            .overlay(alignment: .top) { ScrollView { content() } }
            .clipped()
    }
}
