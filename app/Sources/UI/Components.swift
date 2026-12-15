import SwiftUI
#if canImport(AppKit)
import AppKit
#endif

// Item UI-POLISH-1: the parts every screen shares for layout and for "this is clickable".
// Layout and style only; nothing here knows about the daemon.

public extension UIShape {
    /// The fixed-width column an icon sits in, so the labels of a list of icon links start at the
    /// same x whatever the icons' own widths are.
    static let iconColumn: CGFloat = 20
    /// Corner radius of a row's hover and pressed highlight.
    static let rowRadius: CGFloat = 6
}

// MARK: Text

public extension View {
    /// A sentence: it wraps in full and is never cut with an ellipsis. Truncation is for paths only.
    func uiWrapping() -> some View {
        lineLimit(nil).fixedSize(horizontal: false, vertical: true)
    }

    /// An explanation or second line: callout, secondary colour, wraps in full, leading edge.
    func uiExplanation() -> some View {
        font(UIType.font(.callout))
            .foregroundStyle(UITextColor.content)
            .uiWrapping()
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// A path or a long name: one line, cut in the middle.
    func uiPathLine() -> some View {
        lineLimit(1).truncationMode(.middle)
    }

    /// A path in a narrow column: one line, cut at the front, so the folder that tells worktrees apart
    /// at the end stays.
    func uiPathTail() -> some View {
        lineLimit(1).truncationMode(.head)
    }
}

/// A section heading: stronger than body text, announced as a heading.
public struct UISectionHeading: View {
    private let title: String
    public init(_ title: String) { self.title = title }

    public var body: some View {
        Text(title)
            .font(UIType.font(.headline))
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityAddTraits(.isHeader)
    }
}

/// A heading with its content under it: 8 pt between the heading and the first line, 8 pt between
/// the lines of the group.
public struct UISection<Content: View>: View {
    private let title: String?
    private let content: Content
    public init(_ title: String? = nil, @ViewBuilder content: () -> Content) {
        self.title = title
        self.content = content()
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            if let title { UISectionHeading(title) }
            content
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

public extension View {
    /// Lets a row's hover highlight reach 8 pt past the text on each side, so the text of a
    /// padded row lines up with the plain text around it.
    func uiRowOutset() -> some View { padding(.horizontal, -UISpacing.betweenRows) }
}

// MARK: Clickable

private struct PointerOnHover: ViewModifier {
    func body(content: Content) -> some View {
        if #available(macOS 15, *) {
            content.pointerStyle(.link)
        } else {
            content.modifier(HandCursor())
        }
    }
}

/// The pointing hand over a clickable thing, on macOS 14 (macOS 15 has `pointerStyle`).
private struct HandCursor: ViewModifier {
    @State private var inside = false
    func body(content: Content) -> some View {
        content
            .onHover { hovering in
                #if canImport(AppKit)
                if hovering, !inside { NSCursor.pointingHand.push(); inside = true }
                if !hovering, inside { NSCursor.pop(); inside = false }
                #endif
            }
            .onDisappear {
                #if canImport(AppKit)
                if inside { NSCursor.pop(); inside = false }
                #endif
            }
    }
}

public extension View {
    /// The pointing hand over this view. Use on whatever a click does something to.
    func uiPointer() -> some View { modifier(PointerOnHover()) }
}

/// The look of a clickable row: a faint highlight under the pointer, a stronger one while pressed,
/// a dimmed label when disabled.
public struct UIRowButtonStyle: ButtonStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        RowBody(configuration: configuration)
    }

    private struct RowBody: View {
        let configuration: ButtonStyleConfiguration
        @Environment(\.isEnabled) private var enabled
        @State private var hovering = false

        var body: some View {
            configuration.label
                .background(
                    RoundedRectangle(cornerRadius: UIShape.rowRadius)
                        .fill(Color.primary.opacity(configuration.isPressed ? 0.14 : (hovering && enabled ? 0.07 : 0)))
                )
                .opacity(enabled ? 1 : 0.5)
                .onHover { hovering = $0 }
                .uiPointer()
        }
    }
}

/// The frame of each `UIActionRow` label, by its title, in the window's coordinates. Layout tests
/// read it to check that labels line up and nothing is cut off; nothing in the app uses it.
public struct UIRowFramesKey: PreferenceKey {
    public static let defaultValue: [String: CGRect] = [:]
    public static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
        value.merge(nextValue()) { $1 }
    }
}

/// Words that carry a status colour (UI pass 2): the symbol in the tone's system colour, the words in the primary
/// colour. As text, system orange, red and green measured 2.31:1, 3.57:1 and 2.22:1 on the light window background
/// (docs/usability/ui-pass-2), under the 4.5:1 floor of docs/design/app-ui.md 4.9; the symbol keeps the cue, so the
/// status is still words plus a symbol (design 4.4). VoiceOver reads the words; the symbol is hidden from it.
public struct UIToneLabel: View {
    private let text: String
    private let symbol: String
    private let tone: StatusTone
    private let font: Font

    public init(_ text: String, symbol: String, tone: StatusTone, font: Font = UIType.font(.callout)) {
        self.text = text
        self.symbol = symbol
        self.tone = tone
        self.font = font
    }

    public var body: some View {
        Label {
            Text(text).foregroundStyle(.primary)
        } icon: {
            Image(systemName: symbol).foregroundStyle(tone.color).accessibilityHidden(true)
        }
        .font(font)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(text)
    }
}

