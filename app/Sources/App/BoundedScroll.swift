import SwiftUI

/// A vertical scroll area that takes its content's height, up to `maxHeight`.
///
/// A bare `ScrollView` with only a `maxHeight` has no height of its own, so inside the
/// self-sizing menu bar window it can collapse to an empty strip. Here an invisible copy of
/// the content sets the height (so the window always has room for it) and the real scroll
/// area fills that space. No measuring pass: the size is right on the first layout.
struct BoundedScroll<Content: View>: View {
    let maxHeight: CGFloat
    @ViewBuilder let content: () -> Content

    var body: some View {
        ZStack(alignment: .top) {
            content()
                .hidden()
                .accessibilityHidden(true)
                .allowsHitTesting(false)
                .frame(maxWidth: .infinity, alignment: .topLeading)
            ScrollView { content() }
        }
        .frame(maxHeight: maxHeight)
    }
}
