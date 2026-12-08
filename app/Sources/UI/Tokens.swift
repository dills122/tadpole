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

public extension View {
    func uiFont(_ role: UIType.Role) -> some View { font(UIType.font(role)) }
    /// Digits of equal width, so sizes and counts line up in columns.
    func uiNumeric() -> some View { monospacedDigit() }
}
