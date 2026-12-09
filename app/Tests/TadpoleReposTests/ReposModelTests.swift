import Foundation
import SwiftUI
import XCTest
import TadpoleClient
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

    func load() async throws -> (list: ReposListResult, attention: [AttentionItem]) {
        try next().get()
    }
}

struct SourceDown: Error {}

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

    func waitUntil(_ what: String, _ condition: @escaping () -> Bool) async {
        let deadline = ContinuousClock.now + .seconds(5)
        while !condition() {
            if ContinuousClock.now > deadline { return XCTFail("timed out: \(what)") }
            try? await Task.sleep(for: .milliseconds(5))
        }
    }

    func testRefreshFillsThePresentation() async throws {
        let model = ReposModel(source: FakeReposSource([.success(try stub())]))
        XCTAssertFalse(model.hasLoaded)
        await model.refresh()
        XCTAssertTrue(model.hasLoaded)
        XCTAssertEqual(model.presentation.groups.count, 2)
        XCTAssertEqual(model.presentation.attentionCount, 2)
    }

    func testAFailedRefreshKeepsWhatWasShownAndReportsTheError() async throws {
        let model = ReposModel(source: FakeReposSource([.success(try stub()), .failure(SourceDown())]))
        await model.refresh()
        await model.refresh()
        XCTAssertEqual(model.presentation.groups.count, 2)
        XCTAssertNotNil(model.loadError)
    }

    func testEventsTriggerARefetchButSettingsChangesDoNot() async throws {
        let source = FakeReposSource([.success(try stub())])
        let model = ReposModel(source: source)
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

    func testABurstOfEventsIsFewRefetchesNotOnePerEvent() async throws {
        let source = FakeReposSource([.success(try stub())])
        let model = ReposModel(source: source)
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        model.observe(events)
        await waitUntil("initial load") { source.loads == 1 }
        let repoChanged = try notification(RepoChanged.self, "events.repoChanged.notification.json")
        for _ in 0..<30 { continuation.yield(.notification(.repoChanged(repoChanged))) }
        await waitUntil("a refetch") { source.loads >= 2 }
        try? await Task.sleep(for: .milliseconds(500))
        // One read per 150 ms window at most, however the test host is loaded; never one per event.
        XCTAssertLessThanOrEqual(source.loads, 10, "30 events must not mean 30 reads")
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
