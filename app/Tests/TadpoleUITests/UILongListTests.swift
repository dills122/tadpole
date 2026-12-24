import AppKit
import Observation
import SwiftUI
import XCTest
import TadpoleTestSupport
@testable import TadpoleUI

/// The standard long list and its lean row kit (issue #697). Every list here is hosted the AppKit way, in a window that
/// is never shown; keys are sent through `UIListProbe` because no key event reaches an offscreen window.
@MainActor
final class UILongListTests: XCTestCase {
    // MARK: The keyboard model (pure)

    func testKeysMapToTheOwnersKeyboardModel() {
        XCTAssertEqual(UIListCursor.command(for: .downArrow, modifiers: []), .move(1))
        XCTAssertEqual(UIListCursor.command(for: .upArrow, modifiers: []), .move(-1))
        XCTAssertEqual(UIListCursor.command(for: .space, modifiers: []), .toggleSelection)
        XCTAssertEqual(UIListCursor.command(for: .return, modifiers: []), .activate)
        XCTAssertEqual(UIListCursor.command(for: .return, modifiers: [.control]), .showMenu)
        XCTAssertEqual(UIListCursor.command(for: .rightArrow, modifiers: []), .expand)
        XCTAssertEqual(UIListCursor.command(for: .leftArrow, modifiers: []), .collapse)
        // Replay an arrow's numeric pad + system function flags. SwiftUI's deprecated
        // function flag is bit 6, outside EventModifiers.all [measured, Swift 6.3.3, #712].
        let arrowFlags: EventModifiers = [.numericPad, EventModifiers(rawValue: 1 << 6)]
        XCTAssertEqual(UIListCursor.command(for: .downArrow, modifiers: arrowFlags), .move(1))
        XCTAssertEqual(UIListCursor.command(for: .return, modifiers: [.control, .capsLock, .numericPad]), .showMenu)
        XCTAssertNil(UIListCursor.command(for: .return, modifiers: [.control, .shift]))
        XCTAssertNil(UIListCursor.command(for: .rightArrow, modifiers: arrowFlags.union(.option)))
        // Anything with Command, Option or Shift goes on to the menus and the window (Tab, shortcuts).
        XCTAssertNil(UIListCursor.command(for: .downArrow, modifiers: [.command]))
        XCTAssertNil(UIListCursor.command(for: .space, modifiers: [.shift]))
        XCTAssertNil(UIListCursor.command(for: .return, modifiers: [.command]))
        XCTAssertNil(UIListCursor.command(for: .tab, modifiers: []))
        XCTAssertNil(UIListCursor.command(for: KeyEquivalent("a"), modifiers: []))
    }

    func testTheFocusRingMovesOneRowAndStopsAtTheEnds() {
        let ids = ["a", "b", "c"]
        XCTAssertNil(UIListCursor.moved([String](), from: nil, by: 1))
        XCTAssertEqual(UIListCursor.moved(ids, from: nil, by: 1), "a", "Down with no ring starts at the first row")
        XCTAssertEqual(UIListCursor.moved(ids, from: nil, by: -1), "c", "Up with no ring starts at the last row")
        XCTAssertEqual(UIListCursor.moved(ids, from: "a", by: 1), "b")
        XCTAssertEqual(UIListCursor.moved(ids, from: "c", by: 1), "c", "stops at the last row")
        XCTAssertEqual(UIListCursor.moved(ids, from: "a", by: -1), "a", "stops at the first row")
        XCTAssertEqual(UIListCursor.moved(ids, from: "gone", by: 1), "a", "a ring on a row that left starts again")
    }

