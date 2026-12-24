import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleCleanup

/// Issue #966: a row that changes section while the page is on screen is drawn, read by VoiceOver and submitted as what
/// it is now. The page is hosted the AppKit way in a window that is never shown; rows are moved by a refresh, and what is
/// checked is what was drawn (the accessibility tree and the pixels), not only the model.
@MainActor
final class CleanupSectionMoveTests: XCTestCase {
    /// Which section each worktree of one answer is in.
    struct Listing {
        let ready: [String]
        let review: [String]
        var current: [String] = []
        var names: [String] { CleanupSectionMoveTests.order.filter { (ready + review + current).contains($0) } }
    }

    /// "leaves" and "arrives" swap sections between the two; "stays" and "blocked" never move.
    static let before = Listing(ready: ["stays", "leaves"], review: ["arrives", "blocked"])
    static let after = Listing(ready: ["stays", "arrives"], review: ["leaves", "blocked"])
    nonisolated static let order = ["stays", "leaves", "arrives", "blocked", "recent"]
    static let readyWhy = "Merged into main, clean, idle 46 days"
    static let reviewNote = "Merge not confirmed against main"
    static let currentNote = "Used recently"

    static func id(_ name: String) -> String { "wt_\(name)" }

    func answer(_ listing: Listing) throws -> CandidatesResult {
        try golden("cleanup.candidates") { r in
            let base = (r["candidates"] as! [[String: Any]])[0]
            r["candidates"] = listing.names.enumerated().map { i, name -> [String: Any] in
                let ready = listing.ready.contains(name)
                let current = listing.current.contains(name)
                var c = base
                var w = c["worktree"] as! [String: Any]
                w["id"] = Self.id(name)
                w["branch"] = "feature/\(name)"
                w["path"] = "/Users/dev/code/acme-worktrees/\(name)"
                var merge = w["merge"] as! [String: Any]
                merge["state"] = ready ? "included" : "not_confirmed"
                w["merge"] = merge
                var activity = w["activity"] as! [String: Any]
                activity["last_observed"] = "2026-10-\(10 + i)T09:00:00Z"
                w["activity"] = activity
                w["cleanup"] = [
                    "group": current ? "current" : ready ? "ready_to_remove" : "needs_review",
                    "reasons": current
                        ? ["recently_active"]
                        : ready ? ["idle_beyond_threshold", "integration_confirmed"] : ["integration_unconfirmed"],
                ]
                c["worktree"] = w
                c["selectable"] = ready
                return c
            }
        }
    }

    /// The page and its action bar, in the window's page shape.
    struct Screen: View {
        let model: CleanupModel
        var body: some View {
            ProbePage {
                VStack(spacing: 0) {
                    CleanupView(model: model)
                    CleanupActionBar(model: model)
                }
            }
        }
    }

    override func setUp() async throws { Self.buildAccessibilityTree(true) }
    override func tearDown() async throws { Self.buildAccessibilityTree(false) }

