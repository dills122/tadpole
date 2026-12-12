import Foundation
import XCTest
@testable import TadpoleSpace

/// swift-audit B3 (U, V): the Git lister drains the error pipe while it reads the answer, and the scan waits for a
/// child on a thread of its own.
final class ProcessIOTests: XCTestCase {
    var root: URL!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("tp-space-io-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }
    override func tearDown() { try? FileManager.default.removeItem(at: root) }

    /// U: a program that writes more to its error pipe than the pipe holds (64 KiB) before it answers. Reading the answer
    /// to its end first leaves both sides waiting until the 30 s kill; draining both pipes at once does not.
    func testAGitThatWritesALotToItsErrorPipeStillAnswers() throws {
        let script = root.appendingPathComponent("fake-git")
        try """
            #!/bin/sh
            head -c 300000 /dev/zero | tr '\\0' 'w' 1>&2
            printf 'node_modules/\\0app.log\\0'
            """.write(to: script, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
        let lister = GitIgnoredPathLister(timeoutSeconds: 5, launch: ["/bin/sh", script.path])
        XCTAssertEqual(try lister.ignoredPaths(worktreePath: root.path), ["node_modules/", "app.log"])
    }

    /// A failing Git still reports its own words, however much it wrote.
    func testAFailingGitReportsItsErrorText() throws {
        let script = root.appendingPathComponent("fake-git")
        try "#!/bin/sh\necho 'fatal: not a git repository' 1>&2\nexit 128\n".write(to: script, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
        let lister = GitIgnoredPathLister(timeoutSeconds: 5, launch: ["/bin/sh", script.path])
        XCTAssertThrowsError(try lister.ignoredPaths(worktreePath: root.path)) { error in
            XCTAssertEqual("\(error)", "fatal: not a git repository")
        }
    }

    /// V: every scan blocks in its lister until all of them are inside it. That only happens when more scans run at once
    /// than the cooperative pool has threads.
    func testMoreScansThanThePoolHasThreadsAllRunAtOnce() async {
        let scans = ProcessInfo.processInfo.activeProcessorCount + 2
        let meeting = Meeting(parties: scans)
        let path = root.path
        let scanner = FileSystemIgnoredScanner(lister: MeetingLister(meeting: meeting), homePath: path)
        let results = await withTaskGroup(of: IgnoredScan.self) { group in
            for _ in 0..<scans { group.addTask { await scanner.scan(worktreePath: path) } }
            return await group.reduce(into: []) { $0.append($1) }
        }
        XCTAssertEqual(results.count, scans)
        XCTAssertTrue(results.allSatisfy { $0.unavailableReason == nil }, "\(results.compactMap(\.unavailableReason))")
    }
}

/// Lets `parties` threads leave only once all have arrived. Gives up after 20 s so a bug fails instead of hanging.
private final class Meeting: @unchecked Sendable {
    private let condition = NSCondition()
    private let parties: Int
    private var arrived = 0
    init(parties: Int) { self.parties = parties }

    func arriveAndWait() -> Bool {
        condition.lock()
        defer { condition.unlock() }
        arrived += 1
        condition.broadcast()
        let limit = Date().addingTimeInterval(20)
        while arrived < parties {
            if !condition.wait(until: limit) { return false }
        }
        return true
    }
}

private struct MeetingLister: IgnoredPathLister {
    let meeting: Meeting
    func ignoredPaths(worktreePath: String) throws -> [String] {
        guard meeting.arriveAndWait() else { throw GitIgnoredPathLister.Failure(description: "never met the other scans") }
        return []
    }
}
