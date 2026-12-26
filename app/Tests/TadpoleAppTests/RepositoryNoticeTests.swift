import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleCleanup
import TadpoleRepos
import TadpoleUI
import TadpoleTestSupport
@testable import TadpoleApp

/// The golden repository list, with the first repository's state as the test says.
private final class StatefulRepos: ReposSource, @unchecked Sendable {
    // Guarded by `lock`.
    private let lock = NSLock()
    private var _management = "enabled"
    private var _availability = "available"
    /// Nil leaves the volume list empty: the service does not know the volume.
    private var _volumeOnline: Bool? = true

    func set(management: String = "enabled", availability: String = "available", volumeOnline: Bool? = true) {
        lock.withLock {
            _management = management
            _availability = availability
            _volumeOnline = volumeOnline
        }
    }

    func load() async throws -> ReposListResult {
        let state = lock.withLock { (_management, _availability, _volumeOnline) }
        return try golden("repos.list") { r in
            var repos = r["repos"] as? [[String: Any]] ?? []
            repos[0]["management"] = state.0
            repos[0]["availability"] = state.1
            r["repos"] = repos
            let volumes = r["volumes"] as? [[String: Any]] ?? []
            r["volumes"] = state.2.map { online in
                volumes.map { volume in
                    var v = volume
                    v["online"] = online
                    return v
                }
            } ?? []
        }
    }
}

/// Answers no candidates, as the service does for a paused or offline repository, unless the test gives it rows.
/// Counts the reads.
private final class ScriptedCandidates: CleanupPerformer, @unchecked Sendable {
    enum Answer { case nothing, rows, currentOnly }

    // Guarded by `lock`.
    private let lock = NSLock()
    private var _reads = 0
    private var _answer = Answer.nothing
    var reads: Int { lock.withLock { _reads } }
    var answer: Answer {
        get { lock.withLock { _answer } }
        set { lock.withLock { _answer = newValue } }
    }

    func candidates(repoId: String?) async throws -> CandidatesResult {
        let answer = lock.withLock { _reads += 1; return _answer }
        return try golden("cleanup.candidates") { r in
            switch answer {
            case .nothing: r["candidates"] = []
            case .rows: break
            case .currentOnly:
                r["candidates"] = (r["candidates"] as? [[String: Any]] ?? []).map { candidate in
                    var candidate = candidate
                    var worktree = candidate["worktree"] as? [String: Any] ?? [:]
                    var cleanup = worktree["cleanup"] as? [String: Any] ?? [:]
                    cleanup["group"] = "current"
                    worktree["cleanup"] = cleanup
                    candidate["worktree"] = worktree
                    candidate["selectable"] = false
                    return candidate
                }
            }
        }
    }

    func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult {
        try golden("cleanup.remove") { r in r["dry_run"] = dryRun }
    }
}

final class RepositoryNoticeWordsTests: XCTestCase {
    func testOnlyAPausedOrOfflineRepositoryHasANoticeAndTheDiskComesFirst() {
        XCTAssertNil(RepositoryNotice.make(management: .enabled, diskOffline: false))
        XCTAssertEqual(RepositoryNotice.make(management: .paused, diskOffline: false)?.title, "Cleanup is paused")
        XCTAssertEqual(RepositoryNotice.make(management: .enabled, diskOffline: true)?.title, "Disk offline")
        XCTAssertEqual(RepositoryNotice.make(management: .paused, diskOffline: true)?.title, "Disk offline")
    }
}

/// A paused or offline repository is skipped by the service, so Cleanup must not call its empty answer "Nothing to
/// clean up". Rows the service does return are always shown. The real window, hosted offscreen and never shown.
@MainActor
final class RepositoryNoticeHostedTests: XCTestCase {
    private var model: AppModel?
    private var window: NSWindow!
    private var host: NSHostingView<AnyView>!
    private let probe = ScreenPresenceProbe()
    private let repos = StatefulRepos()
    private let performer = ScriptedCandidates()

    override func tearDown() async throws {
        window?.contentView = nil
        window = nil
        host = nil
        model = nil
    }