    /// SwiftUI builds its accessibility tree only when a client asks. This asks for this test process alone, as an
    /// assistive app would; no system setting changes.
    private static func buildAccessibilityTree(_ on: Bool) {
        NSApplication.shared.accessibilitySetValue(on, forAttribute: NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface"))
    }

    private func host(_ model: CleanupModel, _ keys: UIListProbe? = nil) -> ScrollCostProbe {
        ScrollCostProbe(Screen(model: model).environment(\.uiListProbe, keys), height: 1_000)
    }

    private func refresh(
        _ model: CleanupModel, _ performer: FakePerformer, _ listing: Listing, _ page: ScrollCostProbe
    ) async throws {
        performer.candidatesResult = .success(try answer(listing))
        await model.refresh()
        page.settle(0.2)
    }

    /// Every part of one state: the model, the checkboxes and words VoiceOver reads, the count, and the pixels.
    private func assertShows(
        _ listing: Listing, selected: Set<String>, _ model: CleanupModel, _ page: ScrollCostProbe,
        _ step: String, file: StaticString = #filePath, line: UInt = #line
    ) throws {
        page.settle(0.2)
        XCTAssertEqual(model.selection, Set(selected.map(Self.id)), "\(step): model", file: file, line: line)
        let tree = AXNode.tree(page.host)
        for name in listing.names {
            let boxes = tree.filter { $0.label == "Select \(name)" }
            XCTAssertEqual(boxes.count, 1, "\(step): one checkbox for \(name)", file: file, line: line)
            guard let box = boxes.first else { continue }
            let ready = listing.ready.contains(name)
            // The drawn checkbox is a toggle that VoiceOver reads as a button or a checkbox, never as plain text.
            XCTAssertTrue(["AXButton", "AXCheckBox"].contains(box.role ?? ""), "\(step): \(name) role \(box.role ?? "nil")", file: file, line: line)
            XCTAssertEqual(box.value, selected.contains(name) ? "checked" : "unchecked", "\(step): \(name)", file: file, line: line)
            XCTAssertEqual(box.isEnabled, ready, "\(step): \(name) enabled", file: file, line: line)
            let note = listing.current.contains(name) ? Self.currentNote : Self.reviewNote
            XCTAssertEqual(box.help ?? "", ready ? "" : "Cannot be selected: \(note)", "\(step): \(name) help", file: file, line: line)
        }
        XCTAssertEqual(tree.filter { $0.says(Self.readyWhy) }.count, listing.ready.count, "\(step): ready sentences", file: file, line: line)
        XCTAssertEqual(tree.filter { $0.says(Self.reviewNote) }.count, listing.review.count, "\(step): review reasons", file: file, line: line)
        XCTAssertEqual(tree.filter { $0.says(Self.currentNote) }.count, listing.current.count, "\(step): current reasons", file: file, line: line)
        let count = selected.isEmpty ? "Nothing selected" : "\(selected.count) selected"
        XCTAssertTrue(tree.contains { $0.says(count) }, "\(step): the bar says \(count)", file: file, line: line)
        for button in ["Review removal…", "Clear"] {
            let found = tree.first { $0.label == button }
            XCTAssertEqual(found?.isEnabled, !selected.isEmpty, "\(step): \(button) enabled", file: file, line: line)
        }

        // A page built now from the same model is what the screen should look like. A row kept from the section it
        // left draws the old sentence or the old box, and differs.
        let fresh = host(model)
        defer { fresh.close() }
        fresh.settle(0.2)
        let differing = try Self.differingBytes(
            try XCTUnwrap(page.image(appearance: .aqua)), try XCTUnwrap(fresh.image(appearance: .aqua)))
        if differing != 0 { try diagnose(model, page, fresh, step) }
        XCTAssertEqual(differing, 0, "\(step): the rows on screen are not the rows a new page draws", file: file, line: line)
    }

    /// TEMPORARY, not to be merged: says on the hosted runner what differs, since it does not happen locally.
    private static var dumped = Set<Int>()

    private func diagnose(_ model: CleanupModel, _ page: ScrollCostProbe, _ fresh: ScrollCostProbe, _ step: String) throws {
        func facts(_ p: ScrollCostProbe) -> String {
            let sv = p.listScrollView
            return "window=\(p.host.window?.frame ?? .zero) scale=\(p.host.window?.backingScaleFactor ?? 0) host=\(p.host.bounds) "
                + "scroller style=\(sv?.scrollerStyle.rawValue ?? -1) has=\(sv?.hasVerticalScroller ?? false) "
                + "hidden=\(sv?.verticalScroller?.isHidden ?? true) clip=\(sv?.contentView.bounds ?? .zero) doc=\(sv?.documentView?.frame ?? .zero)"
        }
        func box(_ a: NSBitmapImageRep, _ b: NSBitmapImageRep) throws -> String {
            let x = try XCTUnwrap(a.bitmapData), y = try XCTUnwrap(b.bitmapData)
            var minX = Int.max, minY = Int.max, maxX = -1, maxY = -1, pixels = 0, largest = 0
            for row in 0..<a.pixelsHigh {
                for col in 0..<a.pixelsWide {
                    let i = row * a.bytesPerRow + col * 4
                    let d = (0..<4).map { abs(Int(x[i + $0]) - Int(y[i + $0])) }.max()!
                    if d > 0 {
                        pixels += 1; largest = max(largest, d)
                        minX = min(minX, col); maxX = max(maxX, col); minY = min(minY, row); maxY = max(maxY, row)
                    }
                }
            }
            return "pixels=\(pixels) largest=\(largest) x=\(minX)...\(maxX) y=\(minY)...\(maxY) of \(a.pixelsWide)x\(a.pixelsHigh)"
        }
        let pageImage = try XCTUnwrap(page.image(appearance: .aqua))
        let freshImage = try XCTUnwrap(fresh.image(appearance: .aqua))
        let second = host(model)
        defer { second.close() }
        second.settle(0.2)
        let secondImage = try XCTUnwrap(second.image(appearance: .aqua))
        print("DIAG \(step): screen=\(NSScreen.main?.frame ?? .zero) page-fresh {\(try box(pageImage, freshImage))}")
        print("DIAG \(step): fresh-fresh {\(try box(freshImage, secondImage))}")
        page.settle(1); fresh.settle(1)
        let pageLater = try XCTUnwrap(page.image(appearance: .aqua)), freshLater = try XCTUnwrap(fresh.image(appearance: .aqua))
        print("DIAG \(step): after 1 s page-fresh {\(try box(pageLater, freshLater))} "
            + "page-page {\(try box(pageImage, pageLater))} fresh-fresh {\(try box(freshImage, freshLater))}")
        print("DIAG \(step): page {\(facts(page))}")
        print("DIAG \(step): fresh {\(facts(fresh))}")
        guard Self.dumped.insert(NSScroller.preferredScrollerStyle.rawValue).inserted else { return }
        for (name, image) in [("page", pageImage), ("fresh", freshImage)] {
            let text = try XCTUnwrap(image.representation(using: .png, properties: [:])).base64EncodedString()
            let key = "PNG-\(NSScroller.preferredScrollerStyle.rawValue)-\(name)"
            var at = text.startIndex, n = 0
            while at < text.endIndex {
                let end = text.index(at, offsetBy: 4_000, limitedBy: text.endIndex) ?? text.endIndex
                print("\(key) \(n) \(text[at..<end])")
                at = end; n += 1
            }
        }
    }

    private static func differingBytes(_ a: NSBitmapImageRep, _ b: NSBitmapImageRep) throws -> Int {
        XCTAssertEqual(a.bytesPerPlane, b.bytesPerPlane)
        let x = try XCTUnwrap(a.bitmapData), y = try XCTUnwrap(b.bitmapData)
        return (0..<min(a.bytesPerPlane, b.bytesPerPlane)).reduce(0) { $0 + (x[$1] == y[$1] ? 0 : 1) }
    }

    /// VoiceOver's default action on the one element with this label.
    private func press(_ label: String, _ page: ScrollCostProbe, file: StaticString = #filePath, line: UInt = #line) throws {
        let element = try XCTUnwrap(
            AXNode.tree(page.host).first { $0.label == label }, "no element labelled \(label)", file: file, line: line)
        element.press()
        page.settle()
    }

    /// The hosted runner draws legacy scrollers and a Mac with a trackpad overlay ones, so both are run everywhere.
    private func underBothScrollerStyles(_ body: (String) async throws -> Void) async throws {
        for (style, name) in [(NSScroller.Style.overlay, "overlay"), (.legacy, "legacy")] {
            try await ScrollerStyle.with(style) { try await body("\(name) scrollers") }
        }
    }

    func testRowsMovedBetweenSectionsBothWaysAreDrawnReadAndSubmittedAsTheyAreNow() async throws {
        try await underBothScrollerStyles { try await rowsMovedBothWays($0) }
    }

    private func rowsMovedBothWays(_ scrollers: String) async throws {
        let performer = try FakePerformer(candidates: .success(try answer(Self.before)))
        let model = CleanupModel(performer: performer)
        await model.refresh()
        let page = host(model)
        defer { page.close() }
        XCTAssertTrue(page.isOffscreen)

        try press("Select stays", page)
        try press("Select leaves", page)
        try assertShows(Self.before, selected: ["stays", "leaves"], model, page, "first list, \(scrollers)")

        // One row each way in one answer: the checked one stops being eligible, a blocked one becomes eligible.
        try await refresh(model, performer, Self.after, page)
        try assertShows(Self.after, selected: ["stays"], model, page, "after the move, \(scrollers)")
        // The reverse case as seen: with the other checked row unticked, nothing may still look checked.
        try press("Select stays", page)
        try assertShows(Self.after, selected: [], model, page, "the last eligible row unticked, \(scrollers)")
        try press("Select stays", page)

        try press("Select arrives", page)
        try assertShows(Self.after, selected: ["stays", "arrives"], model, page, "arrived row checked, \(scrollers)")
        try press("Select leaves", page)
        try assertShows(Self.after, selected: ["stays", "arrives"], model, page, "blocked row ignores a press, \(scrollers)")
        try press("Select arrives", page)
        try assertShows(Self.after, selected: ["stays"], model, page, "arrived row unchecked, \(scrollers)")

        model.clearSelection()
        try assertShows(Self.after, selected: [], model, page, "cleared, \(scrollers)")
        model.selectGroup(.readyToRemove)
        try assertShows(Self.after, selected: ["stays", "arrives"], model, page, "select all ready, \(scrollers)")

        await model.review()
        XCTAssertEqual(performer.calls.last, "remove wt_arrives,wt_stays dry=true", "only eligible rows are submitted")
        model.cancel()
        try assertShows(Self.after, selected: ["stays", "arrives"], model, page, "review cancelled, \(scrollers)")

        // Back again: a section the row has been in before must not bring its old drawing back.
        try await refresh(model, performer, Self.before, page)
        try assertShows(Self.before, selected: ["stays"], model, page, "moved back, \(scrollers)")
        try press("Select leaves", page)
        try assertShows(Self.before, selected: ["stays", "leaves"], model, page, "returned row checked, \(scrollers)")
        try press("Select arrives", page)
        try assertShows(Self.before, selected: ["stays", "leaves"], model, page, "returned blocked row ignores a press, \(scrollers)")

        // And a second time round, still the same page.
        try await refresh(model, performer, Self.after, page)
        try assertShows(Self.after, selected: ["stays"], model, page, "moved again, \(scrollers)")
        await model.review()
        XCTAssertEqual(performer.calls.last, "remove wt_stays dry=true")
        model.cancel()
        XCTAssertFalse(performer.calls.contains { $0.hasSuffix("dry=false") }, "nothing was removed")
    }

    /// Issue #968 lists current rows, so a worktree in use again moves to a section where it used to disappear.
    func testARowThatBecomesCurrentWhileShownIsDrawnUncheckedAndIsNotSubmitted() async throws {
        try await underBothScrollerStyles { try await aRowBecomesCurrent($0) }
    }

    private func aRowBecomesCurrent(_ scrollers: String) async throws {
        let before = Listing(ready: ["stays", "leaves"], review: ["blocked"], current: ["recent"])
        let after = Listing(ready: ["stays"], review: ["blocked"], current: ["leaves", "recent"])
        let performer = try FakePerformer(candidates: .success(try answer(before)))
        let model = CleanupModel(performer: performer)
        await model.refresh()
        model.setShowCurrent(true)
        let page = host(model)
        defer { page.close() }
        try press("Select stays", page)
        try press("Select leaves", page)
        try assertShows(before, selected: ["stays", "leaves"], model, page, "both checked, \(scrollers)")

        try await refresh(model, performer, after, page)
        try assertShows(after, selected: ["stays"], model, page, "one is in use again, \(scrollers)")
        try press("Select leaves", page)
        try assertShows(after, selected: ["stays"], model, page, "a current row ignores a press, \(scrollers)")
        await model.review()
        XCTAssertEqual(performer.calls.last, "remove wt_stays dry=true")
        model.cancel()

        try await refresh(model, performer, before, page)
        try assertShows(before, selected: ["stays"], model, page, "idle again, \(scrollers)")
        try press("Select leaves", page)
        try assertShows(before, selected: ["stays", "leaves"], model, page, "can be checked again, \(scrollers)")
    }

    func testSpaceOnARowThatChangedSectionActsOnWhatTheRowIsNow() async throws {
        let performer = try FakePerformer(candidates: .success(try answer(Self.before)))
        let model = CleanupModel(performer: performer)
        await model.refresh()
        let keys = UIListProbe()
        let page = host(model, keys)
        defer { page.close() }
        try await refresh(model, performer, Self.after, page)

        func space(on name: String) {
            for _ in Self.order { keys.send(.move(-1)); page.settle(0.01) }
            for _ in Self.order where keys.focusedRow != Self.id(name) { keys.send(.move(1)); page.settle(0.01) }
            XCTAssertEqual(keys.focusedRow, Self.id(name))
            keys.send(.toggleSelection)
            page.settle()
        }
        space(on: "arrives")
        XCTAssertEqual(model.selection, [Self.id("arrives")])
        space(on: "leaves")
        XCTAssertEqual(model.selection, [Self.id("arrives")], "a row that became blocked is not selected")
    }
}

/// One element of the hosted accessibility tree, read in process. SwiftUI's nodes are not all `NSAccessibilityProtocol`,
/// so each question is asked by selector.
@MainActor
private struct AXNode {
    let object: NSObject