    /// A key the list has no use for goes on to the window: a list of lines with nothing to check, open or show
    /// (a Cleanup sheet's) lets Space and Return reach the sheet's own buttons (review of #707).
    func testAListLetsGoOfKeysItHasNoUseFor() {
        let lines = UIListCursor.Abilities(selects: false, opens: false, expands: false, hasMenu: false)
        for command in [UIListCursor.Command.toggleSelection, .activate, .expand, .collapse, .showMenu] {
            XCTAssertFalse(UIListCursor.handles(command, lines), "\(command) goes on to the sheet")
        }
        XCTAssertTrue(UIListCursor.handles(.move(1), lines), "arrows still move the ring")
        let cleanup = UIListCursor.Abilities(selects: true, opens: false, expands: true, hasMenu: false)
        XCTAssertTrue(UIListCursor.handles(.toggleSelection, cleanup))
        XCTAssertTrue(UIListCursor.handles(.activate, cleanup), "Return shows the details")
        XCTAssertTrue(UIListCursor.handles(.expand, cleanup))
        XCTAssertFalse(UIListCursor.handles(.showMenu, cleanup))
        let overview = UIListCursor.Abilities(selects: false, opens: true, expands: false, hasMenu: true)
        XCTAssertFalse(UIListCursor.handles(.toggleSelection, overview), "Space goes on")
        XCTAssertTrue(UIListCursor.handles(.activate, overview))
        XCTAssertTrue(UIListCursor.handles(.showMenu, overview))
        XCTAssertFalse(UIListCursor.handles(.expand, overview))
    }

    /// The actions are not part of a row's value: a new closure for the same row does not redraw it.
    func testARowContextComparesItsFlagsOnly() {
        let a = UIListRowContext(isSelected: true, toggleSelection: {}, toggleExpansion: {})
        let b = UIListRowContext(isSelected: true, toggleSelection: nil, toggleExpansion: { print("other") })
        XCTAssertEqual(a, b)
        XCTAssertNotEqual(a, UIListRowContext(isSelected: false))
        XCTAssertNotEqual(a, UIListRowContext(isSelected: true, isFocused: true))
        XCTAssertNotEqual(a, UIListRowContext(isSelected: true, isExpanded: true))
        XCTAssertNotEqual(a, UIListRowContext(isSelected: true, isHovered: true))
    }

    // MARK: The lean row kit

    /// Increase Contrast draws a full-strength border, twice as thick; the box is the system's control colour.
    func testTheCheckboxBorderFollowsIncreaseContrast() {
        let light = UIListCheckboxStyle.resolve(colorScheme: .light, contrast: .standard)
        let dark = UIListCheckboxStyle.resolve(colorScheme: .dark, contrast: .standard)
        let lightHigh = UIListCheckboxStyle.resolve(colorScheme: .light, contrast: .increased)
        let darkHigh = UIListCheckboxStyle.resolve(colorScheme: .dark, contrast: .increased)
        XCTAssertEqual(light.borderWidth, 0.5)
        XCTAssertEqual(lightHigh.borderWidth, 1)
        XCTAssertEqual(lightHigh.border, .black)
        XCTAssertEqual(darkHigh.border, .white)
        XCTAssertNotEqual(light.border, dark.border)
        XCTAssertEqual(light.onFill, .accentColor, "checked is the accent colour, as the system box")
        XCTAssertEqual(light.boxFill, Color(nsColor: .controlColor))
        XCTAssertEqual(UIListCheckbox.box, 14, "the system's regular checkbox")
    }

    /// The "…" menu is built when clicked, with its separators and actions; building it opens nothing.
    func testTheRowMenuIsBuiltFromItsItems() {
        var fired: [String] = []
        let menu = UIRowMenu.make([
            UIRowMenuItem("Pause…") { fired.append("pause") }, nil, UIRowMenuItem("Remove from Tadpole…") { fired.append("remove") },
        ])
        XCTAssertEqual(menu.items.map(\.title), ["Pause…", "", "Remove from Tadpole…"])
        XCTAssertTrue(menu.items[1].isSeparatorItem)
        XCTAssertTrue(menu.items[0].isEnabled && menu.items[2].isEnabled)
        menu.performActionForItem(at: 2)
        menu.performActionForItem(at: 0)
        XCTAssertEqual(fired, ["remove", "pause"])
    }

    // MARK: A long list in the page, hosted the AppKit way

    struct Item: Identifiable, Equatable {
        let id: String
        let title: String
    }

    @Observable final class Model {
        var sections: [UIListSection<String, Item>]
        var selection: Set<String> = []
        var toggled: [String] = []
        var activated: [String] = []
        var menus: [String] = []
        /// Where each menu was asked to open.
        var anchors: [UIRowMenu.Anchor] = []
        /// Something besides the row that changes how it looks (Overview's `canAct`).
        var canAct = false
        /// Row id and expanded flag of every row body the list ran.
        @ObservationIgnored var drawn: [(String, Bool)] = []
        @ObservationIgnored var drawnCanAct: [(String, Bool)] = []

