import Foundation
import XCTest
@testable import TadpoleClient

/// Opt-in: talks to the real Rust stub daemon. Not part of check.sh.
///   cargo run -p tadpole-daemon --bin tadpole-stub -- --socket /tmp/tp-stub.sock &
///   TADPOLE_STUB_SOCKET=/tmp/tp-stub.sock swift test --filter StubDaemonInteropTests
final class StubDaemonInteropTests: XCTestCase {
    func testClientTalksToTheRustStub() async throws {
        guard let path = ProcessInfo.processInfo.environment["TADPOLE_STUB_SOCKET"] else {
            throw XCTSkip("TADPOLE_STUB_SOCKET not set")
        }
        let client = DaemonClient(socketPath: path)
        await client.start()
        var status: StatusResult?
        for await state in client.stateUpdates() {
            if case .connected(let s) = state { status = s; break }
        }
        XCTAssertEqual(status?.apiVersion, "tadpole/0")
        let repos = try await client.reposList()
        XCTAssertFalse(repos.repos.isEmpty)
        let settings = try await client.settingsGet(repoId: repos.repos[0].id)
        XCTAssertEqual(settings.repoId, repos.repos[0].id)
        await client.stop()
    }
}
