import AppKit
import SwiftUI

// Item UI-0: the design tokens of docs/design/app-ui.md 4.3. Plain constants, no state.

/// Spacing on a 4 pt grid. [PROPOSED, docs/design/app-ui.md 4.3]
public enum UISpacing {
    public static let scale: [CGFloat] = [4, 8, 12, 16, 20, 24]
    /// Content inset of the main window.
    public static let windowInset: CGFloat = 20
    /// Content inset of the popover.
    public static let popoverInset: CGFloat = 16
    public static let betweenSections: CGFloat = 20
    /// Between rows inside a group.
    public static let betweenRows: CGFloat = 8
}

/// Sizes and shapes.
public enum UIShape {
    public static let cardRadius: CGFloat = 10
    public static let chipHeight: CGFloat = 20
    public static let chipHorizontalPadding: CGFloat = 8
    /// Smallest and default hit target (HIG: 20 pt minimum, 28 pt default control size).
    public static let minimumHitTarget: CGFloat = 20
    public static let defaultHitTarget: CGFloat = 28
    /// Tint behind a chip or banner, as a share of the system colour.
    public static let tintOpacity: Double = 0.15
}

/// The type scale. Every role is one of SwiftUI's built-in text styles so the system font, weight
/// and tracking follow the platform. Paths use a monospaced design; numbers in columns add
/// `.monospacedDigit()` at the use site (`View.uiNumeric()`).
public enum UIType {
    /// The floor for anything a person must read (Subheadline). `.caption` and `.caption2` are not
    /// used for content.
    public static let floorSize: CGFloat = 11

    public enum Role: CaseIterable, Sendable {
        /// Screen title in content.
        case title
        /// Sheet title, section header.
        case headline
        /// Row text, buttons, table cells.
        case body
        /// Explanations and second lines.
        case callout
        /// Chips, counts, timestamps, table headers.
        case subheadline
        /// Paths, hashes, commands.
        case path

        public var textStyle: Font.TextStyle {
            switch self {
            case .title: return .title2
            case .headline: return .headline
            case .body: return .body
            case .callout, .path: return .callout
            case .subheadline: return .subheadline
            }
        }

        public var design: Font.Design { self == .path ? .monospaced : .default }

        public var weight: Font.Weight? {
            switch self {
            case .title: return .semibold
            case .headline: return .bold
            default: return nil
            }
        }

        var nsTextStyle: NSFont.TextStyle {
            switch self {
            case .title: return .title2
            case .headline: return .headline
            case .body: return .body
            case .callout, .path: return .callout
            case .subheadline: return .subheadline
            }
        }

        /// The size in docs/design/app-ui.md 4.3 (the HIG macOS table).
        public var documentedSize: CGFloat {
            switch self {
            case .title: return 17
            case .headline, .body: return 13
            case .callout, .path: return 12
            case .subheadline: return 11
            }
        }
    }

    public static func font(_ role: Role) -> Font {
        let base = Font.system(role.textStyle, design: role.design)
        return role.weight.map { base.weight($0) } ?? base
    }

    /// Chips use Subheadline in medium weight.
    public static let chip: Font = .system(.subheadline).weight(.medium)
}

/// The colour words take (UI pass 2, the orchestrator's answer "A" of 2026-12-10; the owner may revert it). Every
/// view picks one of these two instead of the system secondary colour directly (`TextContrastSourceTests`).
public enum UITextColor {
    /// Content a person reads: explanations, second lines, paths, sizes, states, progress and notices. Primary, because
    /// the system secondary colour measured 3.95:1 on the light window background [measured: NSColor resolved in the
    /// aqua appearance], under the 4.5:1 floor of docs/design/app-ui.md 4.9 (dark: 5.89:1). Size and weight carry the
    /// hierarchy now. To go back to grey second lines, set this one line to `.secondary`.
    public static let content: HierarchicalShapeStyle = .primary
    /// What names or decorates content rather than being it: field and column labels, step counters, shortcut hints,
    /// the Details toggle, and symbols beside words. These may stay secondary.
    public static let hint: HierarchicalShapeStyle = .secondary
    /// Words in a row that is not available now (a missing folder, an offline disk; issue #667). Muted, but still at
    /// least 4.5:1 on every row background: the window, the alternating row and an inactive selection, light and dark
    /// (`MutedTextContrastTests`). Opacity is never used for this: 55% primary measured 3.54:1 in light. Increase
    /// Contrast and a selected row in a key window get full primary. The reason the row is muted stays in words and a
    /// symbol (the presence chip), so the muting is never the only cue.
    public static let muted = UIMutedText()
    /// The words of a small text action on a quiet line (the sidebar update footer's "Check for Updates", "Try Again",
    /// "What's new"). The system link colour, not the accent colour: accent-coloured text measured 4.02:1 on white in light
    /// (issue #600), the link colour clears 4.5:1 in light and dark (`LinkTextContrastTests`). Never a capsule: a quiet line
    /// stays one row.
    public static let link = Color(nsColor: .linkColor)
}

