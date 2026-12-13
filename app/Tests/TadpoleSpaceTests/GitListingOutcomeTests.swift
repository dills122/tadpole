import Foundation
import TadpoleCore
import TadpoleTestSupport
import XCTest
@testable import TadpoleSpace

/// swift-arch WP5 review: a Git that was ended by the timeout is a failed listing, never an empty or short one that
/// would read as "nothing is ignored". The "Git" is a script in a disposable folder; the timer is fired by hand.
final class GitListingOutcomeTests: XCTestCase {
    var root: URL!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("tp-git-out-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }
    override func tearDown() { try? FileManager.default.removeItem(at: root) }

    final class ManualSchedule: @unchecked Sendable {
        private let lock = NSLock()
        private var fires: [@Sendable () -> Void] = []  // Protected by `lock`.
        var schedule: ProgramRunner.Schedule {
            { [self] _, fire in
                lock.withLock { fires.append(fire) }
                return {}
            }
        }
        var count: Int { lock.withLock { fires.count } }
        func fire(at i: Int) { let f = lock.withLock { fires[i] }; f() }
    }

    @MainActor
    func testAGitEndedByTheTimeoutIsAFailureNotAShortList() async throws {
        let fixture = try ProgramFixture(in: root)
        defer { fixture.checkForLeaks() }
        let script = try fixture.script("printf 'node_modules/\\0'\n" + fixture.hold)
        let manual = ManualSchedule()
        let lister = GitIgnoredPathLister(
            timeoutSeconds: 30, launch: [script.path], runner: ProgramRunner(schedule: manual.schedule))
        let path = root.path
        let listing = Task.detached { () -> Result<IgnoredListing, Error> in
            Result { try lister.ignoredListing(worktreePath: path) }
        }
        await Wait.until("the timeout is armed") { manual.count >= 1 && fixture.ready }

        manual.fire(at: 0)
        switch await listing.value {
        case .success(let got): XCTFail("an ended Git must not give a list: \(got)")
        case .failure(let error): XCTAssertEqual("\(error)", "Git exited with status 15")
        }
    }
}
