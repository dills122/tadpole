import Foundation
import XCTest
@testable import TreepoolClient

/// Opt-in: talks to the real Rust stub daemon. Not part of check.sh.
///   cargo run -p treepool-daemon --bin treepool-stub -- --socket /tmp/tp-stub.sock &
///   TREEPOOL_STUB_SOCKET=/tmp/tp-stub.sock swift test --filter StubDaemonInteropTests
final class StubDaemonInteropTests: XCTestCase {
    func testClientTalksToTheRustStub() async throws {
        guard let path = ProcessInfo.processInfo.environment["TREEPOOL_STUB_SOCKET"] else {
            throw XCTSkip("TREEPOOL_STUB_SOCKET not set")
        }
        let client = DaemonClient(socketPath: path)
        await client.start()
        var status: StatusResult?
        for await state in client.stateUpdates() {
            if case .connected(let s) = state { status = s; break }
        }
        XCTAssertEqual(status?.apiVersion, "treepool/0")
        let repos = try await client.reposList()
        XCTAssertFalse(repos.repos.isEmpty)
        let settings = try await client.settingsGet(repoId: repos.repos[0].id)
        XCTAssertEqual(settings.repoId, repos.repos[0].id)
        await client.stop()
    }
}
