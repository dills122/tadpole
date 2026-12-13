import Foundation
import XCTest
@testable import TadpoleSpace

/// swift-audit C1 items D10, D17 and D18. Real folders under a disposable temp directory; a fake lister, so no Git.
final class SpaceCorrectnessTests: XCTestCase {
    private var root: URL!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("tp-c1-\(UUID().uuidString)")
            .resolvingSymlinksInPath()
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDown() { try? FileManager.default.removeItem(at: root) }

    private struct Lister: IgnoredPathLister {
        let paths: [String]
        func ignoredPaths(worktreePath: String) throws -> [String] { paths }
    }

    private func scan(_ paths: [String], limits: ScanLimits = ScanLimits()) -> IgnoredScan {
        FileSystemIgnoredScanner.scanSync(
            worktreePath: root.path, lister: Lister(paths: paths), limits: limits, homePath: root.path)
    }

    private func section(_ scan: IgnoredScan) throws -> SpacePresentation.Section {
        let tree = try XCTUnwrap(worktrees(space: [
            "private_bytes": 1, "shared_bytes": 0, "estimated_reclaimable_bytes": 1,
        ]).first)
        return try XCTUnwrap(SpacePresentation.make(worktrees: [tree], scans: [tree.id: .done(scan)]).sections.first)
    }

    // D10
    func testAFolderThatCannotBeOpenedIsNotACompleteCount() throws {
        let fm = FileManager.default
        let sub = root.appendingPathComponent("ignored/sub")
        try fm.createDirectory(at: sub, withIntermediateDirectories: true)
        try Data(count: 4096).write(to: sub.appendingPathComponent("blob"))
        XCTAssertEqual(chmod(sub.path, 0), 0)
        defer { chmod(sub.path, 0o755) }
        let result = scan(["ignored/"])
        XCTAssertFalse(result.isComplete, "a folder that could not be opened was not counted")
        XCTAssertEqual(result.directories.first?.stats?.truncated, true)
        let text = try section(result).scanText
        XCTAssertTrue(text.contains("could not be read"))
        XCTAssertFalse(text.contains("limit"))
    }

    func testDeniedSiblingNeverStopsTheRemainingWalk() throws {
        // Rotate the denial through every traversal position, regardless of readdir order.
        for order in [[1, 2, 3, 4, 5], [5, 4, 3, 2, 1]] {
            let parent = "ignored-\(order[0])"
            for size in order {
                let folder = root.appendingPathComponent("\(parent)/\(size)")
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                try Data(count: size).write(to: folder.appendingPathComponent("blob"))
            }
            for denied in order {
                let folder = root.appendingPathComponent("\(parent)/\(denied)")
                XCTAssertEqual(chmod(folder.path, 0), 0)
                defer { chmod(folder.path, 0o755) }
                let result = scan([parent + "/"])
                let stats = try XCTUnwrap(result.directories.first?.stats)
                XCTAssertFalse(result.isComplete)
                XCTAssertEqual(stats.files, 4, "denied \(folder.lastPathComponent), order \(order)")
                XCTAssertEqual(stats.logicalBytes, 15 - denied)
            }
        }
    }

    func testUnreadableLooseFileIsPartialEvenWhenNoFileWasCounted() throws {
        let folder = root.appendingPathComponent("closed")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try Data(count: 1).write(to: folder.appendingPathComponent("hidden"))
        try Data(count: 2).write(to: root.appendingPathComponent("visible"))
        XCTAssertEqual(chmod(folder.path, 0), 0)
        defer { chmod(folder.path, 0o755) }
        for paths in [["closed/hidden"], ["closed/hidden", "visible"], ["visible", "closed/hidden"]] {
            let result = scan(paths)
            XCTAssertFalse(result.isComplete)
            XCTAssertEqual(result.looseFiles?.files, paths.count - 1)
            let display = try section(result)
            XCTAssertFalse(display.foldersText.contains("Nothing ignored"))
            XCTAssertTrue(display.looseFilesText?.contains("at least") == true)
        }
    }

    func testAReadableFolderStaysComplete() throws {
        let dir = root.appendingPathComponent("d")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try Data(count: 10).write(to: dir.appendingPathComponent("x"))
        let full = scan(["d/"])
        XCTAssertTrue(full.isComplete)
        XCTAssertEqual(full.directories.first?.stats?.files, 1)
    }

    func testLooseFileIsPartialOnlyWhenTheBudgetSkipsIt() throws {
        try Data(count: 1).write(to: root.appendingPathComponent("loose"))
        XCTAssertTrue(scan(["loose"], limits: ScanLimits(maxEntries: 1)).isComplete)
        let skipped = scan(["loose"], limits: ScanLimits(maxEntries: 0))
        XCTAssertFalse(skipped.isComplete)
        XCTAssertTrue(try section(skipped).scanText.contains("limit"))
    }

