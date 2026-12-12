import Foundation
import XCTest
import TadpoleTestSupport
import TadpoleApp
import TadpoleCleanup
import TadpoleRemove
@testable import TadpoleClient

/// ADR-1 (docs/standards/swift-macos-guide.md, section 8): the wire may grow without taking the app offline.
/// A newer service may send a value the app has not heard of or a field it does not know; an older one may
/// leave out a field. Advisory values are read as "unrecognized"; values that decide what is safe stay strict.
/// Every test goes over a real socket to `TestDaemon`, the way the handshake really runs.
final class WireCompatibilityTests: XCTestCase {
    static let fast = ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60))

    // MARK: Fixtures

    /// A golden reply with `edit` applied to its `result`, as JSON data (so a `@Sendable` handler can hold it).
    static func golden(_ name: String, _ edit: (inout [String: Any]) -> Void) throws -> Data {
        let url = TestDaemon.goldenDir.appendingPathComponent("\(name).response.json")
        var doc = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
        var result = try XCTUnwrap(doc["result"] as? [String: Any])
        edit(&result)
        doc["result"] = result
        return try JSONSerialization.data(withJSONObject: doc)
    }

    /// A daemon that answers `method` with `reply` (the `result` of a golden, edited) and everything else with goldens.
    static func daemon(replacing method: String, with reply: Data, start: Bool = true) throws -> TestDaemon {
        let daemon = try TestDaemon { asked in
            guard asked == method,
                  let doc = try? JSONSerialization.jsonObject(with: reply) as? [String: Any],
                  let result = doc["result"] as? [String: Any] else { return TestDaemon.defaultHandler(asked) }
            return .result(result)
        }
        if start { try daemon.start() }
        return daemon
    }

    static func statusDaemon(start: Bool = true, _ edit: (inout [String: Any]) -> Void) throws -> TestDaemon {
        try daemon(replacing: "diagnostics.status", with: try golden("diagnostics.status", edit), start: start)
    }

    func client(_ daemon: TestDaemon) -> DaemonClient {
        DaemonClient(socketPath: daemon.path, policy: Self.fast)
    }

    /// The first state that is not "still starting". Waits for the state itself; the hang guard only fails a run
    /// that can never get there.
    static func settled(_ client: DaemonClient) async -> ConnectionState? {
        let states = client.stateUpdates()
        await client.start()
        return await withTaskGroup(of: ConnectionState?.self) { group in
            group.addTask {
                for await state in states {
                    switch state {
                    case .idle, .connecting: continue
                    default: return state
                    }
                }
                return nil
            }
            group.addTask {
                try? await Task.sleep(for: Wait.hangGuard)
                return nil
            }
            let first = await group.next() ?? nil
            group.cancelAll()
            return first
        }
    }

    func assertConnects(
        _ daemon: TestDaemon, file: StaticString = #filePath, line: UInt = #line
    ) async -> StatusResult? {
        let client = client(daemon)
        let state = await Self.settled(client)
        await client.stop()
        daemon.stop()
        guard case .connected(let status)? = state else {
            XCTFail("expected the app to connect, got \(String(describing: state))", file: file, line: line)
            return nil
        }
        return status
    }

    // MARK: A newer service (new values, new fields)

    func testAnUnknownAttentionKindStillConnects() async throws {
        let daemon = try Self.statusDaemon { r in
            var attention = r["attention"] as! [[String: Any]]
            attention.append(["kind": "update_available", "repo_id": NSNull(), "worktree_id": NSNull(), "volume_id": NSNull()])
            r["attention"] = attention
        }
        let status = await assertConnects(daemon)
        XCTAssertEqual(status?.attention.count, 3, "the unknown item is kept, not dropped: only its words are held back")
    }

    func testAnUnknownDelegationReasonStillConnects() async throws {
        let daemon = try Self.statusDaemon { r in
            var delegations = r["delegations"] as! [[String: Any]]
            delegations.append(["repo_id": "repo_a1b2c3", "reason": "worktree_include_file", "count": 4])
            r["delegations"] = delegations
        }
        let status = await assertConnects(daemon)
        let delegations: [DelegationCount]? = status?.delegations
        XCTAssertEqual(delegations?.count, 4)
    }

    func testAnUnknownRegistryStateStillConnects() async throws {
        let daemon = try Self.statusDaemon { r in
            var registry = r["registry"] as! [String: Any]
            registry["state"] = "migrating"
            r["registry"] = registry
        }
        _ = await assertConnects(daemon)
    }

    func testAnUnknownLauncherStateAndPendingReasonStillConnect() async throws {
        let daemon = try Self.statusDaemon { r in
            var launchers = r["launchers"] as! [[String: Any]]
            launchers.append(["launcher": "future-agent", "coverage": ["state": "quarantined", "reason": NSNull()]])
            launchers.append(["launcher": "other-agent", "coverage": ["state": "pending", "reason": "waiting_for_license"]])
            r["launchers"] = launchers
        }
        let status = await assertConnects(daemon)
        XCTAssertEqual(status?.launchers.count, 5)
    }

    func testANewFieldTheAppDoesNotKnowIsIgnored() async throws {
        let daemon = try Self.statusDaemon { r in
            r["update_channel"] = "beta"
            var info = r["daemon"] as! [String: Any]
            info["build"] = "466"
            r["daemon"] = info
        }
        _ = await assertConnects(daemon)
    }

    // MARK: An older service (a field it does not send yet)

    func testAMissingDelegationsFieldStillConnects() async throws {
        let daemon = try Self.statusDaemon { r in r["delegations"] = nil }
        let status = await assertConnects(daemon)
        let delegations: [DelegationCount]? = status?.delegations
        XCTAssertNotNil(status, "connected")
        XCTAssertNil(delegations, "not reported by this service is not the same as none")
    }

    // MARK: Notifications are hints: an unknown value must not lose the hint

    /// The first value of `events` that `pick` accepts, or nil if the hang guard ends the wait first.
    private static func firstEvent<T: Sendable>(
        _ events: AsyncStream<ClientEvent>, _ pick: @escaping @Sendable (ClientEvent) -> T?
    ) async -> T? {
        await withTaskGroup(of: T?.self) { group in
            group.addTask {
                for await event in events { if let hit = pick(event) { return hit } }
                return nil
            }
            group.addTask {
                try? await Task.sleep(for: Wait.hangGuard)
                return nil
            }
            let first = await group.next() ?? nil
            group.cancelAll()
            return first
        }
    }

    private func connectedWithEvents(_ daemon: TestDaemon) async -> (DaemonClient, AsyncStream<ClientEvent>) {
        let client = client(daemon)
        let events = client.eventUpdates()
        await client.start()
        _ = await Self.firstEvent(events) { $0 == .connected ? true : nil }
        return (client, events)
    }

    private func nextNotification(_ events: AsyncStream<ClientEvent>) async -> ServerNotification? {
        await Self.firstEvent(events) { event in
            if case .notification(let n) = event { return n }
            return nil
        }
    }

    func testAResyncWithAnUnknownReasonStillReachesTheApp() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let (client, events) = await connectedWithEvents(daemon)
        try daemon.push(notification: [
            "jsonrpc": "2.0", "method": "events.resync",
            "params": ["subscription_id": "sub_01", "seq": 9, "reason": "registry_rebuilt"],
        ])
        let note = await nextNotification(events)
        await client.stop()
        daemon.stop()
        guard case .resync(let resync)? = note else { return XCTFail("the resync hint was lost: \(String(describing: note))") }
        XCTAssertEqual(resync.seq, 9)
    }

    func testAnAttentionEventWithAnUnknownKindStillReachesTheApp() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let (client, events) = await connectedWithEvents(daemon)
        try daemon.push(notification: [
            "jsonrpc": "2.0", "method": "events.attentionChanged",
            "params": ["subscription_id": "sub_01", "seq": 4, "attention": [
                ["kind": "update_available", "repo_id": NSNull(), "worktree_id": NSNull(), "volume_id": NSNull()],
            ]],
        ])
        let note = await nextNotification(events)
        await client.stop()
        daemon.stop()
        guard case .attentionChanged(let changed)? = note else {
            return XCTFail("the attention hint was lost: \(String(describing: note))")
        }
        XCTAssertEqual(changed.attention.count, 1)
    }

    // MARK: The whole app, not only the client

    @MainActor
    func testTheAppModelShowsConnectedWithAnUnknownAttentionKind() async throws {
        let daemon = try Self.statusDaemon(start: false) { r in
            var attention = r["attention"] as! [[String: Any]]
            attention.append(["kind": "update_available", "repo_id": NSNull(), "worktree_id": NSNull(), "volume_id": NSNull()])
            r["attention"] = attention
        }
        let model = try await connectedAppModel(daemon, waitForStatus: true)
        XCTAssertNotNil(model.status, "the app read the status instead of looping on 'service not running'")
        XCTAssertEqual(model.attentionGroupCount, 2, "the known items are counted as before; the unknown one has no words yet")
        await model.stop()
        daemon.stop()
    }

    // MARK: A value that decides what is safe stays strict

    /// An unknown value in a reply that says what may be removed, or what was removed, must fail the read. Then no
    /// row can be offered as removable, and a result is never taken for "removed" or "clean".
    private func assertRefused(
        _ method: String, _ edit: (inout [String: Any]) -> Void, file: StaticString = #filePath, line: UInt = #line,
        _ call: (DaemonClient) async throws -> Void
    ) async throws {
        let daemon = try Self.daemon(replacing: method, with: try Self.golden(method, edit))
        let client = client(daemon)
        let state = await Self.settled(client)
        guard case .connected? = state else {
            XCTFail("setup: not connected: \(String(describing: state))", file: file, line: line)
            return
        }
        do {
            try await call(client)
            XCTFail("\(method): an unknown safety value was accepted", file: file, line: line)
        } catch ClientError.decoding {
        } catch {
            XCTFail("\(method): wrong error \(error)", file: file, line: line)
        }
        await client.stop()
        daemon.stop()
    }

    static func editFirstCandidate(_ r: inout [String: Any], _ edit: (inout [String: Any]) -> Void) {
        var candidates = r["candidates"] as! [[String: Any]]
        var worktree = candidates[0]["worktree"] as! [String: Any]
        edit(&worktree)
        candidates[0]["worktree"] = worktree
        r["candidates"] = candidates
    }

    func testAnUnknownProtectionRefusesTheCleanupList() async throws {
        try await assertRefused("cleanup.candidates", { Self.editFirstCandidate(&$0) { $0["protections"] = ["pinned"] } }) {
            _ = try await $0.cleanupCandidates()
        }
    }

    func testAnUnknownCleanupReasonRefusesTheCleanupList() async throws {
        try await assertRefused("cleanup.candidates", {
            Self.editFirstCandidate(&$0) {
                var cleanup = $0["cleanup"] as! [String: Any]
                cleanup["reasons"] = ["idle_beyond_threshold", "owner_said_no"]
                $0["cleanup"] = cleanup
            }
        }) { _ = try await $0.cleanupCandidates() }
    }

    func testAnUnknownCleanupGroupRefusesTheCleanupList() async throws {
        try await assertRefused("cleanup.candidates", {
            Self.editFirstCandidate(&$0) {
                var cleanup = $0["cleanup"] as! [String: Any]
                cleanup["group"] = "probably_fine"
                $0["cleanup"] = cleanup
            }
        }) { _ = try await $0.cleanupCandidates() }
    }

    func testAnUnknownRemovalBlockerRefusesThePreview() async throws {
        try await assertRefused("worktrees.remove", {
            var preview = $0["preview"] as! [String: Any]
            preview["blockers"] = ["held_by_policy"]
            $0["preview"] = preview
        }) { _ = try await $0.worktreesRemove(worktreeId: "wt_feat01", dryRun: true) }
    }

    func testAnUnknownRemovalStatusRefusesTheResult() async throws {
        try await assertRefused("cleanup.remove", {
            for key in ["removed", "skipped", "failed"] {
                var rows = $0[key] as! [[String: Any]]
                if !rows.isEmpty { rows[0]["status"] = "scheduled"; $0[key] = rows }
            }
        }) { _ = try await $0.cleanupRemove(worktreeIds: ["wt_feat01"], dryRun: false) }
    }

    func testAnUnknownWorktreePresenceRefusesTheList() async throws {
        try await assertRefused("worktrees.list", {
            var rows = $0["worktrees"] as! [[String: Any]]
            rows[0]["presence"] = "hidden"
            $0["worktrees"] = rows
        }) { _ = try await $0.worktreesList() }
    }

    /// The Cleanup screen, end to end over the socket: an unknown protection leaves nothing selectable.
    @MainActor
    func testTheCleanupScreenOffersNothingWhenTheListHasAnUnknownProtection() async throws {
        let daemon = try Self.daemon(
            replacing: "cleanup.candidates",
            with: try Self.golden("cleanup.candidates") { Self.editFirstCandidate(&$0) { $0["protections"] = ["pinned"] } })
        let client = client(daemon)
        _ = await Self.settled(client)
        let model = CleanupModel(repoId: nil, performer: DaemonCleanupPerformer(client: client))
        await model.refresh()
        XCTAssertFalse(model.hasLoaded, "a failed read never counts as a loaded list")
        XCTAssertTrue(model.presentation.groups.isEmpty)
        model.toggle("wt_feat01")
        XCTAssertTrue(model.selection.isEmpty, "nothing can be selected for removal from a list that could not be read")
        await client.stop()
        daemon.stop()
    }
}
