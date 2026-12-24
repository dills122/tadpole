import AppKit
import Observation
import SwiftUI

// The standard long list (issue #697, spike LIST-SCROLL). Every list that can be longer than a screen and is not a
// real column table (Worktrees keeps its `Table`) uses `UILongList` and the lean row kit in `UIListControls.swift`.
//
// Why: a `LazyVStack` builds a row when it scrolls in and never reuses another row's views. A row that brings a
// `Toggle`, a `Button`, a `Menu` or a pointer modifier creates AppKit views for every row that scrolls in; that made
// Cleanup miss 54 of 120 frames of a 120 Hz display at 200 rows [measured, release, offscreen]. The same rows with
// drawn controls miss none, at 200, 2,000 and 10,000 rows.
//
// The rules a list here keeps (each is checked by the scroll-cost harness in the tests):
//
// 1. **Lean rows.** A row holds text, shapes, symbols and the kit's drawn controls (`UIListCheckbox`,
//    `UIRowMenuButton`, `UIListDisclosure`, `UIListRowButton`): no `Toggle`, `Button`, `Menu`, `Link`, `TextField` or
//    `uiPointer()` per row. Controls that exist once per section (a section heading's button) are fine.
// 2. **Identity and equality.** Rows are `Identifiable` by the daemon's id and `Equatable`; the list compares each row
//    with `==` (`EquatableView`), so an unchanged row does not run its body when the data, the selection, the focus or
//    another row changes. Callbacks are not part of a row's value.
// 3. **Row height.** `.fixed(h)` when nothing in the row can wrap or expand: the lazy stack's estimate is then exact,
//    the scroller never jumps and a drag to the end builds one screenful. `.selfSizing(minimum:)` for rows that wrap a
//    sentence or expand (Cleanup's Details, Space's folders, Overview's chips), with the smallest real height as the
//    minimum, so the estimate starts close.
// 4. **State outside the rows.** A row's expansion lives in the list, not in the row's `@State`: a lazy stack deletes a
//    row's state some time after it scrolls out. It also goes when a row moves section, where the row is a new view
//    (`UIListRowID`, issue #966).
// 5. **Off-main data.** The screen's model builds the rows off the main actor and publishes a new array only when the
//    answer changed (Cleanup: `CleanupModel.refresh`; Worktrees: #685). A poll never rebuilds every row on the main
//    actor.
// 6. **One keyboard stop.** The list is one focus stop (owner decision 2026-12-11): Up and Down move a focus ring and
//    scroll it into view, Space checks the focused row, Return opens it (or shows its details), Right and Left show and
//    hide its details, Control-Return opens its actions menu at the row (not at the pointer). Space selects only; nothing with an effect has a key here
//    (guide section 5).
// 7. **No pinned section headers** (owner decision 2026-12-11).
//
// The list has no scroll view of its own: it is laid out in the page's shared scroll view (`MainSectionContent`), whose
// `LazyVStack` children are built lazily all the same [measured: spike section 4.2, the lean row in the page shape:
// 0 of 120 frames over 8.3 ms at 200, 2,000 and 10,000 rows].

/// One section of a long list: a stable id and its rows. The heading is drawn by the list's `header` builder.
public struct UIListSection<ID: Hashable & Sendable, Row: Identifiable & Equatable>: Identifiable, Equatable
where Row.ID: Sendable {
    public let id: ID
    public let rows: [Row]

    public init(id: ID, rows: [Row]) {
        self.id = id
        self.rows = rows
    }
}

/// A row's identity in the stack: the section it is in and its own id. A row that moves to another section is a new
/// view. By its own id alone, the lazy stack kept what it had drawn in the old section: the old words and a checkbox
/// that was still disabled, or still checked (issue #966).
struct UIListRowID<SectionID: Hashable & Sendable, RowID: Hashable & Sendable>: Hashable, Sendable {
    let section: SectionID
    let row: RowID
}

/// A row with its place, for the section's `ForEach`.
private struct UIListPlacedRow<SectionID: Hashable & Sendable, Row: Identifiable>: Identifiable where Row.ID: Sendable {
    let section: SectionID
    let row: Row
    var id: UIListRowID<SectionID, Row.ID> { UIListRowID(section: section, row: row.id) }
}

/// How the rows are sized (rule 3 above).
public enum UIListRowHeight: Equatable, Sendable {
    case fixed(CGFloat)
    case selfSizing(minimum: CGFloat)
}