    /// Every element under `root`, once.
    static func tree(_ root: NSObject) -> [AXNode] {
        var seen = Set<ObjectIdentifier>()
        var out: [AXNode] = []
        var queue = [root]
        while let next = queue.popLast() {
            guard seen.insert(ObjectIdentifier(next)).inserted else { continue }
            let node = AXNode(object: next)
            out.append(node)
            queue.append(contentsOf: (node.ask("accessibilityChildren") as? [NSObject]) ?? [])
        }
        return out
    }

    private func ask(_ name: String) -> Any? {
        let selector = NSSelectorFromString(name)
        guard object.responds(to: selector) else { return nil }
        return object.perform(selector)?.takeUnretainedValue()
    }

    private func askBool(_ name: String) -> Bool {
        let selector = NSSelectorFromString(name)
        guard object.responds(to: selector) else { return false }
        typealias Method = @convention(c) (NSObject, Selector) -> Bool
        return unsafeBitCast(object.method(for: selector), to: Method.self)(object, selector)
    }

    var label: String? { ask("accessibilityLabel") as? String }
    var value: String? { ask("accessibilityValue") as? String }
    var role: String? { ask("accessibilityRole") as? String }
    var help: String? { ask("accessibilityHelp") as? String }
    var isEnabled: Bool { askBool("isAccessibilityEnabled") }
    func says(_ words: String) -> Bool { label == words || value == words }
    func press() { _ = askBool("accessibilityPerformPress") }
}
