import XCTest
@testable import TadpoleSpace

/// The scan's build evidence, read from real files in a disposable folder. A fake lister, so
/// no Git is needed; the "home" is a temp folder too, so nothing outside it is read.
final class BuildEvidenceTests: XCTestCase {
    var base: URL!
    var wt: URL { base.appendingPathComponent("work/repo") }
    var home: URL { base.appendingPathComponent("home") }

    override func setUpWithError() throws {
        base = FileManager.default.temporaryDirectory.appendingPathComponent("tp-build-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: wt, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
    }
    override func tearDown() { try? FileManager.default.removeItem(at: base) }

    struct Lister: IgnoredPathLister {
        let paths: [String]
        func ignoredPaths(worktreePath: String) throws -> [String] { paths }
    }

    func testStopDuringCargoLookupPreventsFollowingReads() {
        var reads = 0
        let evidence = BuildEvidence.gather(
            worktreePath: wt.path, rootNames: ["Cargo.toml"], directories: [".gradle"], homePath: home.path,
            isCancelled: { reads > 0 }, read: { _ in reads += 1; return nil })
        XCTAssertEqual(reads, 1)
        XCTAssertFalse(evidence.gradleDir)
    }

    func touch(_ url: URL, _ text: String = "x") throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try text.write(to: url, atomically: true, encoding: .utf8)
    }

    func scan(_ ignored: [String]) -> IgnoredScan {
        FileSystemIgnoredScanner.scanSync(
            worktreePath: wt.path, lister: Lister(paths: ignored), limits: ScanLimits(), homePath: home.path)
    }

    func testAPlainWorktreeHasNoBuildEvidence() throws {
        try touch(wt.appendingPathComponent("README.md"))
        XCTAssertEqual(scan([]).build, BuildEvidence())
    }

    func testIgnoredFoldersAndRootFilesGiveTheEvidence() throws {
        try touch(wt.appendingPathComponent(".venv/pyvenv.cfg"))
        try touch(wt.appendingPathComponent("go.mod"))
        try touch(wt.appendingPathComponent("build/CMakeCache.txt"))
        try touch(wt.appendingPathComponent(".gradle/file-system.probe"))
        let b = scan([".venv/", "build/", ".gradle/"]).build
        XCTAssertTrue(b.pythonVenv)
        XCTAssertTrue(b.goModule)
        XCTAssertTrue(b.cmakeBuildDir)
        XCTAssertTrue(b.gradleDir)
        XCTAssertFalse(b.hasCargoManifest)
    }

    func testEvidenceNeedsTheFolderToBeIgnoredAndTheMarkerFileToExist() throws {
        // A build folder with no CMakeCache.txt, and a .venv that Git does not report as ignored.
        try touch(wt.appendingPathComponent("build/output.o"))
        try touch(wt.appendingPathComponent(".venv/pyvenv.cfg"))
        let b = scan(["build/"]).build
        XCTAssertFalse(b.cmakeBuildDir)
        XCTAssertFalse(b.pythonVenv)
    }

    func testANestedVenvOrGradleFolderCountsAndAVenvNamedFileDoesNot() throws {
        try touch(wt.appendingPathComponent("svc/venv/pyvenv.cfg"))
        try touch(wt.appendingPathComponent("svc/.gradle/x"))
        let b = scan(["svc/venv/", "svc/.gradle/"]).build
        XCTAssertTrue(b.pythonVenv)
        XCTAssertTrue(b.gradleDir)
    }

    func testASharedCargoTargetInTheHomeConfigIsSeenOnlyForACargoWorktree() throws {
        try touch(home.appendingPathComponent(".cargo/config.toml"), "[build]\ntarget-dir = \"/shared/t\"\n")
        let none = scan([]).build
        XCTAssertFalse(none.hasCargoManifest)
        XCTAssertFalse(none.cargoTargetShared, "not a Cargo worktree: nothing to warn about")
        try touch(wt.appendingPathComponent("Cargo.toml"), "[package]\n")
        let b = scan([]).build
        XCTAssertTrue(b.hasCargoManifest)
        XCTAssertTrue(b.cargoTargetShared)
    }

    func testAWorktreeLocalTargetDirOverridesAndIsNotWarned() throws {
        try touch(home.appendingPathComponent(".cargo/config.toml"), "[build]\ntarget-dir = \"/shared/t\"\n")
        try touch(wt.appendingPathComponent("Cargo.toml"), "[package]\n")
        try touch(wt.appendingPathComponent(".cargo/config.toml"), "[build]\ntarget-dir = \"target\"\n")
        XCTAssertFalse(scan([]).build.cargoTargetShared)
    }

    func testAnInvalidOrUnreadableCargoConfigIsIgnored() throws {
        try touch(wt.appendingPathComponent("Cargo.toml"), "[package]\n")
        try touch(home.appendingPathComponent(".cargo/config.toml"), "[[[ nonsense \u{0}")
        try FileManager.default.createDirectory(
            at: wt.appendingPathComponent(".cargo/config.toml"), withIntermediateDirectories: true)
        let b = scan([]).build
        XCTAssertTrue(b.hasCargoManifest)
        XCTAssertFalse(b.cargoTargetShared)
    }

    func testTheScanWritesNothing() throws {
        try touch(wt.appendingPathComponent("Cargo.toml"), "[package]\n")
        try touch(home.appendingPathComponent(".cargo/config.toml"), "[build]\ntarget-dir = \"/shared/t\"\n")
        func listing() -> [String] {
            let e = FileManager.default.enumerator(atPath: base.path)
            return (e?.allObjects as? [String] ?? []).sorted()
        }
        let before = listing()
        _ = scan([])
        XCTAssertEqual(listing(), before)
    }
}
