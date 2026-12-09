import SwiftUI

/// A full-width notice above content: "Could not refresh: ...", the service banner. A symbol, the
/// words and an optional button, on a tint of the tone's colour. Words and symbol always travel
/// together, so colour is never the only cue.
public struct InlineBanner: View {
    private let tone: StatusTone
    private let message: String
    private let actionTitle: String?
    private let action: (() -> Void)?

    public init(tone: StatusTone, message: String, actionTitle: String? = nil, action: (() -> Void)? = nil) {
        self.tone = tone
        self.message = message
        self.actionTitle = actionTitle
        self.action = action
    }

    static func symbol(for tone: StatusTone) -> String {
        switch tone {
        case .caution: return "exclamationmark.triangle.fill"
        case .critical: return "xmark.octagon.fill"
        case .good: return "checkmark.circle.fill"
        case .accent, .neutral: return "info.circle.fill"
        }
    }

    public var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.scale[1]) {
            Image(systemName: Self.symbol(for: tone)).foregroundStyle(tone.color).accessibilityHidden(true)
            Text(message)
                .font(UIType.font(.callout))
                .foregroundStyle(.primary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: UISpacing.scale[1])
            if let actionTitle, let action {
                Button(actionTitle, action: action)
            }
        }
        .padding(UISpacing.scale[2])
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: UIShape.cardRadius).fill(tone.color.opacity(UIShape.tintOpacity)))
        .accessibilityElement(children: .contain)
    }
}

/// A small spinner with a line of words, for a screen that has not loaded yet.
public struct LoadingRow: View {
    private let text: String
    public init(_ text: String) { self.text = text }

    public var body: some View {
        HStack(spacing: UISpacing.betweenRows) {
            ProgressView().controlSize(.small)
            Text(text).font(UIType.font(.body)).foregroundStyle(.secondary)
        }
    }
}

/// The notice above content that is still shown from the last good read: "Could not refresh: ...".
public struct RefreshFailedBanner: View {
    private let reason: String
    public init(_ reason: String) { self.reason = reason }

    public var body: some View { InlineBanner(tone: .caution, message: "Could not refresh: \(reason)") }
}