/// What a row builder gets besides its data. Only the three flags take part in `==`: the actions are the same for
/// every update of the same row.
public struct UIListRowContext: Equatable, Sendable {
    public let isSelected: Bool
    public let isFocused: Bool
    public let isExpanded: Bool
    /// The pointer is over a row that opens on click (a list with `onActivate`).
    public let isHovered: Bool
    /// The time the rows word ages at (a minute clock). A new minute redraws the rows on screen once.
    public let now: Date?
    let onToggleSelection: (@MainActor () -> Void)?
    let onToggleExpansion: @MainActor () -> Void

    public init(
        isSelected: Bool = false, isFocused: Bool = false, isExpanded: Bool = false, isHovered: Bool = false,
        now: Date? = nil, toggleSelection: (@MainActor () -> Void)? = nil, toggleExpansion: @escaping @MainActor () -> Void = {}
    ) {
        self.isSelected = isSelected
        self.isFocused = isFocused
        self.isExpanded = isExpanded
        self.isHovered = isHovered
        self.now = now
        onToggleSelection = toggleSelection
        onToggleExpansion = toggleExpansion
    }

    /// Checks or unchecks the row through the screen's own guarded action (a no-op where the list has no selection).
    @MainActor public func toggleSelection() { onToggleSelection?() }
    /// Shows or hides the row's details; the list keeps which rows are open.
    @MainActor public func toggleExpansion() { onToggleExpansion() }

    func hovered(_ on: Bool) -> UIListRowContext {
        UIListRowContext(
            isSelected: isSelected, isFocused: isFocused, isExpanded: isExpanded, isHovered: on, now: now,
            toggleSelection: onToggleSelection, toggleExpansion: onToggleExpansion)
    }

    public static func == (a: Self, b: Self) -> Bool {
        a.isSelected == b.isSelected && a.isFocused == b.isFocused && a.isExpanded == b.isExpanded && a.isHovered == b.isHovered
            && a.now == b.now
    }
}

/// The keyboard model of a long list (rule 6), pure so it is tested without a window or a key event.
public enum UIListCursor {
    public enum Command: Equatable, Sendable {
        /// Moves the focus ring by this many rows, clamped to the first and the last row.
        case move(Int)
        /// Space: checks or unchecks the focused row.
        case toggleSelection
        /// Return: opens the focused row, or shows its details in a list that opens nothing.
        case activate
        case expand
        case collapse
        /// Control-Return: the focused row's actions menu.
        case showMenu
    }

    /// The command for a key the list received, or nil to let it go on (Tab, letters, shortcuts).
    public static func command(for key: KeyEquivalent, modifiers: EventModifiers) -> Command? {
        // Arrow keys can carry system flags. Only shortcut modifiers affect list commands.
        let others = modifiers.intersection([.command, .option, .shift, .control])
        switch key {
        case .downArrow where others.isEmpty: return .move(1)
        case .upArrow where others.isEmpty: return .move(-1)
        case .space where others.isEmpty: return .toggleSelection
        case .return where others == [.control]: return .showMenu
        case .return where others.isEmpty: return .activate
        case .rightArrow where others.isEmpty: return .expand
        case .leftArrow where others.isEmpty: return .collapse
        default: return nil
        }
    }

    /// What a list can do with its rows, so a key it has no use for goes on to the window (a sheet's buttons).
    public struct Abilities: Equatable, Sendable {
        public let selects: Bool
        public let opens: Bool
        public let expands: Bool
        public let hasMenu: Bool

        public init(selects: Bool, opens: Bool, expands: Bool, hasMenu: Bool) {
            self.selects = selects
            self.opens = opens
            self.expands = expands
            self.hasMenu = hasMenu
        }
    }

    /// Whether the list acts on `command`: arrows always; Space only with a selection; Return to open, or to show
    /// details; Right and Left only where rows have details; Control-Return only with a menu.
    public static func handles(_ command: Command, _ list: Abilities) -> Bool {
        switch command {
        case .move: return true
        case .toggleSelection: return list.selects
        case .activate: return list.opens || list.expands
        case .expand, .collapse: return list.expands
        case .showMenu: return list.hasMenu
        }
    }

