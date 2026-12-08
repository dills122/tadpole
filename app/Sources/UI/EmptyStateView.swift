import SwiftUI

/// "No repositories yet" and its kin (docs/design/app-ui.md 4.7): an icon, a title, one sentence
/// and at most one default button. No illustration.
public struct EmptyStateView: View {
    private let icon: Image
    private let title: String
    private let message: String?
    private let actionTitle: String?
    private let action: (() -> Void)?

    public init(icon: Image, title: String, message: String? = nil,
                actionTitle: String? = nil, action: (() -> Void)? = nil) {
        self.icon = icon
        self.title = title
        self.message = message
        self.actionTitle = actionTitle
        self.action = action
    }

    public init(symbol: String, title: String, message: String? = nil,
                actionTitle: String? = nil, action: (() -> Void)? = nil) {
        self.init(icon: Image(systemName: symbol), title: title, message: message,
                  actionTitle: actionTitle, action: action)
    }

    public var body: some View {
        VStack(spacing: UISpacing.betweenRows) {
            icon
                .resizable()
                .scaledToFit()
                .frame(width: 48, height: 48)
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            Text(title).font(UIType.font(.title)).multilineTextAlignment(.center)
            if let message {
                Text(message)
                    .font(UIType.font(.callout))
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let actionTitle, let action {
                Button(actionTitle, action: action)
                    .keyboardShortcut(.defaultAction)
                    .padding(.top, UISpacing.betweenRows)
            }
        }
        .frame(maxWidth: .infinity)
        .padding(UISpacing.windowInset)
        .accessibilityElement(children: .contain)
    }
}
