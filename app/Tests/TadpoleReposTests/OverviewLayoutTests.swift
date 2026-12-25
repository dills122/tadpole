import AppKit
import SwiftUI
import XCTest
import TadpoleClient
@testable import TadpoleRepos
import TadpoleTestSupport
import TadpoleUI

/// UI-3 (docs/design/app-ui.md 4.6.2): the Overview as cards. A card is at least 64 pt tall, its
/// chevron sits on its trailing edge and its actions menu just left of it, cards do not overlap, and
/// every state (one repository, two disks, paused, moved, offline, empty, loading, failed) draws. Real
/// layout, read from frames after a layout pass.
@MainActor
final class OverviewLayoutTests: XCTestCase {
    func list(_ edit: (inout [String: Any]) -> Void = { _ in }) throws -> ReposListResult {
        let data = try Data(contentsOf: goldenURL("repos.list.response.json"))
        var result = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])["result"] as! [String: Any]
        edit(&result)
        return try TadpoleCoding.makeDecoder().decode(
            ReposListResult.self, from: JSONSerialization.data(withJSONObject: result))
    }

    func presentation(_ edit: (inout [String: Any]) -> Void = { _ in }) throws -> ReposPresentation {
        .make(list: try list(edit), attention: [])
    }

    final class Held { var windows: [NSWindow] = [] }
    let held = Held()

    override func tearDown() async throws {
        for w in held.windows { w.contentView = nil; w.orderOut(nil) }
        held.windows = []
    }

    struct Laid {
        let host: NSHostingView<AnyView>
        let frames: [String: CGRect]
    }

    func lay<V: View>(_ view: V, width: CGFloat = 720) -> Laid {
        var captured: [String: CGRect] = [:]
        let root = AnyView(view.padding(20).frame(width: width).onPreferenceChange(RepoCardFramesKey.self) { captured = $0 })
        let host = NSHostingView(rootView: root)
        host.frame = CGRect(origin: .zero, size: host.fittingSize)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        held.windows.append(window)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.05))
        host.layoutSubtreeIfNeeded()
        return Laid(host: host, frames: captured)
    }

    func cards(_ p: ReposPresentation) -> Laid {
        lay(ReposListView(presentation: p, onSelect: { _ in }, onRowAction: { _, _ in }, showsPausedDetails: true))
    }

    func testEveryCardIsAtLeastSixtyFourTallAndTheyDoNotOverlap() throws {
        let laid = cards(try presentation())
        let ids = try presentation().groups.flatMap(\.rows).map(\.id)
        XCTAssertFalse(ids.isEmpty)
        let frames = try ids.map { try XCTUnwrap(laid.frames["card:\($0)"], $0) }
        for f in frames { XCTAssertGreaterThanOrEqual(f.height, 64, "\(f)") }
        let ordered = frames.sorted { $0.minY < $1.minY }
        for pair in zip(ordered, ordered.dropFirst()) { XCTAssertLessThanOrEqual(pair.0.maxY, pair.1.minY + 0.5) }
    }

    func testTheChevronIsOnTheTrailingEdgeAndTheMenuIsJustLeftOfIt() throws {
        let p = try presentation()
        let laid = cards(p)
        for id in p.groups.flatMap(\.rows).map(\.id) {
            let card = try XCTUnwrap(laid.frames["card:\(id)"])
            let chevron = try XCTUnwrap(laid.frames["chevron:\(id)"])
            let menu = try XCTUnwrap(laid.frames["menu:\(id)"])
            XCTAssertEqual(chevron.maxX, card.maxX - 12, accuracy: 1, "the chevron is on the trailing edge, 12 pt in")
            XCTAssertLessThanOrEqual(menu.maxX, chevron.minX, "the menu is left of the chevron")
            XCTAssertGreaterThanOrEqual(menu.minY, card.minY)
            XCTAssertLessThanOrEqual(menu.maxY, card.maxY)
        }
        // The same on every card: one trailing column.
        let xs = Set(p.groups.flatMap(\.rows).compactMap { laid.frames["chevron:\($0.id)"]?.maxX.rounded() })
        XCTAssertEqual(xs.count, 1)
    }

    func testCardsAreGroupedUnderTheirDisk() throws {
        let p = try presentation()
        XCTAssertEqual(p.groups.map(\.title), ["/", "/Volumes/Work"])
        let laid = cards(p)
        let first = try XCTUnwrap(laid.frames["card:\(p.groups[0].rows[0].id)"])
        let second = try XCTUnwrap(laid.frames["card:\(p.groups[1].rows[0].id)"])
        XCTAssertLessThan(first.minY, second.minY)
        XCTAssertGreaterThan(second.minY - first.maxY, 20, "a disk heading sits between the groups")
    }

    func testEveryStateDraws() throws {
        let moved = try presentation { r in
            var repos = r["repos"] as! [[String: Any]]
            repos[0]["availability"] = "moved"
            repos[1]["management"] = "paused"
            r["repos"] = repos
        }
        let offline = try presentation { r in
            var volumes = r["volumes"] as! [[String: Any]]
            volumes[1]["online"] = false
            r["volumes"] = volumes
        }
        let views: [(String, AnyView)] = [
            ("moved and paused", AnyView(ReposListView(presentation: moved, onSelect: { _ in }, onRowAction: { _, _ in }))),
            ("offline", AnyView(ReposListView(presentation: offline, onSelect: { _ in }, onRowAction: { _, _ in }))),
            ("empty", AnyView(ReposListView(presentation: .empty, onEnroll: {}))),
            ("empty, no enroll", AnyView(ReposListView(presentation: .empty))),
            ("loading", AnyView(ReposListView(presentation: .empty, hasLoaded: false))),
            ("failed", AnyView(ReposListView(presentation: .empty, hasLoaded: false, loadError: "x"))),
            ("refresh failed", AnyView(ReposListView(presentation: moved, loadError: "timed out", onSelect: { _ in }))),
        ]
        for (name, view) in views {
            let laid = lay(view)
            XCTAssertGreaterThan(laid.host.fittingSize.height, 40, name)
            XCTAssertEqual(laid.host.fittingSize.width, 720, accuracy: 1, name)
        }
    }

    func testTheEmptyStateOffersEnrollOnlyWhenItCanAct() throws {
        // The button is the only difference, so it is the extra height.
        let withEnroll = lay(ReposListView(presentation: .empty, onEnroll: {}))
        let without = lay(ReposListView(presentation: .empty))
        XCTAssertGreaterThan(withEnroll.host.fittingSize.height, without.host.fittingSize.height + 20)
    }

    func testAPausedCardHasAPausedChipAndTheMenuOffersResume() throws {
        let p = try presentation { r in
            var repos = r["repos"] as! [[String: Any]]
            repos[0]["management"] = "paused"
            r["repos"] = repos
        }
        let row = try XCTUnwrap(p.groups.flatMap(\.rows).first)
        XCTAssertEqual(row.management, .paused)
        XCTAssertTrue(row.spokenValue.contains("Paused"))
        let note = try XCTUnwrap(row.pausedNote)
        XCTAssertTrue(note.contains("plain Git"))
        XCTAssertTrue(note.contains("Existing ones keep working"))
        XCTAssertEqual(row.resumeLabel, "Resume \(row.name)")

        let laid = cards(p)
        let card = try XCTUnwrap(laid.frames["card:\(row.id)"])
        let resume = try XCTUnwrap(laid.frames["resume:\(row.id)"])
        XCTAssertFalse(resume.isEmpty)
        XCTAssertTrue(card.contains(resume))

        // Control-Return on the list's cursor opens the same actions as the ellipsis.
        XCTAssertEqual(UIListCursor.command(for: .return, modifiers: .control), .showMenu)
        var requests: [String] = []
        let items = RepoRowView.menuItems(row) { kind, id in
            XCTAssertEqual(kind, .resume)
            requests.append(id)
        }
        XCTAssertTrue(requests.isEmpty)
        let item = try XCTUnwrap(items.compactMap { $0 }.first)
        XCTAssertEqual(item.title, "Resume…")
        item.action()
        XCTAssertEqual(requests, [row.id])
    }

    func testResumeIsOnlyOfferedForPausedRowsWithAnAction() throws {
        let p = try presentation()
        let rows = p.groups.flatMap(\.rows)
        let enabled = try XCTUnwrap(rows.first { $0.management == .enabled })
        let paused = try XCTUnwrap(rows.first { $0.management == .paused })
        XCTAssertNil(enabled.pausedNote)
        XCTAssertNil(cards(p).frames["resume:\(enabled.id)"])
        let chooser = lay(ReposListView(
            presentation: p, onSelect: { _ in }, onRowAction: { _, _ in }, showsPausedDetails: false))
        XCTAssertNil(chooser.frames["resume:\(paused.id)"])
        XCTAssertNotNil(chooser.frames["menu:\(paused.id)"])
    }

    func testPausedCardsAreNotInferredFromAnUnansweredList() throws {
        let p = try presentation()
        let paused = try XCTUnwrap(p.groups.flatMap(\.rows).first { $0.management == .paused })
        func resumeFrame(_ presentation: ReposPresentation, loaded: Bool, error: String? = nil) -> CGRect? {
            let view = ReposListView(
                presentation: presentation, hasLoaded: loaded, loadError: error,
                onSelect: { _ in }, onRowAction: { _, _ in }, showsPausedDetails: true)
            return lay(view).frames["resume:\(paused.id)"]
        }
        XCTAssertNil(resumeFrame(p, loaded: false))
        XCTAssertNil(resumeFrame(p, loaded: false, error: "No answer"))
        XCTAssertNil(resumeFrame(.empty, loaded: true))
        XCTAssertNil(resumeFrame(p, loaded: true, error: "Refresh failed"))
        XCTAssertNotNil(resumeFrame(p, loaded: true))
    }
}
