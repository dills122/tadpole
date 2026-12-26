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

    func set(management: String = "enabled", availability: String = "available") {
        lock.withLock {
            _management = management
            _availability = availability
        }
    }

    func load() async throws -> ReposListResult {
        let state = lock.withLock { (_management, _availability) }
        return try golden("repos.list") { r in
            var repos = r["repos"] as? [[String: Any]] ?? []
            repos[0]["management"] = state.0
            repos[0]["availability"] = state.1
            r["repos"] = repos
        }
    }
}

/// Answers no candidates, as the service does for a paused or offline repository, and counts the reads.
private final class EmptyCandidates: CleanupPerformer, @unchecked Sendable {
    // Guarded by `lock`.
    private let lock = NSLock()
    private var _reads = 0
    var reads: Int { lock.withLock { _reads } }

    func candidates(repoId: String?) async throws -> CandidatesResult {
        lock.withLock { _reads += 1 }
        return try golden("cleanup.candidates") { r in r["candidates"] = [] }
    }

    func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult {
        try golden("cleanup.remove") { r in r["dry_run"] = dryRun }
    }
}

final class RepositoryNoticeWordsTests: XCTestCase {
    func testOnlyAPausedOrOfflineRepositoryHasANoticeAndTheDiskComesFirst() {
        XCTAssertNil(RepositoryNotice.make(management: .enabled, availability: .available))
        XCTAssertNil(RepositoryNotice.make(management: .enabled, availability: .moved))
        XCTAssertEqual(RepositoryNotice.make(management: .paused, availability: .available)?.title, "Cleanup is paused")
        XCTAssertEqual(RepositoryNotice.make(management: .enabled, availability: .volumeOffline)?.title, "Disk offline")
        XCTAssertEqual(RepositoryNotice.make(management: .paused, availability: .volumeOffline)?.title, "Disk offline")
    }
}

/// A paused or offline repository is skipped by the service, so Cleanup must not call its empty answer "Nothing to
/// clean up". The real window, hosted offscreen and never shown.
@MainActor
final class RepositoryNoticeHostedTests: XCTestCase {
    private var window: NSWindow!
    private var host: NSHostingView<AnyView>!
    private let probe = ScreenPresenceProbe()
    private let repos = StatefulRepos()
    private let performer = EmptyCandidates()

    override func tearDown() async throws {
        window?.contentView = nil
        window = nil
        host = nil
    }

    private func openCleanup() async -> AppModel {
        let model = AppModel(
            client: absentClient("tp-notice"), registrar: NoLaunchd(), reposSource: repos, cleanupPerformer: performer)
        await model.repos.refresh()
        host = NSHostingView(rootView: AnyView(MainWindowView(model: model).environment(\.screenPresenceProbe, probe)))
        window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 1100, height: 680), styleMask: [.titled, .resizable],
                          backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.frame = CGRect(x: 0, y: 0, width: 1100, height: 680)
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
        for state in [("paused", "available"), ("enabled", "volume_offline")] {
            repos.set(management: state.0, availability: state.1)
            probe.reset()
            let model = await openCleanup()
            await turns(until: { self.probe.present.contains("cleanupNotice") }, "\(state): the notice shows")
            XCTAssertFalse(probe.everShown.contains("cleanupNothing"), "\(state)")
            XCTAssertFalse(probe.everShown.contains("cleanup"), "\(state): the list is not drawn at all")
            await model.stop()
            window.contentView = nil
            await turns(until: { true }, "settle")
        }
    }

    func testCleanupIsReadAgainWhenTheNoticeGoesAway() async {
        repos.set(management: "paused")
        let model = await openCleanup()
        await turns(until: { self.probe.present.contains("cleanupNotice") }, "the notice shows")
        await turns(until: { model.workspace.cleanup?.hasLoaded == true }, "the first read lands")
        let before = performer.reads

        repos.set()
        await model.repos.refresh()

        await turns(until: { self.performer.reads > before }, "Cleanup reads again")
        await turns(until: { !self.probe.present.contains("cleanupNotice") }, "the notice goes")
        XCTAssertTrue(probe.present.contains("cleanup"))
        await model.stop()
    }
}
