import Foundation
import SwiftUI
import XCTest
import TadpoleTestSupport
import TadpoleClient
import TadpoleCore
@testable import TadpoleRepos

/// Serves canned data and counts loads. No daemon, no socket, no launchd.
final class FakeReposSource: ReposSource, @unchecked Sendable {
    private let lock = NSLock()
    private var results: [Result<(list: ReposListResult, attention: [AttentionItem]), Error>]
    private var _loads = 0

    init(_ results: [Result<(list: ReposListResult, attention: [AttentionItem]), Error>]) { self.results = results }

    var loads: Int { lock.lock(); defer { lock.unlock() }; return _loads }

    private func next() -> Result<(list: ReposListResult, attention: [AttentionItem]), Error> {
        lock.lock()
        defer { lock.unlock() }
        _loads += 1
        return results.count > 1 ? results.removeFirst() : results[0]
    }

    func load() async throws -> ReposListResult {
        try next().get().list
    }
}

struct SourceDown: Error {}

/// A sleeper that returns only when the test closes the window.
@MainActor
final class HeldWindow {
    private var waiting: [CheckedContinuation<Void, Never>] = []
    var isOpen: Bool { !waiting.isEmpty }
    var sleeper: RefreshCoalescer.Sleeper {
        { [self] _ in await withCheckedContinuation { waiting.append($0) } }
    }
    func close() {
        let all = waiting
        waiting = []
        for c in all { c.resume() }
    }
}

@MainActor
final class ReposModelTests: XCTestCase {
    func stub() throws -> (list: ReposListResult, attention: [AttentionItem]) {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { root.deleteLastPathComponent() }
        let decoder = TadpoleCoding.makeDecoder()
        let list = try decoder.decode(
            RPCResponse<ReposListResult>.self,
            from: Data(contentsOf: root.appendingPathComponent("api/golden/repos.list.response.json"))).result
        let status = try decoder.decode(
            RPCResponse<StatusResult>.self,
            from: Data(contentsOf: root.appendingPathComponent("api/golden/diagnostics.status.response.json"))).result
        return (list, status.attention)
    }

    func notification<P: Codable & Sendable>(_ type: P.Type, _ name: String) throws -> P {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { root.deleteLastPathComponent() }
        return try TadpoleCoding.makeDecoder().decode(
            RPCNotification<P>.self, from: Data(contentsOf: root.appendingPathComponent("api/golden/\(name)"))).params
    }

    /// Waits for the state itself, with no deadline (see `Wait`).
    func waitUntil(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ condition: () -> Bool) async {
        await Wait.until(what, file: file, line: line, condition)
    }

    func testRefreshFillsThePresentation() async throws {
        let model = ReposModel(source: FakeReposSource([.success(try stub())]), status: try .seededFromGolden())
        XCTAssertFalse(model.hasLoaded)
        await model.refresh()
        XCTAssertTrue(model.hasLoaded)
        XCTAssertEqual(model.presentation.groups.count, 2)
        XCTAssertEqual(model.presentation.attentionCount, 2)
    }

    func testAFailedRefreshKeepsWhatWasShownAndReportsTheError() async throws {
        let model = ReposModel(source: FakeReposSource([.success(try stub()), .failure(SourceDown())]), status: try .seededFromGolden())
        await model.refresh()
        await model.refresh()
        XCTAssertEqual(model.presentation.groups.count, 2)
        XCTAssertNotNil(model.loadError)
    }

    /// #378: a failed read is said in plain words, never as the developer text of the error.
    func testAFailedRefreshSaysItInPlainWords() async throws {
        let model = ReposModel(source: FakeReposSource([.success(try stub()), .failure(ClientError.notConnected)]), status: try .seededFromGolden())
        await model.refresh()
        await model.refresh()
        XCTAssertEqual(model.loadError, RepoActionWording.failure(ClientError.notConnected))
        XCTAssertEqual(model.loadError, "The Tadpole service is not running, so nothing was changed. Start it and try again.")
        XCTAssertFalse(try XCTUnwrap(model.loadError).contains("daemon not connected"))
        XCTAssertEqual(model.presentation.groups.count, 2, "the previous list stays on screen")
    }