    /// The cursor, only while its row is still listed. A row removed or filtered away elsewhere must not be opened,
    /// checked or given a menu from a stale cursor (swift-audit AA).
    public static func live<ID: Equatable>(_ ids: [ID], _ cursor: ID?) -> ID? {
        guard let cursor, ids.contains(cursor) else { return nil }
        return cursor
    }

    /// The row the focus ring moves to. With no ring yet (or its row gone), Down starts at the first row and Up at the
    /// last.
    public static func moved<ID: Equatable>(_ ids: [ID], from current: ID?, by delta: Int) -> ID? {
        guard !ids.isEmpty else { return nil }
        guard let current, let i = ids.firstIndex(of: current) else { return delta >= 0 ? ids.first : ids.last }
        return ids[min(max(i + delta, 0), ids.count - 1)]
    }
}

/// Lets a test count row bodies and drive the keyboard model of a list hosted offscreen (where no key reaches it).
/// Nothing in the app sets one: the environment default is nil.
@MainActor
@Observable
public final class UIListProbe {
    /// Row bodies run so far, across every list that reads this probe.
    @ObservationIgnored public private(set) var rowBodies = 0
    /// The last command sent, with a serial so the same command twice is two changes.
    public private(set) var command: (serial: Int, value: UIListCursor.Command)?
    /// The focused row of the last list that obeyed a command, as text.
    @ObservationIgnored public private(set) var focusedRow: String?
    /// The window a menu is placed in; the real key window when nil.
    @ObservationIgnored public var window: NSWindow?

    public init() {}

    public func send(_ command: UIListCursor.Command) {
        self.command = ((self.command?.serial ?? 0) + 1, command)
    }

    func countRowBody() { rowBodies += 1 }
    func focused(_ id: String?) { focusedRow = id }
}

extension EnvironmentValues {
    /// A test sets this to count row bodies and send keyboard commands.
    @Entry public var uiListProbe: UIListProbe? = nil
}