        init(_ n: Int) {
            let rows = (0..<n).map { Item(id: "r\($0)", title: "Row \($0)") }
            sections = [UIListSection(id: "first", rows: Array(rows.prefix(n / 2))), UIListSection(id: "second", rows: Array(rows.dropFirst(n / 2)))]
        }

        func toggle(_ id: String) {
            toggled.append(id)
            if !selection.insert(id).inserted { selection.remove(id) }
        }
    }

    struct Screen: View {
        let model: Model
        let opens: Bool
        var body: some View {
            // A plain value the row closure captures, as the cards capture `onRowAction`: not observed by the row.
            let canAct = model.canAct
            return UILongList(
                "Test rows", sections: model.sections, selection: model.selection, onToggle: { model.toggle($0) },
                onActivate: opens ? { model.activated.append($0) } : nil, onMenu: { id, anchor in model.menus.append(id); model.anchors.append(anchor) },
                rowInputs: canAct,
                rowHeight: .selfSizing(minimum: 44), rowSpacing: 8, sectionSpacing: 12
            ) { section in
                UISectionHeading(section.id)
            } row: { item, context in
                let _ = model.drawn.append((item.id, context.isExpanded))
                let _ = model.drawnCanAct.append((item.id, canAct))
                HStack {
                    UIListCheckbox(isOn: context.isSelected, label: "Select \(item.title)") { context.toggleSelection() }
                    Text(item.title).font(UIType.font(.body))
                    Spacer()
                    UIListRowButton(context.isExpanded ? "Hide details" : "Details", style: .plain) { context.toggleExpansion() }
                    UIRowMenuButton(label: "Actions for \(item.title)", help: "Actions") { [] }
                }
            }
        }
    }

    func probe(_ model: Model, opens: Bool = false, _ listProbe: UIListProbe? = nil) -> ScrollCostProbe {
        ScrollCostProbe(ProbePage { Screen(model: model, opens: opens) }.environment(\.uiListProbe, listProbe))
    }

    /// The kit's controls create no AppKit views: scrolling 4,800 pt through 2,000 rows builds what one row does.
    func testALeanListBuildsNoAppKitViewsPerRowAndEachRowOnce() {
        let one = probe(Model(1))
        let baseline = one.builtViews
        one.close()
        for n in ScrollBudget.rowCounts {
            let counter = UIListProbe()
            let p = probe(Model(n), counter)
            let before = counter.rowBodies
            let r = p.run("lean-list", rows: n)
            let bodies = counter.rowBodies - before
            p.close()
            XCTAssertTrue(r.scrolledPoints > 4_000, "\(r)")
            XCTAssertLessThanOrEqual(r.viewsScrolled, baseline + 10, "\(n) rows: \(r); one row: \(baseline)")
            let rowsPassed = r.scrolledPoints / (r.documentHeight / CGFloat(n))
            XCTAssertGreaterThan(bodies, 0, "the probe counts row bodies")
            XCTAssertLessThanOrEqual(Double(bodies) / Double(rowsPassed), 1.5, "\(n) rows: \(bodies) bodies for \(rowsPassed) rows")
        }
    }

    /// Checking one row runs that row's body, not every row on screen.
    func testCheckingOneRowRedrawsOneRow() {
        let model = Model(200)
        let counter = UIListProbe()
        let p = probe(model, counter)
        defer { p.close() }
        let before = counter.rowBodies
        model.toggle("r3")
        p.settle()
        XCTAssertEqual(model.selection, ["r3"])
        XCTAssertLessThanOrEqual(counter.rowBodies - before, 1, "only the checked row redraws")
        XCTAssertGreaterThanOrEqual(counter.rowBodies - before, 1, "the checked row redraws")
    }

    /// Down moves the ring and scrolls the page's own scroll view to it; Space checks the ring's row through the
    /// screen's action; Return opens it in a list that opens rows; Control-Return asks for its menu.
    func testTheKeyboardMovesTheRingScrollsToItAndActsOnIt() {
        let model = Model(400)
        let keys = UIListProbe()
        let p = probe(model, opens: true, keys)
        defer { p.close() }
        XCTAssertEqual(p.scrollOffset, 0)
        for _ in 0..<60 {
            keys.send(.move(1))
            p.settle(0.01)
        }
        XCTAssertEqual(keys.focusedRow, "r59")
        XCTAssertGreaterThan(p.scrollOffset, 1_000, "the ring's row was scrolled into view")
        keys.send(.toggleSelection)
        p.settle()
        XCTAssertEqual(model.toggled, ["r59"])
        XCTAssertEqual(model.selection, ["r59"])
        keys.send(.activate)
        p.settle()
        XCTAssertEqual(model.activated, ["r59"])
        keys.send(.showMenu)
        p.settle()
        XCTAssertEqual(model.menus, ["r59"])
        keys.send(.move(-1))
        p.settle()
        XCTAssertEqual(keys.focusedRow, "r58")
    }