    /// #412: a decoding failure shows plain words; the developer text is kept for the Details control and cleared on success.
    func testADecodingFailureKeepsItsDeveloperTextOutOfTheMessageButInDetails() async throws {
        let model = ReposModel(source: FakeReposSource([
            .failure(ClientError.decoding("Repo at repos[0].id")), .success(try stub()),
        ]), status: try .seededFromGolden())
        await model.refresh()
        let message = try XCTUnwrap(model.loadError)
        XCTAssertFalse(message.contains("repos[0]"))
        XCTAssertEqual(model.loadErrorDetails, "could not decode daemon message (Repo at repos[0].id)")
        await model.refresh()
        XCTAssertNil(model.loadError)
        XCTAssertNil(model.loadErrorDetails)
    }

    func testEventsTriggerARefetchButSettingsChangesDoNot() async throws {
        let source = FakeReposSource([.success(try stub())])
        let model = ReposModel(source: source, status: try .seededFromGolden())
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        model.observe(events)
        await waitUntil("initial load") { source.loads == 1 }

        let repoChanged = try notification(RepoChanged.self, "events.repoChanged.notification.json")
        continuation.yield(.notification(.repoChanged(repoChanged)))
        await waitUntil("refetch on repoChanged") { source.loads == 2 }

        continuation.yield(.connected)
        await waitUntil("refetch on reconnect") { source.loads == 3 }

        let settings = try notification(SettingsChanged.self, "events.settingsChanged.notification.json")
        continuation.yield(.notification(.settingsChanged(settings)))
        continuation.yield(.connected)  // a later marker proves the settings event was already consumed
        await waitUntil("marker refetch") { source.loads == 4 }
        XCTAssertEqual(source.loads, 4)
        model.stop()
    }

    func testABurstOfEventsIsOneRefetchPlusOneNotOnePerEvent() async throws {
        let source = FakeReposSource([.success(try stub())])
        let model = ReposModel(source: source, status: try .seededFromGolden())
        // The window after a read is held open until the test releases it: no clock involved.
        let window = HeldWindow()
        model.refreshSleeper = window.sleeper
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        model.observe(events)
        await waitUntil("initial load") { source.loads == 1 }
        let repoChanged = try notification(RepoChanged.self, "events.repoChanged.notification.json")
        for _ in 0..<30 { continuation.yield(.notification(.repoChanged(repoChanged))) }
        await waitUntil("a refetch") { source.loads == 2 }
        await waitUntil("its window is open") { window.isOpen }
        // Let the rest of the burst be consumed; none of it may start a read inside the window.
        for _ in 0..<200 { await Task.yield() }
        XCTAssertEqual(source.loads, 2, "30 events must not mean 30 reads")
        window.close()
        await waitUntil("the folded read") { source.loads == 3 }
        await waitUntil("its window is open") { window.isOpen }
        window.close()
        for _ in 0..<200 { await Task.yield() }
        XCTAssertEqual(source.loads, 3)
        model.stop()
    }

    func testTheViewRendersForEveryPresentationShape() async throws {
        let (list, attention) = try stub()
        let shapes: [ReposPresentation] = [
            .empty,
            ReposPresentation.make(list: list, attention: attention),
        ]
        for shape in shapes {
            let renderer = ImageRenderer(content: ReposListView(presentation: shape).frame(width: 320))
            renderer.scale = 1
            let image = try XCTUnwrap(renderer.cgImage)
            XCTAssertGreaterThan(image.height, 10)
        }
        let loading = ImageRenderer(content: ReposListView(presentation: .empty, hasLoaded: false, loadError: "x"))
        XCTAssertNotNil(loading.cgImage)
    }
}