/// One icon link: a symbol in the fixed icon column, a label that wraps in full, and an optional
/// chevron on the trailing edge for rows that open something. The whole row is the click target.
public struct UIActionRow: View {
    private let title: String
    private let symbol: String
    private let tint: Color
    private let showsChevron: Bool
    private let hint: String?
    private let action: () -> Void

    public init(_ title: String, symbol: String, tint: Color = .accentColor, chevron: Bool = false,
                hint: String? = nil, action: @escaping () -> Void) {
        self.title = title
        self.symbol = symbol
        self.tint = tint
        self.showsChevron = chevron
        self.hint = hint
        self.action = action
    }

    public var body: some View {
        Button(action: action) {
            HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                Image(systemName: symbol)
                    .foregroundStyle(tint)
                    .frame(width: UIShape.iconColumn, alignment: .center)
                    .accessibilityHidden(true)
                Text(title)
                    .font(UIType.font(.body))
                    .foregroundStyle(.primary)
                    .multilineTextAlignment(.leading)
                    .uiWrapping()
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(GeometryReader { proxy in
                        Color.clear.preference(key: UIRowFramesKey.self, value: [title: proxy.frame(in: .global)])
                    })
                if let hint {
                    Text(hint).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint).accessibilityHidden(true)
                }
                if showsChevron {
                    Image(systemName: "chevron.right")
                        .font(UIType.font(.subheadline).weight(.semibold))
                        .foregroundStyle(.tertiary)
                        .accessibilityHidden(true)
                }
            }
            .padding(.horizontal, UISpacing.betweenRows)
            .padding(.vertical, UISpacing.scale[0])
            .frame(minHeight: UIShape.defaultHitTarget)
            .contentShape(Rectangle())
        }
        .buttonStyle(UIRowButtonStyle())
        // The highlight reaches 8 pt past the text, so the text lines up with the lines around it.
        .uiRowOutset()
    }
}

// MARK: Layout

/// Left to right, wrapping to the next line when the row is full. For chips and status words.
public struct UIFlowLayout: Layout {
    private let spacing: CGFloat
    private let lineSpacing: CGFloat
    public init(spacing: CGFloat = UISpacing.betweenRows, lineSpacing: CGFloat = UISpacing.scale[0]) {
        self.spacing = spacing
        self.lineSpacing = lineSpacing
    }

    public func makeCache(subviews: Subviews) -> [CGSize] { subviews.map { $0.sizeThatFits(.unspecified) } }

    public func updateCache(_ cache: inout [CGSize], subviews: Subviews) { cache = makeCache(subviews: subviews) }

    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout [CGSize]) -> CGSize {
        arrange(width: proposal.width ?? .infinity, sizes: cache).size
    }

    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout [CGSize]) {
        let placed = arrange(width: bounds.width, sizes: cache)
        for (index, origin) in placed.origins.enumerated() {
            // Centred in its line, so a chip and a plain word sit on the same middle.
            let slack = (placed.lineHeights[placed.lines[index]] - placed.heights[index]) / 2
            subviews[index].place(
                at: CGPoint(x: bounds.minX + origin.x, y: bounds.minY + origin.y + slack), proposal: .unspecified)
        }
    }

    private func arrange(width: CGFloat, sizes: [CGSize])
        -> (size: CGSize, origins: [CGPoint], lines: [Int], lineHeights: [CGFloat], heights: [CGFloat]) {
        var origins: [CGPoint] = []
        var lines: [Int] = []
        var heights: [CGFloat] = []
        var lineHeights: [CGFloat] = []
        var x: CGFloat = 0
        var y: CGFloat = 0
        var lineHeight: CGFloat = 0
        var maxX: CGFloat = 0
        var line = 0
        for size in sizes {
            if x > 0, x + size.width > width {
                lineHeights.append(lineHeight)
                x = 0
                y += lineHeight + lineSpacing
                lineHeight = 0
                line += 1
            }
            origins.append(CGPoint(x: x, y: y))
            lines.append(line)
            heights.append(size.height)
            x += size.width + spacing
            maxX = max(maxX, x - spacing)
            lineHeight = max(lineHeight, size.height)
        }
        lineHeights.append(lineHeight)
        return (CGSize(width: min(maxX, width.isFinite ? width : maxX), height: y + lineHeight),
                origins, lines, lineHeights, heights)
    }
}

// MARK: Inputs

/// A number field that looks editable: a bordered box with a visible value or placeholder, and its
/// unit beside it ("30 days", "20 GB").
public struct UINumberField: View {
    private let label: String
    private let placeholder: String
    private let unit: String
    @Binding private var text: String
    private let onSubmit: () -> Void

    public init(_ label: String, text: Binding<String>, placeholder: String, unit: String,
                onSubmit: @escaping () -> Void = {}) {
        self.label = label
        self._text = text
        self.placeholder = placeholder
        self.unit = unit
        self.onSubmit = onSubmit
    }

    public var body: some View {
        HStack(spacing: UISpacing.betweenRows) {
            TextField(label, text: $text, prompt: Text(placeholder))
                .textFieldStyle(.roundedBorder)
                .multilineTextAlignment(.trailing)
                .uiNumeric()
                .frame(width: 72)
                .onSubmit(onSubmit)
                .accessibilityLabel(label)
            // Words that say what the number means: the content colour, not the hint colour (3.79:1 in light, under the floor).
            Text(unit).font(UIType.font(.body)).foregroundStyle(UITextColor.content)
        }
    }
}
