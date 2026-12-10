import SwiftUI

/// A full-width notice above content: "Could not refresh: ...", the service banner. A symbol, the
/// words and an optional button, on a tint of the tone's colour. Words and symbol always travel
/// together, so colour is never the only cue.
public struct InlineBanner: View {
    private let tone: StatusTone
    private let message: String
    private let details: String?
    private let actionTitle: String?
    private let action: (() -> Void)?
    @State private var showsDetails = false

    /// `details` is technical text a person does not need to read: it stays behind a Details button
    /// and is never part of `message`.
    public init(
        tone: StatusTone, message: String, details: String? = nil, actionTitle: String? = nil, action: (() -> Void)? = nil
    ) {
        self.tone = tone
        self.message = message
        self.details = details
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
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            HStack(alignment: .firstTextBaseline, spacing: UISpacing.scale[1]) {
                Image(systemName: Self.symbol(for: tone)).foregroundStyle(tone.color).accessibilityHidden(true)
                Text(message)
                    .font(UIType.font(.callout))
                    .foregroundStyle(.primary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: UISpacing.scale[1])
                if details != nil {
                    Button(showsDetails ? "Hide details" : "Details") { showsDetails.toggle() }
                        .buttonStyle(.plain).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint).uiPointer()
                        .accessibilityLabel(showsDetails ? "Hide technical details" : "Show technical details")
                }
                if let actionTitle, let action {
                    Button(actionTitle, action: action)
                }
            }
            if showsDetails, let details {
                Text(details).font(UIType.font(.path)).foregroundStyle(UITextColor.content)
                    .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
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
            Text(text).font(UIType.font(.body)).foregroundStyle(UITextColor.content)
        }
    }
}

/// A loading state that fills its screen: the spinner and words centred in the space the screen has
/// left (issue #479). `LoadingRow` stays for a spinner inside a list or a sheet.
public struct CenteredLoading: View {
    private let text: String
    private let fillsHeight: Bool
    public init(_ text: String, fillsHeight: Bool = true) {
        self.text = text
        self.fillsHeight = fillsHeight
    }

    public var body: some View { CenteredState(fillsHeight: fillsHeight) { LoadingRow(text) } }
}

/// The notice above content that is still shown from the last good read: "Could not refresh: ...".
public struct RefreshFailedBanner: View {
    private let reason: String
    private let details: String?
    public init(_ reason: String, details: String? = nil) {
        self.reason = reason
        self.details = details
    }

    public var body: some View {
        InlineBanner(tone: .caution, message: Self.message(reason), details: details)
    }

    /// The banner's sentence, one copy for the view and for tests.
    public static func message(_ reason: String) -> String { "Could not refresh: \(reason)" }
}
