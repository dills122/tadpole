import SwiftUI

/// The one container for an empty, loading or "choose something" state (issue #479): its content is centred
/// horizontally and vertically in the space its parent gives it, the text is centred and wraps at
/// `maxContentWidth`, and the spacing is from `UISpacing`. A screen never hand-rolls this. Put it
/// where the state belongs: under the title in a screen, inside the panel in an inspector, so it
/// centres in that container and keeps centred when the container is resized.
public struct CenteredState<Content: View>: View {
    /// The widest the text block gets, so a long sentence wraps instead of running edge to edge.
    public static var maxContentWidth: CGFloat { 420 }
    /// Name of the coordinate space `CenteredStateFrameKey` reports in; layout tests wrap the view in it.
    public static var coordinateSpaceName: String { "tadpole.centeredState" }

    private let fillsHeight: Bool
    private let content: Content

    /// `fillsHeight` is false where the parent sizes itself to its content (the popover), so only the
    /// horizontal centring applies.
    public init(fillsHeight: Bool = true, @ViewBuilder content: () -> Content) {
        self.fillsHeight = fillsHeight
        self.content = content()
    }

    public var body: some View {
        content
            .multilineTextAlignment(.center)
            .frame(maxWidth: Self.maxContentWidth)
            .background(
                // Reports where the block is, for layout tests. Nothing in the layout depends on it.
                GeometryReader { proxy in
                    Color.clear.preference(
                        key: CenteredStateFrameKey.self, value: proxy.frame(in: .named(Self.coordinateSpaceName)))
                })
            .padding(UISpacing.windowInset)
            .frame(maxWidth: .infinity, maxHeight: fillsHeight ? .infinity : nil, alignment: .center)
    }
}

/// The frame of a `CenteredState`'s content block in the `CenteredState.coordinateSpaceName` space.
public struct CenteredStateFrameKey: PreferenceKey {
    public static let defaultValue: CGRect? = nil
    public static func reduce(value: inout CGRect?, nextValue: () -> CGRect?) { value = nextValue() ?? value }
}

/// "No repositories yet" and its kin (docs/design/app-ui.md 4.7): an icon, a title, one sentence
/// and at most one default button. No illustration.
public struct EmptyStateView: View {
    private let icon: Image
    private let title: String
    private let message: String?
    private let actionTitle: String?
    private let action: (() -> Void)?
    private let fillsHeight: Bool

    public init(icon: Image, title: String, message: String? = nil,
                actionTitle: String? = nil, action: (() -> Void)? = nil, fillsHeight: Bool = true) {
        self.fillsHeight = fillsHeight
        self.icon = icon
        self.title = title
        self.message = message
        self.actionTitle = actionTitle
        self.action = action
    }

    public init(symbol: String, title: String, message: String? = nil,
                actionTitle: String? = nil, action: (() -> Void)? = nil, fillsHeight: Bool = true) {
        self.init(icon: Image(systemName: symbol), title: title, message: message,
                  actionTitle: actionTitle, action: action, fillsHeight: fillsHeight)
    }

    public var body: some View {
        CenteredState(fillsHeight: fillsHeight) { stack }
            .accessibilityElement(children: .contain)
    }

    private var stack: some View {
        VStack(spacing: UISpacing.betweenRows) {
            icon
                .resizable()
                .scaledToFit()
                .frame(width: 48, height: 48)
                .foregroundStyle(UITextColor.hint)
                .accessibilityHidden(true)
            Text(title).font(UIType.font(.title)).multilineTextAlignment(.center)
            if let message {
                Text(message)
                    .font(UIType.font(.callout))
                    .foregroundStyle(UITextColor.content)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let actionTitle, let action {
                Button(actionTitle, action: action)
                    .keyboardShortcut(.defaultAction)
                    .padding(.top, UISpacing.betweenRows)
            }
        }
    }
}