/// The standard long list. See the rules at the top of this file.
public struct UILongList<SectionID: Hashable & Sendable, Row: Identifiable & Equatable & Sendable, Header: View, RowContent: View>: View
where Row.ID: Sendable {
    let accessibilityLabel: String
    let sections: [UIListSection<SectionID, Row>]
    let selection: Set<Row.ID>
    let onToggle: ((Row.ID) -> Void)?
    let onActivate: ((Row.ID) -> Void)?
    let onMenu: ((Row.ID, UIRowMenu.Anchor) -> Void)?
    /// Anything besides the row and its flags that changes how the row looks (swift-audit Y). Part of a row's equality.
    let rowInputs: (any Hashable & Sendable)?
    let expands: Bool
    let now: Date?
    let rowHeight: UIListRowHeight
    let rowSpacing: CGFloat
    let sectionSpacing: CGFloat
    let header: (UIListSection<SectionID, Row>) -> Header
    let rowContent: (Row, UIListRowContext) -> RowContent

    @State private var cursor: Row.ID?
    @State private var expanded: Set<Row.ID> = []
    /// Where the focused row is in the window, for its menu. Not observed: nothing draws it.
    @State private var anchor = UIListRowFrame()
    @FocusState private var hasFocus: Bool
    @Environment(\.uiListProbe) private var probe

    /// - Parameters:
    ///   - selection: the checked rows. The list draws nothing for it; a row reads `context.isSelected`.
    ///   - onToggle: the screen's own guarded "check or uncheck" (Space, the checkbox). Nil: no selection.
    ///   - onActivate: Return, and a click on the row: opens the row (Overview). Nil: Return shows the details.
    ///   - onMenu: Control-Return: the focused row's actions menu (Overview's "…"), with the point to open it at.
    ///   - rowInputs: what a row's builder captures that is not the row: a value that, when it changes, redraws every row
    ///     on screen (Overview's "can act"). Rows are otherwise redrawn only when their own value or flags change.
    ///   - expands: rows have details that Return, Right and Left show and hide (`context.isExpanded`).
    ///   - now: the minute clock the rows word ages at, if they do (`context.now`).
    ///   - sectionSpacing: the gap above every section heading but the first.
    public init(
        _ accessibilityLabel: String,
        sections: [UIListSection<SectionID, Row>],
        selection: Set<Row.ID> = [],
        onToggle: ((Row.ID) -> Void)? = nil,
        onActivate: ((Row.ID) -> Void)? = nil,
        onMenu: ((Row.ID, UIRowMenu.Anchor) -> Void)? = nil,
        rowInputs: (any Hashable & Sendable)? = nil,
        expands: Bool = true,
        now: Date? = nil,
        rowHeight: UIListRowHeight,
        rowSpacing: CGFloat = 0,
        sectionSpacing: CGFloat = 0,
        @ViewBuilder header: @escaping (UIListSection<SectionID, Row>) -> Header,
        @ViewBuilder row: @escaping (Row, UIListRowContext) -> RowContent
    ) {
        self.accessibilityLabel = accessibilityLabel
        self.sections = sections
        self.selection = selection
        self.onToggle = onToggle
        self.onActivate = onActivate
        self.onMenu = onMenu
        self.rowInputs = rowInputs
        self.expands = expands
        self.now = now
        self.rowHeight = rowHeight
        self.rowSpacing = rowSpacing
        self.sectionSpacing = sectionSpacing
        self.header = header
        self.rowContent = row
    }

    public var body: some View {
        // The reader sits inside the page's scroll view; `scrollTo` scrolls the nearest enclosing one.
        ScrollViewReader { proxy in
            LazyVStack(alignment: .leading, spacing: rowSpacing) {
                ForEach(sections) { section in
                    Section {
                        // Lazy, so placing the rows copies no array. The explicit id is the `ForEach`'s own, which
                        // is what `scrollTo` finds a row by before it is built.
                        ForEach(section.rows.lazy.map { UIListPlacedRow(section: section.id, row: $0) }) { placed in
                            let row = placed.row
                            UIListRowHost(
                                row: row, context: context(for: row.id), height: rowHeight, opensOnClick: onActivate != nil,
                                inputs: rowInputs, reportsFrame: onMenu != nil && cursor == row.id, frameSink: anchor,
                                probe: probe, onClick: { click(row.id) }, content: rowContent
                            )
                            .equatable()
                            .id(placed.id)
                        }
                    } header: {
                        header(section)
                            .padding(.top, section.id == sections.first?.id ? 0 : sectionSpacing)
                    }
                }
            }
            .focusable()
            .focused($hasFocus)
            .focusEffectDisabled()
            .onKeyPress(keys: [.upArrow, .downArrow, .leftArrow, .rightArrow, .space, .return]) { press in
                guard let command = UIListCursor.command(for: press.key, modifiers: press.modifiers),
                      UIListCursor.handles(command, abilities)
                else { return .ignored }
                perform(command, proxy)
                return .handled
            }
            .onChange(of: hasFocus) { _, focused in
                // The ring appears on the first row when the list takes focus with Tab; it does not scroll there.
                if focused, cursor.map({ !ids.contains($0) }) ?? true { cursor = ids.first }
            }
            .onChange(of: probe?.command?.serial) { _, _ in
                guard let command = probe?.command?.value else { return }
                hasFocus = true
                perform(command, proxy)
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(accessibilityLabel)
        }
    }

    private var abilities: UIListCursor.Abilities {
        UIListCursor.Abilities(selects: onToggle != nil, opens: onActivate != nil, expands: expands, hasMenu: onMenu != nil)
    }

    private var ids: [Row.ID] { sections.flatMap { $0.rows.map(\.id) } }

    private func context(for id: Row.ID) -> UIListRowContext {
        var toggleSelection: (@MainActor () -> Void)?
        if let onToggle { toggleSelection = { onToggle(id) } }
        let expand: @MainActor () -> Void = { toggleExpansion(id) }
        return UIListRowContext(
            isSelected: selection.contains(id), isFocused: hasFocus && cursor == id, isExpanded: expanded.contains(id),
            now: now, toggleSelection: toggleSelection, toggleExpansion: expand)
    }

    private func toggleExpansion(_ id: Row.ID) {
        if !expanded.insert(id).inserted { expanded.remove(id) }
    }

    private func click(_ id: Row.ID) {
        cursor = id
        hasFocus = true
        onActivate?(id)
    }

    private func perform(_ command: UIListCursor.Command, _ proxy: ScrollViewProxy) {
        // Everything but a move acts on the cursor's row, and only while that row is still listed.
        let live = UIListCursor.live(ids, cursor)
        switch command {
        case .move(let delta):
            guard let next = UIListCursor.moved(ids, from: cursor, by: delta) else { return }
            cursor = next
            // No anchor: scrolls only as far as needed to show the row.
            if let section = sections.first(where: { $0.rows.contains { $0.id == next } }) {
                proxy.scrollTo(UIListRowID(section: section.id, row: next))
            }
        case .toggleSelection:
            if let live { onToggle?(live) }
        case .activate:
            guard let live else { return }
            if let onActivate { onActivate(live) } else { toggleExpansion(live) }
        case .expand:
            if let live { expanded.insert(live) }
        case .collapse:
            if let live { expanded.remove(live) }
        case .showMenu:
            if let live {
                onMenu?(live, UIRowMenu.screenAnchor(forRowFrame: anchor.frame(of: live), in: probe?.window ?? NSApp.keyWindow))
            }
        }
        probe?.focused(cursor.map { "\($0)" })
    }
}

/// The focused row's frame in the window, written by that row alone and read when its menu is asked for.
@MainActor
final class UIListRowFrame {
    private var id: AnyHashable?
    private var frame: CGRect?

    func set(_ id: AnyHashable, _ frame: CGRect) {
        self.id = id
        self.frame = frame
    }

    func frame(of id: some Hashable) -> CGRect? { self.id == AnyHashable(id) ? frame : nil }
}

/// One row: its height rule, the focus ring, hover for rows that open on click, and the equality that lets an
/// unchanged row skip its body.
struct UIListRowHost<Row: Identifiable & Equatable & Sendable, Content: View>: View, Equatable {
    let row: Row
    let context: UIListRowContext
    let height: UIListRowHeight
    let opensOnClick: Bool
    let inputs: (any Hashable & Sendable)?
    /// This row is the cursor's and the list has a menu: it reports its frame (the others pay nothing).
    let reportsFrame: Bool
    let frameSink: UIListRowFrame
    let probe: UIListProbe?
    let onClick: @MainActor () -> Void
    let content: (Row, UIListRowContext) -> Content
    @State private var hovering = false

    private nonisolated static func erased<T: Hashable>(_ value: T) -> AnyHashable { AnyHashable(value) }
    private nonisolated static func erased(_ value: (any Hashable & Sendable)?) -> AnyHashable? { value.map { erased($0) } }

    nonisolated static func == (a: Self, b: Self) -> Bool {
        a.row == b.row && a.context == b.context && a.height == b.height && a.opensOnClick == b.opensOnClick
            && Self.erased(a.inputs) == Self.erased(b.inputs) && a.reportsFrame == b.reportsFrame
    }

    var body: some View {
        let _ = probe?.countRowBody()
        let shown = context.hovered(opensOnClick && hovering)
        return sized(content(row, shown))
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
            // A click puts the focus ring on the row; in a list that opens rows it opens this one. A drawn control in
            // the row (checkbox, "…", Details) takes its own click first.
            .onTapGesture { onClick() }
            .modifier(UIListHover(isOn: opensOnClick, hovering: $hovering))
            .overlay { focusRing }
            .background { if reportsFrame { frameReader } }
            .accessibilityElement(children: .contain)
            .accessibilityAddTraits(context.isSelected ? .isSelected : [])
    }

    /// Reports this row's frame in the window while it is the cursor's. A background, so the row's own views keep their
    /// identity when the cursor arrives or leaves.
    private var frameReader: some View {
        let id = AnyHashable(row.id)
        let sink = frameSink
        return Color.clear.onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { sink.set(id, $0) }
    }

    @ViewBuilder private var focusRing: some View {
        if context.isFocused {
            RoundedRectangle(cornerRadius: UIShape.rowRadius)
                .strokeBorder(Color(nsColor: .keyboardFocusIndicatorColor), lineWidth: 2)
                .accessibilityHidden(true)
        }
    }

    @ViewBuilder private func sized<V: View>(_ view: V) -> some View {
        switch height {
        case .fixed(let h): view.frame(height: h, alignment: .top).clipped()
        case .selfSizing(let minimum): view.frame(minHeight: minimum, alignment: .top)
        }
    }
}

/// Hover tracking only in a list whose rows open on click: other lists add nothing per row.
private struct UIListHover: ViewModifier {
    let isOn: Bool
    @Binding var hovering: Bool

    func body(content: Content) -> some View {
        if isOn {
            content.onHover { hovering = $0 }
        } else {
            content
        }
    }
}
