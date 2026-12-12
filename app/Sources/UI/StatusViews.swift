import SwiftUI

public extension StatusTone {
    /// The system colour for the tone (docs/design/app-ui.md 4.4).
    var color: Color {
        switch self {
        case .good: return .green
        case .caution: return .orange
        case .critical: return .red
        case .accent: return .accentColor
        case .neutral: return .secondary
        }
    }
}

private struct OptionalHelp: ViewModifier {
    let text: String?
    func body(content: Content) -> some View {
        if let text { content.help(text) } else { content }
    }
}

/// A capsule with a symbol, the words and a tint of about 15% of the system colour. The symbol is
/// coloured and hidden from VoiceOver; the words are primary text, which keeps the 4.5:1 contrast
/// that system orange or green text on its own tint would not.
///
/// `symbolOnly`: where the words do not fit (a narrow column, #689) the chip shows only its symbol; the words move to its
/// help, and VoiceOver reads them as before. A descriptor without a symbol keeps its words.
public struct StatusChip: View {
    private let descriptor: StatusDescriptor
    private let symbolOnly: Bool
    public init(_ descriptor: StatusDescriptor, symbolOnly: Bool = false) {
        self.descriptor = descriptor
        self.symbolOnly = symbolOnly && descriptor.symbol != nil
    }

    /// The help of a symbol-only chip: its words first, then its own help.
    public static func symbolOnlyHelp(_ descriptor: StatusDescriptor) -> String {
        descriptor.help.map { "\(descriptor.words). \($0)" } ?? descriptor.words
    }

    public var body: some View {
        HStack(spacing: 4) {
            if let symbol = descriptor.symbol {
                Image(systemName: symbol).foregroundStyle(descriptor.tone.color).accessibilityHidden(true)
            }
            if !symbolOnly { Text(descriptor.words).foregroundStyle(.primary) }
        }
        .font(UIType.chip)
        .lineLimit(1)
        .padding(.horizontal, symbolOnly ? UIShape.chipHorizontalPadding / 2 : UIShape.chipHorizontalPadding)
        .frame(minHeight: UIShape.chipHeight)
        .background(Capsule().fill(descriptor.tone.color.opacity(UIShape.tintOpacity)))
        .modifier(OptionalHelp(text: symbolOnly ? Self.symbolOnlyHelp(descriptor) : descriptor.help))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(descriptor.accessibilityLabel)
    }
}

/// Healthy and neutral states: primary words (`UITextColor.content`, muted in an unavailable row) beside a toned symbol
/// when there is one. No capsule.
public struct StatusLabel: View {
    private let descriptor: StatusDescriptor
    public init(_ descriptor: StatusDescriptor) { self.descriptor = descriptor }

    public var body: some View {
        HStack(spacing: 4) {
            if let symbol = descriptor.symbol {
                Image(systemName: symbol).foregroundStyle(descriptor.tone.color).accessibilityHidden(true)
            }
            // Content colour, or muted in a row that is not available now (#667).
            Text(descriptor.words).uiRowWords()
        }
        .font(UIType.font(.subheadline))
        .lineLimit(1)
        .modifier(OptionalHelp(text: descriptor.help))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(descriptor.accessibilityLabel)
    }
}

/// Chip or plain label, as the descriptor says.
public struct StatusView: View {
    private let descriptor: StatusDescriptor
    public init(_ descriptor: StatusDescriptor) { self.descriptor = descriptor }

    public var body: some View {
        switch descriptor.style {
        case .chip: StatusChip(descriptor)
        case .plain: StatusLabel(descriptor)
        }
    }
}
