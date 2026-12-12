import AppKit
import SwiftUI
import XCTest
import TadpoleUI
import TadpoleClient
import TadpoleCore
import TadpoleRepos
import TadpoleCleanup
import TadpoleTestSupport
@testable import TadpoleApp

@MainActor
final class PolishHostTests: XCTestCase {
    func testChangedWindowAndSheetRootsAtEveryProposalAndAppearance() async throws {
        let model = try populatedPolishModel()
        await model.repos.refresh()
        for dark in [false, true] {
            for section in [MainSection.overview, .worktrees, .space, .cleanup, .settings] {
                if section.needsRepository {
                    _ = await model.openRepository("made-up-repo", section: section)
                    if section == .worktrees { await Wait.until("worktrees populated") { model.workspace.worktrees?.hasLoaded == true } }
                    if section == .space { await Wait.until("space populated") { model.workspace.space?.hasLoaded == true } }
                } else { _ = await model.open(section: section) }
                let probe = PolishHostProbe(MainWindowView(model: model), dark: dark)
                probe.checkProposals()
                for style in [NSScroller.Style.overlay, .legacy] {
                    setScrollers(probe.controller.view, style)
                    let bitmap = try probe.bitmap()
                    try save(bitmap, name: "\(section)-\(dark ? "dark" : "light")-\(style.rawValue)")
                }
                probe.close()
            }
            let spec = SheetSpec(title: "Result", buttons: [SheetButtonSpec("done", "Done", .primary, returnKey: true)])
            let probe = PolishHostProbe(UISheet(spec, perform: { _ in }) {
                InlineBanner(tone: .caution, message: "The service could not refresh the list.", details: "A modeled diagnostic.")
            }, width: 520, height: 300, dark: dark)
            probe.checkProposals()
            let bitmap = try probe.bitmap()
            try save(bitmap, name: "sheet-\(dark ? "dark" : "light")")
            probe.close()
        }
        await model.stop()
    }

    private func setScrollers(_ view: NSView, _ style: NSScroller.Style) {
        if let scroll = view as? NSScrollView { scroll.scrollerStyle = style }
        for child in view.subviews { setScrollers(child, style) }
    }

    private func save(_ bitmap: NSBitmapImageRep, name: String) throws {
        guard let dir = ProcessInfo.processInfo.environment["TADPOLE_POLISH_SNAPSHOTS"] else { return }
        let url = URL(fileURLWithPath: dir, isDirectory: true)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        try bitmap.representation(using: .png, properties: [:])?.write(to: url.appendingPathComponent(name + ".png"))
    }
}

struct PolishWorktreesSource: WorktreesSource {
    let rows: [Worktree]
    func load(repoId: String) async throws -> [Worktree] { rows }
}

@MainActor
func populatedPolishModel() throws -> AppModel {
    let list: WorktreesListResult = try goldenResult("worktrees.list")
    let candidates: CandidatesResult = try goldenResult("cleanup.candidates")
    let source = PolishWorktreesSource(rows: list.worktrees)
    return AppModel(client: DaemonClient(socketPath: "/tmp/made-up-polish-host.sock"), registrar: NoLaunchd(),
                    firstLaunch: MemoryFirstLaunchStore(), repos: ReposModel(source: FakeReposSource(empty: false)),
                    cleanupPerformer: ScriptedCleanupPerformer(lists: [candidates]), spaceSource: source, worktreesSource: source)
}
