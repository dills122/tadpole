import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleCore

/// ADR-5.3 (swift-arch WP3): which event can change which screen is one table. This is that table, written out. A new
/// event topic must add its row here, or the last test fails.
final class EventScopeTests: XCTestCase {
    private func note<P: Codable & Sendable>(_ type: P.Type, _ file: String) throws -> P {
        try TadpoleCoding.makeDecoder().decode(RPCNotification<P>.self, from: Data(contentsOf: goldenURL(file))).params
    }

    /// The repository the golden worktree and repository notifications are about.
    private func goldenRepoId() throws -> String { try note(RepoChanged.self, "events.repoChanged.notification.json").repoId }

    private func event(_ topic: EventTopic) throws -> ClientEvent {
        switch topic {
        case .repos: .notification(.repoChanged(try note(RepoChanged.self, "events.repoChanged.notification.json")))
        case .worktrees: .notification(.worktreeChanged(try note(WorktreeChanged.self, "events.worktreeChanged.notification.json")))
        case .attention: .notification(.attentionChanged(try note(AttentionChanged.self, "events.attentionChanged.notification.json")))
        case .settings: .notification(.settingsChanged(try note(SettingsChanged.self, "events.settingsChanged.notification.json")))
        }
    }

    private func resync() throws -> ClientEvent {
        .notification(.resync(try TadpoleCoding.makeDecoder().decode(
            Resync.self, from: Data("{\"subscription_id\":\"made-up\",\"seq\":1,\"reason\":\"events_dropped\"}".utf8))))
    }

    /// The scopes a row is written for. `repository("other")` is a repository the event is not about.
    private func scopes() throws -> [(String, EventScope)] {
        let mine = try goldenRepoId()
        return [
            ("status", .status), ("repoList", .repoList), ("settings", .settings),
            ("repository", .repository(mine)), ("otherRepository", .repository("repo_other")),
            ("cleanup", .cleanup(repoId: mine)), ("otherCleanup", .cleanup(repoId: "repo_other")), ("allCleanup", .cleanup(repoId: nil)),
        ]
    }

    private func row(_ event: ClientEvent) throws -> [String: Bool] {
        Dictionary(uniqueKeysWithValues: try scopes().map { ($0.0, event.affects($0.1)) })
    }

    func testConnectedRefreshesEveryListAndNotTheStatus() throws {
        // The handshake already carries the status (a connection that has just come up is seeded, not re-read).
        XCTAssertEqual(try row(.connected), [
            "status": false, "repoList": true, "settings": true, "repository": true, "otherRepository": true,
            "cleanup": true, "otherCleanup": true, "allCleanup": true,
        ])
    }

    func testResyncRefreshesEverything() throws {
        XCTAssertTrue(try row(resync()).values.allSatisfy { $0 })
    }

    /// Cleanup reads on it since #1003: pause and resume publish nothing else, and they change the candidates.
    func testRepoChanged() throws {
        XCTAssertEqual(try row(event(.repos)), [
            "status": false, "repoList": true, "settings": true, "repository": true, "otherRepository": false,
            "cleanup": true, "otherCleanup": false, "allCleanup": true,
        ])
    }

    func testWorktreeChanged() throws {
        XCTAssertEqual(try row(event(.worktrees)), [
            "status": false, "repoList": true, "settings": false, "repository": true, "otherRepository": false,
            "cleanup": true, "otherCleanup": false, "allCleanup": true,
        ])
    }

    func testAttentionChanged() throws {
        XCTAssertEqual(try row(event(.attention)), [
            "status": true, "repoList": true, "settings": true, "repository": false, "otherRepository": false,
            "cleanup": false, "otherCleanup": false, "allCleanup": false,
        ])
    }

    /// Cleanup reads on it since #1003: the idle period and the merge target decide what is a candidate. The golden
    /// notification is about one repository; a change of the app's own settings reaches every Cleanup list.
    func testSettingsChanged() throws {
        XCTAssertEqual(try row(event(.settings)), [
            "status": false, "repoList": false, "settings": true, "repository": false, "otherRepository": false,
            "cleanup": true, "otherCleanup": false, "allCleanup": true,
        ])
        let app = ClientEvent.notification(.settingsChanged(try TadpoleCoding.makeDecoder().decode(
            SettingsChanged.self, from: Data("{\"subscription_id\":\"made-up\",\"seq\":1,\"scope\":\"app\"}".utf8))))
        XCTAssertEqual(try row(app), [
            "status": false, "repoList": false, "settings": true, "repository": false, "otherRepository": false,
            "cleanup": true, "otherCleanup": true, "allCleanup": true,
        ])
    }

    /// The tests above cover each topic the app subscribes to. A topic added to the subscription without a row here
    /// fails this test (and the `event(_:)` switch above stops compiling for a new `EventTopic` case).
    func testEveryTopicTheAppSubscribesToHasARow() throws {
        let covered: Set<EventTopic> = [.repos, .worktrees, .attention, .settings]
        XCTAssertEqual(Set(DaemonClient.allTopics), covered, "a new topic needs a row in EventScope and a test above")
        for topic in covered { _ = try event(topic) }
    }
}
