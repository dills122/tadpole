import CoreGraphics

/// How many repository rows the popover shows (docs/design/app-ui.md 4.2). The popover never
/// scrolls, so the rows that fit under its height budget are shown and the rest are one
/// "N more in the window" row. Pure: tested with plain numbers.
public enum PopoverLayout {
    /// Width of the menu bar window.
    public static let width: CGFloat = 360
    /// The tallest the popover gets, however tall the screen is.
    public static let maxHeight: CGFloat = 520
    /// A repository row.
    public static let rowHeight: CGFloat = 48
    /// The "N more in the window" row.
    public static let moreRowHeight: CGFloat = 28
    /// Clearance kept between the popover and the screen edge or the Dock.
    public static let screenMargin: CGFloat = 40
    /// Height of everything but the repository rows and the attention card: insets, header, section
    /// label, four action rows and the gaps between them. Measured from the real layout (the design's
    /// estimate was 216 without the 16 pt insets, 4.2); `PopoverSummaryLayoutTests` keeps it honest.
    public static let chromeHeight: CGFloat = 247
    /// What the attention card adds besides its lines: the gap above it, its padding, the note under
    /// the lines and the Review button. Measured the same way.
    public static let cardBaseHeight: CGFloat = 106
    /// One line of card text (13 pt) and the gap between lines.
    public static let cardLineHeight: CGFloat = 17
    public static let cardLineGap: CGFloat = 8
    /// Characters of card text that fit on one line of the 360 pt popover; a longer line is counted
    /// as two (or more) so the estimate never comes out short.
    public static let cardCharactersPerLine = 44

    public static func heightBudget(usableScreenHeight: CGFloat) -> CGFloat {
        max(0, min(maxHeight, usableScreenHeight - screenMargin))
    }

    /// The card's height for these lines, with each long line counted as the lines it wraps to.
    public static func cardHeight(lines: [String]) -> CGFloat {
        guard !lines.isEmpty else { return 0 }
        let drawn = lines.reduce(0) { $0 + max(1, ($1.count + cardCharactersPerLine - 1) / cardCharactersPerLine) }
        return cardBaseHeight + CGFloat(drawn) * cardLineHeight + CGFloat(lines.count - 1) * cardLineGap
    }

    public struct Rows: Equatable, Sendable {
        /// Rows drawn.
        public let shown: Int
        /// Rows left to the window; when above zero a "more" row is drawn.
        public let more: Int
    }

    /// `usableScreenHeight` is the screen height the popover can use (the visible frame). The
    /// height budget is `min(520, usable - 40)`; rows allowed are what fits under it after the
    /// chrome (and the card, `cardHeight(lines:)`), never fewer than one, and the "more" row takes its 28 pt out of the
    /// room when some rows are left out.
    public static func rows(total: Int, cardHeight: CGFloat = 0, usableScreenHeight: CGFloat = .infinity) -> Rows {
        guard total > 0 else { return Rows(shown: 0, more: 0) }
        let budget = heightBudget(usableScreenHeight: usableScreenHeight)
        let room = budget - chromeHeight - cardHeight
        let allowed = max(1, Int((room / rowHeight).rounded(.down)))
        if total <= allowed { return Rows(shown: total, more: 0) }
        let withMore = max(1, Int(((room - moreRowHeight) / rowHeight).rounded(.down)))
        return Rows(shown: min(withMore, total), more: total - min(withMore, total))
    }
}
