import XCTest
import os
@testable import TadpoleSpace

/// Real directories under a disposable temp folder; a fake lister, so no Git is needed.
final class ScannerTests: XCTestCase {
    var root: URL!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("tp-space-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }
    override func tearDown() { try? FileManager.default.removeItem(at: root) }

    struct Lister: IgnoredPathLister {
        let paths: [String]
        var fail: String?
        func ignoredPaths(worktreePath: String) throws -> [String] {
            if let fail { throw GitIgnoredPathLister.Failure(description: fail) }
            return paths
        }
    }

    func write(_ rel: String, bytes: Int) throws {
        let url = root.appendingPathComponent(rel)
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(repeating: 7, count: bytes).write(to: url)
    }

    func testSumsLogicalBytesFilesAndHardLinksPerDirectory() throws {
        try write("node_modules/a/one.js", bytes: 1000)
        try write("node_modules/a/two.js", bytes: 500)
        try FileManager.default.linkItem(
            at: root.appendingPathComponent("node_modules/a/one.js"),
            to: root.appendingPathComponent("node_modules/a/one-link.js"))
        try write("target/debug/x", bytes: 4000)
        try write("loose.log", bytes: 30)
        let scan = FileSystemIgnoredScanner.scanSync(
            worktreePath: root.path,
            lister: Lister(paths: ["node_modules/", "target/", "loose.log"]), limits: ScanLimits())
        XCTAssertNil(scan.unavailableReason)
        // Largest first.
        XCTAssertEqual(scan.directories.map(\.name), ["target", "node_modules"])
        let nm = try XCTUnwrap(scan.directories.last?.stats)
        // The hard link has the same size as its target; both names are counted, as `du -l` does.
        XCTAssertEqual(nm.files, 3)
        XCTAssertEqual(nm.logicalBytes, 2500)
        XCTAssertEqual(nm.hardLinkedFiles, 2)
        XCTAssertFalse(nm.truncated)
        XCTAssertGreaterThanOrEqual(nm.allocatedBytes, 1500, "allocated is in blocks, never below the data of the distinct files")
        XCTAssertEqual(scan.looseFiles?.files, 1)
        XCTAssertEqual(scan.looseFiles?.logicalBytes, 30)
        XCTAssertTrue(scan.isComplete)
    }

    func testSymbolicLinksAreCountedNotFollowed() throws {
        try write("outside/big", bytes: 100_000)
        try FileManager.default.createDirectory(at: root.appendingPathComponent("node_modules"), withIntermediateDirectories: true)
        try FileManager.default.createSymbolicLink(
            atPath: root.appendingPathComponent("node_modules/link").path,
            withDestinationPath: root.appendingPathComponent("outside").path)
        let scan = FileSystemIgnoredScanner.scanSync(
            worktreePath: root.path, lister: Lister(paths: ["node_modules/"]), limits: ScanLimits())
        let s = try XCTUnwrap(scan.directories.first?.stats)
        XCTAssertEqual(s.files, 1)
        XCTAssertLessThan(s.logicalBytes, 1000, "the link target's 100,000 bytes are not counted")
    }

    func testBudgetStopsTheWalkAndUnreachedDirectoriesHaveNoNumbers() throws {
        for i in 0..<20 { try write("a/f\(i)", bytes: 10) }
        try write("b/f", bytes: 10)
        let scan = FileSystemIgnoredScanner.scanSync(
            worktreePath: root.path, lister: Lister(paths: ["a/", "b/"]), limits: ScanLimits(maxEntries: 5))
        XCTAssertFalse(scan.isComplete)
        let a = try XCTUnwrap(scan.directories.first { $0.name == "a" }?.stats)
        XCTAssertTrue(a.truncated)
        XCTAssertLessThanOrEqual(a.files, 5)
        let b = try XCTUnwrap(scan.directories.first { $0.name == "b" })
        XCTAssertNil(b.stats, "never reached: no numbers, not zeros")
    }

    /// #313: a stopped walk ends early and says so, like a walk that ran out of budget.
    func testACancelledWalkStopsAtOnceAndIsNotComplete() throws {
        for i in 0..<20 { try write("a/f\(i)", bytes: 10) }
        let scan = FileSystemIgnoredScanner.scanSync(
            worktreePath: root.path, lister: Lister(paths: ["a/"]), limits: ScanLimits(), isCancelled: { true })
        XCTAssertFalse(scan.isComplete)
        let a = try XCTUnwrap(scan.directories.first { $0.name == "a" }?.stats)
        XCTAssertTrue(a.truncated)
        XCTAssertLessThan(a.files, 20)
    }

    func testCancellingTheTaskStopsTheAsyncScan() async throws {
        for i in 0..<20 { try write("a/f\(i)", bytes: 10) }
        let scanner = FileSystemIgnoredScanner(lister: Lister(paths: ["a/"]), homePath: root.path)
        let path = root.path
        let task = Task { () -> IgnoredScan in
            while !Task.isCancelled { await Task.yield() }
            return await scanner.scan(worktreePath: path)
        }
        task.cancel()
        let scan = await task.value
        XCTAssertFalse(scan.isComplete, "a scan started after Stop reads nothing")
    }

    @MainActor
    func testCancelledTaskNeverAsksGitForAListing() async {
        struct UnexpectedListing: IgnoredPathLister {
            func ignoredPaths(worktreePath: String) throws -> [String] {
                XCTFail("Stop already cancelled the scan")
                return []
            }
        }
        let path = root.path
        let scanner = FileSystemIgnoredScanner(lister: UnexpectedListing(), homePath: path)
        let task = Task { await scanner.scan(worktreePath: path) }
        task.cancel()  // Still on the main actor, before the task gets its first turn.
        let scan = await task.value
        XCTAssertFalse(scan.isComplete)
    }

    /// Git may return a perfectly good listing after the person has already pressed Stop.
    func testStopDuringGitSkipsTheWalkAndAllEvidenceReads() throws {
        struct LateListing: IgnoredPathLister {
            let stopped: OSAllocatedUnfairLock<Bool>
            func ignoredPaths(worktreePath: String) throws -> [String] {
                stopped.withLock { $0 = true }
                return ["absent/"]
            }
        }
        try write("go.mod", bytes: 10)
        try write("package-lock.json", bytes: 10)
        let stopped = OSAllocatedUnfairLock(initialState: false)
        let scan = FileSystemIgnoredScanner.scanSync(
            worktreePath: root.path, lister: LateListing(stopped: stopped), limits: ScanLimits(),
            homePath: root.path, isCancelled: { stopped.withLock { $0 } })
        XCTAssertFalse(scan.isComplete)
        XCTAssertFalse(scan.directories.contains { $0.stats?.hadReadFailure == true }, "no attempt to open absent/")
        XCTAssertEqual(scan.build, BuildEvidence())
        XCTAssertTrue(scan.packageManagers.isEmpty)
    }

    func testAnUncancelledWalkIsStillComplete() throws {
        for i in 0..<20 { try write("a/f\(i)", bytes: 10) }
        let scan = FileSystemIgnoredScanner.scanSync(
            worktreePath: root.path, lister: Lister(paths: ["a/"]), limits: ScanLimits(), isCancelled: { false })
        XCTAssertTrue(scan.isComplete)
    }

    func testListerFailureIsReportedAsUnavailable() {
        let scan = FileSystemIgnoredScanner.scanSync(
            worktreePath: root.path, lister: Lister(paths: [], fail: "not a git repository"), limits: ScanLimits())
        XCTAssertEqual(scan.unavailableReason, "not a git repository")
        XCTAssertFalse(scan.isComplete)
        XCTAssertTrue(scan.directories.isEmpty)
    }

    func testPackageManagerIsDetectedFromTheRoot() throws {
        try write("pnpm-lock.yaml", bytes: 5)
        try write("node_modules/.pnpm/x", bytes: 5)
        try write("yarn.lock", bytes: 0)
        try Data("# yarn lockfile v1\n".utf8).write(to: root.appendingPathComponent("yarn.lock"))
        let scan = FileSystemIgnoredScanner.scanSync(
            worktreePath: root.path, lister: Lister(paths: ["node_modules/"]), limits: ScanLimits())
        XCTAssertEqual(scan.packageManagers, [.yarnClassic, .pnpm])
    }
}

/// The real Git lister, against a throwaway repository.
final class GitListerTests: XCTestCase {
    func git(_ args: [String], in dir: URL) throws {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        p.arguments = ["git", "-C", dir.path] + args
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        try p.run()
        p.waitUntilExit()
        XCTAssertEqual(p.terminationStatus, 0, "git \(args)")
    }

    func testListsIgnoredDirectoriesAndFilesButNotTrackedOrUntracked() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("tp-git-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir.appendingPathComponent("node_modules/p"), withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        try Data("node_modules/\n*.log\n".utf8).write(to: dir.appendingPathComponent(".gitignore"))
        try Data("x".utf8).write(to: dir.appendingPathComponent("node_modules/p/i.js"))
        try Data("x".utf8).write(to: dir.appendingPathComponent("debug.log"))
        try Data("x".utf8).write(to: dir.appendingPathComponent("untracked.txt"))
        try Data("x".utf8).write(to: dir.appendingPathComponent("tracked.txt"))
        try git(["init", "-q"], in: dir)
        try git(["add", ".gitignore", "tracked.txt"], in: dir)
        let paths = try GitIgnoredPathLister().ignoredPaths(worktreePath: dir.path)
        XCTAssertEqual(Set(paths), ["node_modules/", "debug.log"])
    }

    func testNotARepositoryThrows() {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("tp-nogit-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        XCTAssertThrowsError(try GitIgnoredPathLister().ignoredPaths(worktreePath: dir.path))
    }
}
