import XCTest
import TadpoleClient
import TadpoleCore
@testable import TadpoleSpace

final class PresentationTests: XCTestCase {
    let measured = ["shared_bytes": 2_100_000_000, "private_bytes": 48_000_000, "estimated_reclaimable_bytes": 48_000_000]

    func dir(_ name: String, files: Int = 100, logical: Int, allocated: Int? = nil, linked: Int = 0, truncated: Bool = false) -> IgnoredDirectory {
        IgnoredDirectory(name: name, stats: DirectoryStats(
            files: files, logicalBytes: logical, allocatedBytes: allocated ?? logical,
            hardLinkedFiles: linked, truncated: truncated))
    }

    func section(space: [String: Int]? = nil, unmeasurable: (Int, Int) = (0, 0), state: ScanState = .notScanned,
                 presence: String = "present") throws -> SpacePresentation.Section {
        let ws = try worktrees(space: space ?? measured, unmeasurable: unmeasurable, presence: presence)
        let w = try XCTUnwrap(ws.first)
        return try XCTUnwrap(SpacePresentation.make(worktrees: [w], scans: [w.id: state]).sections.first)
    }

    // MARK: The service's physical estimate

    func testPhysicalLineIsLabelledAnEstimateAndKeptApartFromLogicalSize() throws {
        let s = try section(state: .done(IgnoredScan(directories: [dir("node_modules", logical: 469_600_000)], looseFiles: nil, packageManagers: [])))
        XCTAssertEqual(s.physicalText, "Incremental physical (service estimate): 48.0 MB private to this worktree, 2.1 GB shared with others")
        XCTAssertEqual(s.logicalTotalText, "Logical size of ignored folders: 469.6 MB")
        XCTAssertNotEqual(s.physicalText, s.logicalTotalText)
    }