    private func openCleanup(_ prepare: (AppModel) -> Void = { _ in }) async -> AppModel {
        let model = AppModel(
            client: absentClient("tp-notice"), registrar: NoLaunchd(), reposSource: repos, cleanupPerformer: performer)
        await model.repos.refresh()
        host = NSHostingView(rootView: AnyView(MainWindowView(model: model).environment(\.screenPresenceProbe, probe)))
        window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 1100, height: 680), styleMask: [.titled, .resizable],
                          backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.frame = CGRect(x: 0, y: 0, width: 1100, height: 680)
        self.model = model
        prepare(model)
        await model.openRepository("repo_a1b2c3", section: .cleanup)
        return model
    }

    /// One pass of the run loop, with no wait (SwiftUI applies changes there), then layout.
    private func pump() {
        RunLoop.current.run(until: Date())
        host.layoutSubtreeIfNeeded()
    }

    /// Main-actor turns until `done` holds; fails after a bounded number of them. No clock.
    private func turns(until done: () -> Bool, _ what: String, line: UInt = #line) async {
        for _ in 0..<200 {
            if done() { return }
            await Task.yield()
            pump()
        }
        XCTFail("never: \(what)", line: line)
    }

    func testAnEnabledRepositoryWithNoCandidatesSaysThereIsNothingToCleanUp() async {
        let model = await openCleanup()
        await turns(until: { self.probe.present.contains("cleanupNothing") }, "the empty state shows")
        XCTAssertFalse(probe.everShown.contains("cleanupNotice"))
        await model.stop()
    }

    func testAPausedOrOfflineRepositoryNeverSaysThereIsNothingToCleanUp() async {
        for state in [("paused", "available", true), ("enabled", "volume_offline", false), ("enabled", "available", false)] {
            repos.set(management: state.0, availability: state.1, volumeOnline: state.2)
            probe.reset()
            let model = await openCleanup()
            await turns(until: { self.probe.present.contains("cleanupNotice") }, "\(state): the notice shows")
            XCTAssertFalse(probe.everShown.contains("cleanupNothing"), "\(state)")
            await model.stop()
            window.contentView = nil
            await turns(until: { true }, "settle")
        }
    }

    private var rowsInHand: Bool { !(model?.workspace.cleanup?.presentation.groups.isEmpty ?? true) }

    func testRowsTheServiceReturnedWinOverTheNotice() async {
        for state in [("paused", true), ("enabled", false)] {
            repos.set(management: state.0, volumeOnline: state.1)
            performer.answer = .rows
            probe.reset()
            let model = await openCleanup()
            await turns(until: { self.rowsInHand && self.probe.present.contains("cleanup") }, "\(state): the list shows")
            XCTAssertFalse(probe.everShown.contains("cleanupNotice"), "\(state)")
            XCTAssertFalse(probe.everShown.contains("cleanupNothing"), "\(state)")
            await model.stop()
            window.contentView = nil
            await turns(until: { true }, "settle")
        }
    }

    func testRowsThatAreAllHiddenAsCurrentAreNotReplacedByTheNotice() async {
        repos.set(management: "paused")
        performer.answer = .currentOnly
        let model = await openCleanup()
        await turns(until: { self.probe.present.contains("cleanupNothing") }, "the list says rows are hidden")
        XCTAssertFalse(probe.everShown.contains("cleanupNotice"))
        await model.stop()
    }

    /// After a remount the registry can still say offline while the volume is already there: the service reads it, so
    /// its rows must not be hidden.
    func testARemountedDiskShowsTheListThoughTheRecordStillSaysOffline() async {
        repos.set(availability: "volume_offline", volumeOnline: true)
        let model = await openCleanup()
        await turns(until: { self.probe.present.contains("cleanupNothing") }, "the list shows")
        XCTAssertFalse(probe.everShown.contains("cleanupNotice"))
        await model.stop()
    }

    func testAnUnknownVolumeFallsBackToTheRecordedState() async {
        repos.set(availability: "volume_offline", volumeOnline: nil)
        let model = await openCleanup()
        await turns(until: { self.probe.present.contains("cleanupNotice") }, "the notice shows")
        await model.stop()
    }

    /// The popover reads the repository list while the window is minimised. Cleanup must stay paused until it is shown.
    func testAHiddenWindowReadsNothingWhenTheNoticeClearsAndReadsWhenShown() async {
        repos.set(management: "paused")
        let model = await openCleanup()
        await turns(until: { self.probe.present.contains("cleanupNotice") }, "the notice shows")
        await turns(until: { model.workspace.cleanup?.hasLoaded == true }, "the first read lands")
        model.workspace.setVisible(false)
        let before = performer.reads

        repos.set()
        await model.repos.refresh()
        await turns(until: { !self.probe.present.contains("cleanupNotice") }, "the notice goes")
        for _ in 0..<50 {
            await Task.yield()
            pump()
        }
        XCTAssertEqual(performer.reads, before, "a paused window reads nothing")

        model.workspace.setVisible(true)
        await turns(until: { self.performer.reads > before }, "it reads when shown")
        await model.stop()
    }

    /// Resume publishes `repo.changed`; Cleanup hears it and reads. The screen needs no handler of its own.
    func testResumeWhileCleanupIsOpenEndsWithAFreshList() async throws {
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        repos.set(management: "paused")
        let model = await openCleanup { $0.workspace.cleanupEvents = { events } }
        await turns(until: { self.probe.present.contains("cleanupNotice") }, "the notice shows")
        await turns(until: { model.workspace.cleanup?.hasLoaded == true }, "the first read lands")

        repos.set()
        performer.answer = .rows
        let params = #"{"subscription_id":"made-up","seq":1,"change":"updated","repo_id":"repo_a1b2c3"}"#
        continuation.yield(.notification(.repoChanged(
            try TadpoleCoding.makeDecoder().decode(RepoChanged.self, from: Data(params.utf8)))))
        await model.repos.refresh()

        await Wait.until("the fresh list is on screen") {
            self.pump()
            return self.rowsInHand && !self.probe.present.contains("cleanupNotice")
        }
        XCTAssertTrue(probe.present.contains("cleanup"))
        XCTAssertFalse(probe.present.contains("cleanupNothing"))
        await model.stop()
        continuation.finish()
    }
}
