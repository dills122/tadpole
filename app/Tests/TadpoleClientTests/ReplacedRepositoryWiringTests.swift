import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleSpace
import TadpoleTestSupport
@testable import TadpoleApp

/// Answers every walk at once.
private struct InstantWalks: IgnoredScanner {
    func scan(worktreePath: String) async -> IgnoredScan {
        IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])
    }
}

/// Issue #974, end to end: a real `AppModel` and `DaemonClient` against the `TestDaemon` on a scratch socket. A
/// repository removed and enrolled again at the same path keeps its ids, so only the service's hints can say that
/// finished scans describe another checkout. Never the real service.
@MainActor
final class ReplacedRepositoryWiringTests: XCTestCase {
    private let repoId = "repo_a1b2c3"
    private let nothingIgnored = "Nothing ignored by Git"

    /// Counts the hints the client delivered, so a test knows they arrived before it looks.
    @MainActor private final class Tap {
        private(set) var count = 0
        private var task: Task<Void, Never>?
        init(_ stream: AsyncStream<ClientEvent>) {
            task = Task { @MainActor [weak self] in
                for await event in stream where event != .connected { self?.count += 1 }
            }
        }
        func stop() { task?.cancel() }
    }

    private struct Running {
        let model: AppModel
        let tap: Tap
        let daemon: TestDaemon
    }

    private func start() async throws -> Running {
        let daemon = try TestDaemon()
        try daemon.start()
        let client = fastClient(daemon.path)
        let environment = AppEnvironment.daemonBacked(
            client: client, registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), workGuard: WorkGuard())
        let tap = Tap(client.eventUpdates())
        let model = AppModel(environment: environment)
        model.workspace.spaceScanner = InstantWalks()
        model.start()
        await Wait.until("the daemon's data loads") { model.repos.hasLoaded && model.connection.isConnected }
        return Running(model: model, tap: tap, daemon: daemon)
    }

    private func stop(_ running: Running) async {
        running.tap.stop()
        await running.model.stop()
        running.daemon.stop()
    }

    private func settle() async { for _ in 0..<500 { await Task.yield() } }

    private func scanned(_ model: AppModel) -> Int {
        model.workspace.space?.presentation.sections.filter { $0.foldersText == nothingIgnored }.count ?? 0
    }

    private func scanEverything(_ model: AppModel) async throws {
        await model.openRepository(repoId, section: .space)
        let space = try XCTUnwrap(model.workspace.space)
        await Wait.until("the list is loaded") { space.hasLoaded && !space.isFromLastTime }
        await space.scanAll()
        XCTAssertGreaterThan(scanned(model), 0)
    }

    private func reopenSpace(_ model: AppModel) async throws {
        model.navigate(to: .space)
        let space = try XCTUnwrap(model.workspace.space)
        await Wait.until("the list is loaded again") { space.hasLoaded && !space.isFromLastTime }
    }

    private func push(_ change: String, seq: Int, to running: Running) throws {
        try running.daemon.push(notification: [
            "jsonrpc": "2.0", "method": "events.repoChanged",
            "params": ["subscription_id": "sub_01", "seq": seq, "change": change, "repo_id": repoId],
        ])
    }

    /// The refresh policy keeps only the newest hint per repository while nothing is open, and no list read falls
    /// between the two, so neither the screens nor the list ever miss the id.
    func testARepositoryReplacedWhileClosedForgetsItsScansWithoutReadingForIt() async throws {
        let running = try await start()
        let model = running.model
        try await scanEverything(model)
        XCTAssertTrue(model.navigate(to: .worktrees))
        model.windowVisibilityChanged(false)
        await settle()
        let reads = { running.daemon.receivedMethods.filter { $0 == "repos.list" || $0 == "worktrees.list" }.count }
        let before = reads()
        let heard = running.tap.count

        try push("removed", seq: 1, to: running)
        try push("added", seq: 2, to: running)
        await Wait.until("both hints arrived") { running.tap.count == heard + 2 }
        await settle()

        XCTAssertEqual(reads(), before, "closed: the hints cost no read")
        try await reopenSpace(model)
        XCTAssertEqual(scanned(model), 0)
        await stop(running)
    }

    func testAnOrdinaryChangeKeepsTheScans() async throws {
        let running = try await start()
        let model = running.model
        try await scanEverything(model)
        let done = scanned(model)
        XCTAssertTrue(model.navigate(to: .worktrees))
        let heard = running.tap.count

        try push("updated", seq: 1, to: running)
        await Wait.until("the hint arrived") { running.tap.count == heard + 1 }
        await settle()

        try await reopenSpace(model)
        XCTAssertEqual(scanned(model), done)
        await stop(running)
    }

    /// Lost hints may have included a removal and an enrollment.
    func testLostHintsDropFinishedScans() async throws {
        let running = try await start()
        let model = running.model
        try await scanEverything(model)
        let heard = running.tap.count

        try running.daemon.push("events.resync.notification.json")
        await Wait.until("the resync arrived") { running.tap.count == heard + 1 }
        await settle()

        XCTAssertEqual(scanned(model), 0)
        await stop(running)
    }
}