    func testUnmeasuredSpaceIsSaidInWordsNeverZeroBytes() throws {
        let s = try section(space: ["shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0])
        XCTAssertEqual(s.physicalText, "Incremental physical: not measured")
        XCTAssertFalse(s.physicalText.contains("0 B"))
    }

    // MARK: "Measuring…" until the numbers arrive (#260)

    private func unmeasuredSection(measuring: Bool, files: Int = 0) throws -> SpacePresentation.Section {
        let ws = try worktrees(
            space: ["shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0], unmeasurable: (files, 0))
        return try XCTUnwrap(SpacePresentation.make(worktrees: [ws[0]], scans: [:], measuring: measuring).sections.first)
    }

    func testSpaceTheServiceHasNotMeasuredYetSaysMeasuringNeverZeroOrBlank() throws {
        let s = try unmeasuredSection(measuring: true)
        XCTAssertEqual(s.privateText, "Measuring…")
        XCTAssertEqual(s.privateText, PlainWords.measuringWords, "the same word as the table and Cleanup")
        XCTAssertEqual(s.physicalText, "Incremental physical: measuring…")
        XCTAssertFalse(s.isMeasured)
        XCTAssertEqual(s.privateBytes, 0)
        XCTAssertFalse(s.privateText.contains("0 B"))
    }

    func testOnceTheAppHasStoppedAskingSpaceSaysNotMeasured() throws {
        let s = try unmeasuredSection(measuring: false)
        XCTAssertEqual(s.privateText, "Space not measured")
        XCTAssertEqual(s.physicalText, "Incremental physical: not measured")
    }

    func testFilesThatCannotBeMeasuredAreNeverCalledMeasuring() throws {
        let s = try unmeasuredSection(measuring: true, files: 2)
        XCTAssertEqual(s.privateText, "Space not measured")
        XCTAssertEqual(s.physicalText, "Incremental physical: not measured (2 files could not be measured)")
    }

    func testMeasuredSpaceIgnoresTheMeasuringFlag() throws {
        let ws = try worktrees(space: measured)
        let s = try XCTUnwrap(SpacePresentation.make(worktrees: [ws[0]], scans: [:], measuring: true).sections.first)
        XCTAssertEqual(s.privateText, "48.0 MB")
    }

    func testUnmeasurableFilesAreCountedAndNotAddedToTheNumbers() throws {
        let s = try section(unmeasurable: (3, 9_000_000))
        XCTAssertTrue(s.physicalText.hasSuffix("; 3 files could not be measured (at most 9.0 MB allocated, not counted)"), s.physicalText)
    }

    func testAllZeroWithUnmeasurableFilesStillSaysNotMeasured() throws {
        let s = try section(space: ["shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0], unmeasurable: (1, 4096))
        XCTAssertEqual(s.physicalText, "Incremental physical: not measured (1 file could not be measured)")
    }

    // MARK: Scan states

    func testNotScannedOffersAScanAndShowsNoNumbers() throws {
        let s = try section(state: .notScanned)
        XCTAssertTrue(s.canScan)
        XCTAssertTrue(s.directories.isEmpty)
        XCTAssertNil(s.logicalTotalText)
        XCTAssertEqual(s.scanText, "Ignored folders not scanned yet")
    }

    func testScanningDisablesScan() throws {
        let s = try section(state: .scanning)
        XCTAssertFalse(s.canScan)
        XCTAssertEqual(s.scanText, "Scanning ignored folders")
    }

    func testFailedScanSaysWhy() throws {
        let s = try section(state: .failed("boom"))
        XCTAssertTrue(s.canScan)
        XCTAssertEqual(s.scanText, "Ignored folders could not be scanned: boom")
    }

    func testUnavailableScanSaysGitCouldNotListThem() throws {
        let s = try section(state: .done(.unavailable("not a git repository")))
        XCTAssertEqual(s.scanText, "Ignored folders could not be listed by Git: not a git repository")
        XCTAssertNil(s.logicalTotalText)
        XCTAssertTrue(s.directories.isEmpty)
    }

    /// #744 D11: ignored files outside any ignored folder are not "nothing ignored".
    func testOnlyLooseIgnoredFilesIsNotNothingIgnored() throws {
        let loose = DirectoryStats(files: 1, logicalBytes: 1_000, allocatedBytes: 4_096, hardLinkedFiles: 0, truncated: false)
        let only = try section(state: .done(IgnoredScan(directories: [], looseFiles: loose, packageManagers: [])))
        XCTAssertEqual(only.foldersText, "1 ignored file outside those folders: 1.0 KB logical")
        XCTAssertNotEqual(only.foldersText, "Nothing ignored by Git")
        let none = try section(state: .done(IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])))
        XCTAssertEqual(none.foldersText, "Nothing ignored by Git")
        let several = DirectoryStats(files: 3, logicalBytes: 1_000, allocatedBytes: 4_096, hardLinkedFiles: 0, truncated: false)
        XCTAssertEqual(try section(state: .done(IgnoredScan(directories: [], looseFiles: several, packageManagers: []))).foldersText,
                       "3 ignored files outside those folders: 1.0 KB logical")
    }

    func testMissingWorktreeCannotBeScanned() throws {
        let s = try section(presence: "missing")
        XCTAssertFalse(s.canScan)
        XCTAssertEqual(s.scanText, "Not scanned: the folder is missing")
        let off = try section(presence: "volume_offline")
        XCTAssertEqual(off.scanText, "Not scanned: the volume is offline")
        let unk = try section(presence: "unknown")
        XCTAssertEqual(unk.scanText, "Not scanned: presence unknown")
    }

    // MARK: Directories

    func testDirectoryRowsShowLogicalAndAllocatedSeparatelyAndNeverAPhysicalPerFolder() throws {
        let scan = IgnoredScan(
            directories: [dir("node_modules", files: 52_939, logical: 469_600_000, allocated: 611_900_000)],
            looseFiles: nil, packageManagers: [])
        let row = try XCTUnwrap(try section(state: .done(scan)).directories.first)
        XCTAssertEqual(row.name, "node_modules")
        XCTAssertEqual(row.logicalText, "469.6 MB logical (52939 files)")
        XCTAssertEqual(row.allocatedText, "611.9 MB allocated on disk, shared blocks counted in full")
        XCTAssertFalse(row.logicalText.lowercased().contains("physical"))
    }

    func testUnreachedAndTruncatedFoldersAreSaidNotZeroed() throws {
        let scan = IgnoredScan(
            directories: [dir("a", files: 5, logical: 100, truncated: true), IgnoredDirectory(name: "b", stats: nil)],
            looseFiles: nil, packageManagers: [])
        let s = try section(state: .done(scan))
        XCTAssertEqual(s.directories[0].logicalText, "at least 100 B logical (at least 5 files)")
        XCTAssertEqual(s.directories[1].logicalText, "not measured (scan limit reached)")
        XCTAssertEqual(s.directories[1].allocatedText, "")
        XCTAssertEqual(s.scanText, "Partial scan: the limit was reached, so sizes marked \"at least\" or \"not measured\" are lower bounds or missing")
        XCTAssertEqual(s.logicalTotalText, "Logical size of ignored folders: at least 100 B")
    }

    func testHardLinkEvidenceWording() throws {
        func links(_ files: Int, _ linked: Int) throws -> String {
            let scan = IgnoredScan(directories: [dir("node_modules", files: files, logical: 10, linked: linked)], looseFiles: nil, packageManagers: [])
            return try XCTUnwrap(try section(state: .done(scan)).directories.first).linksText
        }
        XCTAssertEqual(try links(100, 97), "97 of 100 files are hard-linked (shared with other paths)")
        XCTAssertEqual(try links(100, 10), "10 of 100 files are hard-linked")
        XCTAssertEqual(try links(100, 0), "no hard links found (a copy-on-write clone cannot be told from a copy this way)")
        XCTAssertEqual(try links(0, 0), "no files")
    }

    func testLooseIgnoredFilesAreListed() throws {
        let scan = IgnoredScan(
            directories: [],
            looseFiles: DirectoryStats(files: 3, logicalBytes: 1500, allocatedBytes: 12288, hardLinkedFiles: 0, truncated: false),
            packageManagers: [])
        let s = try section(state: .done(scan))
        XCTAssertEqual(s.looseFilesText, "3 ignored files outside those folders: 1.5 KB logical")
        XCTAssertEqual(s.logicalTotalText, "Logical size of ignored folders: 1.5 KB")
    }

    func testNothingIgnoredIsSaid() throws {
        let s = try section(state: .done(IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])))
        XCTAssertEqual(s.scanText, "Nothing ignored by Git in this worktree")
        XCTAssertEqual(s.logicalTotalText, "Logical size of ignored folders: 0 B")
    }

    // MARK: Advice

    func advice(_ pm: [PackageManager], files: Int = 100, linked: Int = 0) throws -> [String] {
        let scan = IgnoredScan(directories: [dir("node_modules", files: files, logical: 10, linked: linked)], looseFiles: nil, packageManagers: pm)
        return try section(state: .done(scan)).advice
    }

    func testNpmAndYarnClassicAreFullCopiesAndCiteTheSpike() throws {
        for pm in [PackageManager.npm, .yarnClassic] {
            let a = try advice([pm])
            XCTAssertEqual(a.count, 1)
            XCTAssertTrue(a[0].hasPrefix("\(pm.displayName): every worktree gets its own full copy of node_modules."), a[0])
            XCTAssertTrue(a[0].contains("measured in a spike on one Mac"), a[0])
            XCTAssertTrue(a[0].contains("Tadpole does not share these files today"), a[0])
        }
    }

    func testPnpmWithHardLinksIsGoodNewsAndWithoutIsAStoreWarning() throws {
        XCTAssertTrue(try advice([.pnpm], files: 100, linked: 97)[0].contains("hard-linked from a store"))
        let none = try advice([.pnpm], files: 100, linked: 0)[0]
        XCTAssertTrue(none.contains("no hard links"), none)
        XCTAssertTrue(none.contains("different volume"), none)
        XCTAssertTrue(none.contains("not confirmed"), none)
    }

    func testBunAndOtherYarnAndMultipleManagers() throws {
        XCTAssertTrue(try advice([.bun])[0].contains("clone"))
        XCTAssertEqual(try advice([.yarnOther]), ["yarn (not classic): not measured, so there is no advice."])
        let two = try advice([.npm, .pnpm])
        XCTAssertEqual(two.first, "More than one lockfile was found (npm, pnpm), so the tree may come from either.")
    }

    func testNoManagerMeansNoAdvice() throws {
        XCTAssertEqual(try advice([]), [])
    }

    // MARK: The estimate notice

    func testNoticeSaysWhatIsEstimatedAndWhatIsMeasured() {
        let n = SpacePresentation.make(worktrees: [], scans: [:]).notice
        XCTAssertTrue(n.contains { $0.contains("Logical size") && $0.contains("shared") })
        XCTAssertTrue(n.contains { $0.contains("estimate") && $0.contains("service") })
        XCTAssertTrue(n.contains { $0.contains("Neither") && $0.contains("would free") })
    }
}