    /// Return in a list that opens nothing shows the row's details; Right and Left show and hide them. The list keeps
    /// which rows are open, so a row scrolled far away and back is still open (a row's own state would be gone).
    func testDetailsStayOpenAfterTheRowScrollsAwayAndBack() {
        let model = Model(600)
        let keys = UIListProbe()
        let p = probe(model, keys)
        defer { p.close() }
        keys.send(.move(1))
        p.settle()
        keys.send(.activate)
        p.settle()
        XCTAssertEqual(model.drawn.last { $0.0 == "r0" }?.1, true, "Return opened the first row's details")
        XCTAssertEqual(model.toggled, [], "Return did not check anything")
        p.frame(to: p.maxOffset)
        p.settle(0.3)
        model.drawn = []
        p.frame(to: 0)
        p.settle()
        XCTAssertEqual(model.drawn.last { $0.0 == "r0" }?.1 ?? true, true, "still open after scrolling away and back")
        keys.send(.collapse)
        p.settle()
        XCTAssertEqual(model.drawn.last { $0.0 == "r0" }?.1, false, "Left closed it")
        keys.send(.expand)
        p.settle()
        XCTAssertEqual(model.drawn.last { $0.0 == "r0" }?.1, true, "Right opened it")
    }

    /// A row's place in the stack includes its section (issue #966). The keyboard still reaches a row that was never
    /// built, at the far end of the last section, and a row that moved section keeps its open details.
    func testTheRingReachesAnUnbuiltRowInAnotherSectionAndDetailsSurviveAMove() {
        let model = Model(600)
        let keys = UIListProbe()
        let p = probe(model, keys)
        defer { p.close() }
        keys.send(.move(-1))
        p.settle(0.3)
        XCTAssertEqual(keys.focusedRow, "r599")
        XCTAssertGreaterThan(p.scrollOffset, 10_000, "the last row was scrolled into view")
        keys.send(.expand)
        p.settle()
        // Its title changes with the move, so it has to be drawn again.
        let moved = Item(id: "r599", title: "Row 599, moved")
        model.drawn = []
        model.sections = [
            UIListSection(id: "first", rows: [moved] + model.sections[0].rows),
            UIListSection(id: "second", rows: Array(model.sections[1].rows.dropLast())),
        ]
        p.settle()
        p.frame(to: 0)
        p.settle(0.3)
        XCTAssertEqual(model.drawn.last { $0.0 == "r599" }?.1, true, "drawn in its new section, details still open")
    }

    // MARK: Review items AA, Y and A4 (swift-audit V2)

    /// AA: a cursor row that left the list (removed elsewhere, or filtered out) is not acted on. Return used to open
    /// the removed repository; Space, Right and Control-Return had the same hole.
    func testAKeyOnARowThatLeftTheListDoesNothing() {
        let model = Model(6)
        let keys = UIListProbe()
        let p = probe(model, opens: true, keys)
        defer { p.close() }
        keys.send(.move(1))
        p.settle()
        XCTAssertEqual(keys.focusedRow, "r0")
        model.sections = [
            UIListSection(id: "first", rows: model.sections[0].rows.filter { $0.id != "r0" }), model.sections[1],
        ]
        p.settle()
        for command in [UIListCursor.Command.activate, .toggleSelection, .showMenu, .expand] {
            keys.send(command)
            p.settle()
        }
        XCTAssertEqual(model.activated, [], "Return did not open a row that is gone")
        XCTAssertEqual(model.toggled, [])
        XCTAssertEqual(model.menus, [])
    }

    func testTheLiveCursorIsTheCursorOnlyWhileItsRowIsListed() {
        XCTAssertEqual(UIListCursor.live(["a", "b"], "b"), "b")
        XCTAssertNil(UIListCursor.live(["a", "b"], "c"))
        XCTAssertNil(UIListCursor.live(["a", "b"], nil))
        XCTAssertNil(UIListCursor.live([String](), "a"))
    }