/// The muted text colour as a style: primary on an emphasized selection (white on the accent colour) and with Increase
/// Contrast, the muted grey (`UIMutedText.color`) everywhere else.
public struct UIMutedText: ShapeStyle {
    public init() {}

    /// What the style draws for a context, as a value, so it is tested without drawing.
    public enum Choice: Equatable { case primary, muted }

    public static func choice(prominence: BackgroundProminence, contrast: ColorSchemeContrast) -> Choice {
        prominence == .increased || contrast == .increased ? .primary : .muted
    }

    public func resolve(in environment: EnvironmentValues) -> AnyShapeStyle {
        switch Self.choice(prominence: environment.backgroundProminence, contrast: environment.colorSchemeContrast) {
        case .primary: return AnyShapeStyle(HierarchicalShapeStyle.primary)
        case .muted: return AnyShapeStyle(Color(nsColor: Self.color))
        }
    }

    /// Opaque greys chosen against the hardest row background of each appearance (an inactive selection: #DCDCDC in light,
    /// #464646 in dark), so there is margin over 4.5:1 everywhere [measured: `MutedTextContrastTests`]. The high-contrast
    /// appearances use the system label colour [unverified on a real Mac: offscreen, those appearance names resolve as
    /// plain Aqua and Dark Aqua; SwiftUI's `colorSchemeContrast` gives primary there regardless].
    public static let color = NSColor(name: "TadpoleMutedText") { appearance in
        switch appearance.bestMatch(from: [.aqua, .darkAqua, .accessibilityHighContrastAqua, .accessibilityHighContrastDarkAqua]) {
        case .darkAqua?: return NSColor(srgbRed: 0.74, green: 0.74, blue: 0.74, alpha: 1)
        case .accessibilityHighContrastAqua?, .accessibilityHighContrastDarkAqua?: return .labelColor
        default: return NSColor(srgbRed: 0.34, green: 0.34, blue: 0.34, alpha: 1)
        }
    }
}

private struct UIRowUnavailableKey: EnvironmentKey {
    static let defaultValue = false
}

public extension EnvironmentValues {
    /// The row being drawn is not available now (folder missing, disk offline): its words take `UITextColor.muted`.
    var uiRowUnavailable: Bool {
        get { self[UIRowUnavailableKey.self] }
        set { self[UIRowUnavailableKey.self] = newValue }
    }
}

/// Words that read `uiRowUnavailable`: `base` normally, `UITextColor.muted` in an unavailable row.
private struct UIRowWords: ViewModifier {
    @Environment(\.uiRowUnavailable) private var unavailable
    let base: HierarchicalShapeStyle

    func body(content: Content) -> some View {
        content.foregroundStyle(unavailable ? AnyShapeStyle(UITextColor.muted) : AnyShapeStyle(base))
    }
}

public extension View {
    /// The words of a table cell: `base` (content by default), muted when the row is not available now (#667).
    func uiRowWords(_ base: HierarchicalShapeStyle = UITextColor.content) -> some View {
        modifier(UIRowWords(base: base))
    }
}

public extension View {
    /// Digits of equal width, so sizes and counts line up in columns.
    func uiNumeric() -> some View { monospacedDigit() }
}