    // D17
    func testCargoReadsTheExtensionlessConfigWhenBothExist() throws {
        let fm = FileManager.default
        let repo = root.appendingPathComponent("repo"), alias = root.appendingPathComponent("alias")
        let cargo = repo.appendingPathComponent(".cargo"), shared = root.appendingPathComponent("shared")
        try fm.createDirectory(at: cargo, withIntermediateDirectories: true)
        try fm.createDirectory(at: shared, withIntermediateDirectories: true)
        try fm.createSymbolicLink(at: alias, withDestinationURL: repo)
        try Data().write(to: repo.appendingPathComponent("Cargo.toml"))
        func warns() -> Bool {
            FileSystemIgnoredScanner.scanSync(
                worktreePath: alias.path, lister: Lister(paths: []), limits: ScanLimits(), homePath: root.path
            ).build.cargoTargetShared
        }
        try Data("[build]\ntarget-dir = \"target\"\n".utf8).write(to: cargo.appendingPathComponent("config.toml"))
        XCTAssertFalse(warns())
        try fm.createDirectory(at: repo.appendingPathComponent("target"), withIntermediateDirectories: true)
        XCTAssertFalse(warns())
        try Data("[build]\ntarget-dir = \"\(shared.path)\"\n".utf8).write(to: cargo.appendingPathComponent("config"))
        XCTAssertTrue(warns())
    }

    func testCargoStillReadsConfigTomlWhenItIsTheOnlyFile() {
        let files = ["/w/.cargo/config.toml": "[build]\ntarget-dir = \"/shared\"\n"]
        let configs = CargoConfigLoader.load(worktreePath: "/w", homePath: "/h", read: { files[$0] })
        XCTAssertEqual(configs.first?.keys.targetDir, "/shared")
    }

    // D18
    func testAliasedRootKeepsLocalTargetsPrivateBeforeAndAfterCreation() throws {
        let fm = FileManager.default
        let repo = root.appendingPathComponent("repo"), alias = root.appendingPathComponent("alias")
        try fm.createDirectory(at: repo, withIntermediateDirectories: true)
        try fm.createSymbolicLink(at: alias, withDestinationURL: repo)
        for target in ["target", "out/nested/build"] {
            let local = repo.appendingPathComponent(target)
            for exists in [false, true] {
                if exists { try fm.createDirectory(at: local, withIntermediateDirectories: true) }
                for path in [target, local.path, alias.appendingPathComponent(target).path] {
                    let config = CargoConfigFile(baseDir: alias.path, keys: CargoBuildKeys(targetDir: path))
                    XCTAssertFalse(CargoTargetSharing.isShared(worktreePath: alias.path, configs: [config]),
                                   "\(path), exists: \(exists)")
                }
            }
        }
    }

    func testATargetThatIsALinkToAFolderOutsideIsShared() throws {
        let fm = FileManager.default
        let repo = root.appendingPathComponent("repo"), shared = root.appendingPathComponent("shared")
        try fm.createDirectory(at: repo, withIntermediateDirectories: true)
        try fm.createDirectory(at: shared, withIntermediateDirectories: true)
        try fm.createSymbolicLink(atPath: repo.path + "/target", withDestinationPath: shared.path)
        let config = CargoConfigFile(baseDir: repo.path, keys: CargoConfigParser.parse("[build]\ntarget-dir = \"target\"\n"))
        XCTAssertTrue(CargoTargetSharing.isShared(worktreePath: repo.path, configs: [config]))
        let nested = CargoConfigFile(baseDir: repo.path, keys: CargoBuildKeys(buildDir: "target/new/build"))
        XCTAssertTrue(CargoTargetSharing.isShared(worktreePath: repo.path, configs: [nested]))
    }

    func testAPlainTargetInsideTheWorktreeIsNotShared() throws {
        let repo = root.appendingPathComponent("repo")
        try FileManager.default.createDirectory(at: repo.appendingPathComponent("target"), withIntermediateDirectories: true)
        let config = CargoConfigFile(baseDir: repo.path, keys: CargoConfigParser.parse("[build]\ntarget-dir = \"target\"\n"))
        XCTAssertFalse(CargoTargetSharing.isShared(worktreePath: repo.path, configs: [config]))
    }

    func testTheSameWorktreeReachedThroughAnAliasIsNotShared() throws {
        let fm = FileManager.default
        let real = root.appendingPathComponent("real"), alias = root.appendingPathComponent("alias")
        try fm.createDirectory(at: real.appendingPathComponent("target"), withIntermediateDirectories: true)
        try fm.createSymbolicLink(atPath: alias.path, withDestinationPath: real.path)
        let config = CargoConfigFile(baseDir: alias.path, keys: CargoConfigParser.parse("[build]\ntarget-dir = \"\(real.path)/target\"\n"))
        XCTAssertFalse(CargoTargetSharing.isShared(worktreePath: alias.path, configs: [config]), "a path spelling is not a different folder")
    }
}