    /// Y: something besides the row that changes its look (a card's "…" when `canAct` flips) redraws the row, though
    /// the row's data and flags are equal.
    func testRowInputsRedrawARowWhoseDataDidNotChange() {
        let model = Model(4)
        let p = probe(model)
        defer { p.close() }
        XCTAssertEqual(model.drawnCanAct.last { $0.0 == "r0" }?.1, false)
        model.canAct = true
        p.settle()
        XCTAssertEqual(model.drawnCanAct.last { $0.0 == "r0" }?.1, true, "r0 was drawn again with the new input")
    }

    /// A4: Control-Return opens the menu at the focused row, not at the pointer.
    func testControlReturnAsksForTheMenuAtTheFocusedRow() throws {
        let model = Model(40)
        let keys = UIListProbe()
        let p = probe(model, opens: true, keys)
        defer { p.close() }
        keys.window = p.host.window
        keys.send(.move(1))
        p.settle()
        keys.send(.showMenu)
        p.settle()
        keys.send(.move(1))
        p.settle()
        keys.send(.move(1))
        p.settle()
        keys.send(.showMenu)
        p.settle()
        XCTAssertEqual(model.menus, ["r0", "r2"])
        guard case .screen(let first) = model.anchors[0], case .screen(let third) = model.anchors[1] else {
            return XCTFail("the menu was asked for at the pointer: \(model.anchors)")
        }
        let frame = try XCTUnwrap(p.host.window?.frame)
        XCTAssertTrue(frame.contains(first) && frame.contains(third), "\(first) \(third) in \(frame)")
        XCTAssertLessThan(third.y, first.y, "two rows further down the page is lower on the screen")
    }

    func testTheMenuAnchorFollowsTheRowFrameInTheWindow() throws {
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: Color.clear)
        XCTAssertFalse(window.isVisible)
        let a = UIRowMenu.screenAnchor(forRowFrame: CGRect(x: 10, y: 20, width: 300, height: 40), in: window)
        let b = UIRowMenu.screenAnchor(forRowFrame: CGRect(x: 10, y: 120, width: 300, height: 40), in: window)
        guard case .screen(let pa) = a, case .screen(let pb) = b else { return XCTFail("\(a) \(b)") }
        XCTAssertEqual(pa.y - pb.y, 100, accuracy: 0.5, "100 pt lower in the page is 100 pt lower on the screen")
        XCTAssertEqual(pa.x, pb.x, accuracy: 0.5)
        XCTAssertTrue(window.frame.contains(pa) && window.frame.contains(pb))
        XCTAssertEqual(UIRowMenu.screenAnchor(forRowFrame: .zero, in: nil), .pointer, "no window: the pointer, as before")
        XCTAssertEqual(UIRowMenu.screenAnchor(forRowFrame: nil, in: window), .pointer, "no frame known: the pointer")
    }

    // MARK: L1: the page that holds a long list, hosted as AppKit hosts it

    /// The list lives in the page's scroll view: whatever AppKit proposes (zero, nothing, a window, a huge size), the
    /// page answers a finite size that does not grow with the rows, so a window is never sized to a 10,000-row list.
    func testThePageAnswersEveryProposalWithoutGrowingWithTheRows() {
        var answers: [Int: HostedRoot.Sizes] = [:]
        for n in [1, 200, 10_000] {
            let root = HostedRoot(ProbePage { Screen(model: Model(n), opens: false) }, width: 890, height: 640)
            XCTAssertTrue(root.isOffscreen)
            let s = root.sizes(finite: CGSize(width: 890, height: 640))
            root.close()
            print(s)
            XCTAssertTrue(s.allFinite, "\(n) rows: \(s)")
            XCTAssertEqual(s.finite.height, 640, accuracy: 0.5, "\(n) rows: the page fills a finite proposal")
            XCTAssertLessThan(s.unspecified.height, 1_000, "\(n) rows: the page's own size is not the list's height")
            answers[n] = s
        }
        XCTAssertEqual(answers[10_000]?.unspecified, answers[200]?.unspecified, "10,000 rows answer as 200 do")
        XCTAssertEqual(answers[10_000]?.zero, answers[1]?.zero, "a zero-height proposal answers the same whatever the rows")
    }
}
