import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleWorktrees

/// A worktree whose folder is missing or whose disk is offline (docs/design/app-ui.md 4.6.3).
///
/// #667: its row used to be faded to 55% opacity, which measured 3.54:1 in light, under the 4.5:1 text floor. Each cell
/// is drawn here through the AppKit host path on the row backgrounds it can have, and the contrast of its words is read
/// from the pixels. #689: the Worktree cell's "Folder missing" chip (113 pt) was wider than the column's 108 pt minimum
/// and was clipped; the cell must fit that width and keep the words in its help and VoiceOver label.
/// [unverified] on a real Mac: a selected row in a key window, and the system Increase Contrast setting (the owner checks).
@MainActor
final class UnavailableRowTests: XCTestCase {
    private var probes: [HostProbe] = []

    override func tearDown() async throws {
        for probe in probes { probe.close() }
        probes = []
    }

    private func golden() throws -> [Worktree] {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        return try TadpoleCoding.makeDecoder().decode(
            RPCResponse<WorktreesListResult>.self,
            from: Data(contentsOf: url.appendingPathComponent("api/golden/worktrees.list.response.json"))).result.worktrees
    }

    /// A golden worktree with its presence, and protections, replaced.
    private func row(_ presence: Presence, locked: Bool = false, folder: String? = nil) throws -> WorktreeTableRow {
        let w = try golden()[1]
        let enc = JSONEncoder()
        enc.keyEncodingStrategy = .convertToSnakeCase
        var obj = try XCTUnwrap(JSONSerialization.jsonObject(with: enc.encode(w)) as? [String: Any])
        obj["presence"] = presence.rawValue
        if locked { obj["protections"] = ["locked"] }
        if let folder { obj["path"] = "/Users/someone/src/\(folder)" }
        let decoded = try TadpoleCoding.makeDecoder().decode(Worktree.self, from: JSONSerialization.data(withJSONObject: obj))
        return WorktreeTableRow.make(decoded)
    }

    /// The cells of one row, one by one, as the table draws them (each column applies the row's state itself).
    private func cells(_ row: WorktreeTableRow) -> [(String, AnyView)] {
        WorktreesTable.namedCells(row)
    }

    /// Draws `cell` on an opaque `background` resolved in `appearance` and returns the strongest contrast of its pixels.
    private func measured(_ cell: AnyView, on background: NSColor, _ appearance: NSAppearance.Name, _ name: String) -> Double {
        let root = cell.padding(8).frame(width: 240, alignment: .leading).background(Color(nsColor: background))
        let probe = HostProbe(root, width: 240, appearance: appearance)
        probes.append(probe)
        _ = probe.measure(width: 240)
        guard let rep = probe.snapshot() else { XCTFail("\(name): no bitmap"); return 0 }
        HostProbe.write(rep, name)
        return Contrast.strongest(in: rep)
    }

    func testUnavailableRowsKeepEveryCellsWordsOverTheTextFloor() throws {
        for presence in [Presence.missing, .volumeOffline] {
            let unavailable = try row(presence)
            XCTAssertTrue(unavailable.isDimmed)
            for appearance in [NSAppearance.Name.aqua, .darkAqua] {
                for background in [("window", NSColor.windowBackgroundColor),
                                   ("alternating", NSColor.alternatingContentBackgroundColors.last!),
                                   ("inactive-selection", NSColor.unemphasizedSelectedContentBackgroundColor)] {
                    for (column, cell) in cells(unavailable) {
                        let name = "row-\(presence.rawValue)-\(column)-\(background.0)-\(appearance == .aqua ? "light" : "dark")"
                        let ratio = measured(cell, on: background.1, appearance, name)
                        print("ROW-CONTRAST \(name) \(String(format: "%.2f", ratio)):1")
                        XCTAssertGreaterThanOrEqual(ratio, Contrast.textFloor, "\(name): words under 4.5:1")
                    }
                }
            }
        }
    }

    /// Muted is still visibly different from an available row (the meaning is also in the chip's words and symbol).
    func testUnavailableWordsAreMutedNotPrimary() throws {
        let present = try row(.present), missing = try row(.missing)
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let a = Dictionary(uniqueKeysWithValues: cells(present).map { ($0.0, $0.1) })
            for (column, cell) in cells(missing) where column != "worktree" {
                let full = measured(try XCTUnwrap(a[column]), on: .windowBackgroundColor, appearance, "present-\(column)")
                let muted = measured(cell, on: .windowBackgroundColor, appearance, "missing-\(column)")
                print("ROW-MUTED \(column) \(appearance.rawValue) present=\(String(format: "%.2f", full)) missing=\(String(format: "%.2f", muted))")
                XCTAssertLessThan(muted, full - 1, "\(column): an unavailable row reads muted")
            }
        }
    }

    /// #689: at the Worktree column's minimum width the cell fits, lock and chip included, at every proposal.
    func testTheWorktreeCellFitsTheColumnMinimumWithItsChip() throws {
        for presence in [Presence.missing, .volumeOffline] {
            for locked in [false, true] {
                let row = try row(presence, locked: locked, folder: "tadpole-feature-with-a-long-folder-name")
                for width: CGFloat in [WorktreesTable.worktreeColumnMinimum, 100] {
                    let probe = HostProbe(WorktreeCell(row: row), width: width)
                    probes.append(probe)
                    probe.settle()
                    for height: CGFloat in [0, 44, 10_000] {
                        let size = probe.controller.sizeThatFits(in: CGSize(width: width, height: height))
                        XCTAssertLessThanOrEqual(size.width, width + 0.5,
                                                 "\(presence) locked=\(locked) at \(width) x \(height): the chip overflows the column")
                        XCTAssertGreaterThan(size.height, 20)
                    }
                    let ideal = probe.controller.sizeThatFits(in: CGSize(width: width, height: 0))
                    probe.resize(CGSize(width: width, height: ideal.height))
                    HostProbe.assertDrawsContent(probe, "worktree-cell-\(presence.rawValue)\(locked ? "-locked" : "")-\(Int(width))")
                }
            }
        }
    }

    /// The column minimum the fit test uses is the table's own.
    func testTheColumnMinimumIsTheTablesOwn() {
        XCTAssertEqual(WorktreesTable.worktreeColumnMinimum, 108)
    }

    /// The words a narrow chip no longer shows stay in its help and in the cell's VoiceOver label.
    func testANarrowChipKeepsItsWordsInHelpAndVoiceOver() throws {
        for presence in [Presence.missing, .volumeOffline] {
            let descriptor = try XCTUnwrap(StatusMapping.presence(presence))
            XCTAssertTrue(StatusChip.symbolOnlyHelp(descriptor).contains(descriptor.words))
            XCTAssertTrue(try row(presence).spokenName.contains(descriptor.accessibilityLabel))
        }
    }
}
