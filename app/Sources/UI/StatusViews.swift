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
public struct StatusChip: View {
    private let descriptor: StatusDescriptor
    public init(_ descriptor: StatusDescriptor) { self.descriptor = descriptor }

    public var body: some View {
        HStack(spacing: 4) {
            if let symbol = descriptor.symbol {
                Image(systemName: symbol).foregroundStyle(descriptor.tone.color).accessibilityHidden(true)
            }
            Text(descriptor.words).foregroundStyle(.primary)
        }
        .font(UIType.chip)
        .lineLimit(1)
        .padding(.horizontal, UIShape.chipHorizontalPadding)
        .frame(minHeight: UIShape.chipHeight)
        .background(Capsule().fill(descriptor.tone.color.opacity(UIShape.tintOpacity)))
        .modifier(OptionalHelp(text: descriptor.help))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(descriptor.accessibilityLabel)
    }
}

/// Healthy and neutral states: primary words (`UITextColor.content`) beside a toned symbol when there is one. No capsule.
public struct StatusLabel: View {
    private let descriptor: StatusDescriptor
    public init(_ descriptor: StatusDescriptor) { self.descriptor = descriptor }

    public var body: some View {
        HStack(spacing: 4) {
            if let symbol = descriptor.symbol {
                Image(systemName: symbol).foregroundStyle(descriptor.tone.color).accessibilityHidden(true)
            }
            Text(descriptor.words).foregroundStyle(UITextColor.content)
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
