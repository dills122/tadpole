import XCTest
import TadpoleClient
@testable import TadpoleSpace

/// UI-6 (docs/design/app-ui.md 4.6.4): a table sorted by private bytes with an inline bar, an unmeasured
/// row that says so in words, and the Time Machine caveat on "freed".
final class SpaceTableTests: XCTestCase {
    func space(_ priv: Int, shared: Int = 40_000_000, reclaim: Int? = nil) -> [String: Int] {
        ["shared_bytes": shared, "private_bytes": priv, "estimated_reclaimable_bytes": reclaim ?? priv]
    }
    let unmeasured = ["shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0]

    func make(_ spaces: [[String: Int]]) throws -> SpacePresentation {
        .make(worktrees: try worktrees(spaces: spaces), scans: [:])
    }

    // MARK: Bar scale

    func testTheLargestRowIsFullAndOthersAreInProportion() {
        XCTAssertEqual(SpacePresentation.barFraction(bytes: 1_200, largest: 1_200), 1.0)
        XCTAssertEqual(SpacePresentation.barFraction(bytes: 300, largest: 1_200), 0.25)
    }

    func testZeroAndNoLargestAreEmptyNeverNaN() {
        XCTAssertEqual(SpacePresentation.barFraction(bytes: 0, largest: 1_200), 0)
        XCTAssertEqual(SpacePresentation.barFraction(bytes: 5, largest: 0), 0)
        XCTAssertEqual(SpacePresentation.barFraction(bytes: -1, largest: 10), 0)
    }

    func testABarNeverPassesFull() {
        XCTAssertEqual(SpacePresentation.barFraction(bytes: 2_000, largest: 1_000), 1.0)
    }

    func testRowsCarryTheirBarScaledToTheLargestAndUnmeasuredIsEmpty() throws {
        let p = try make([space(310_000_000), space(1_200_000_000), unmeasured])
        let byBranch = Dictionary(uniqueKeysWithValues: p.sections.map { ($0.title, $0) })
        XCTAssertEqual(byBranch["b1"]?.barFraction, 1.0)
        XCTAssertEqual(try XCTUnwrap(byBranch["b0"]?.barFraction), 310.0 / 1200.0, accuracy: 0.0001)
        XCTAssertEqual(byBranch["b2"]?.barFraction, 0)
    }

    // MARK: Order and words

    func testRowsAreSortedByPrivateBytesLargestFirstAndUnmeasuredLast() throws {
        let p = try make([unmeasured, space(310_000_000), space(1_200_000_000)])
        XCTAssertEqual(p.sections.map(\.title), ["b2", "b1", "b0"])
    }

    func testTheColumnsAreWordedAndAnUnmeasuredRowSaysSoNeverZero() throws {
        let p = try make([space(1_200_000_000, shared: 40_000_000, reclaim: 1_100_000_000), unmeasured])
        let measured = p.sections[0]
        XCTAssertEqual(measured.privateText, "1.2 GB")
        XCTAssertEqual(measured.sharedText, "40.0 MB")
        XCTAssertEqual(measured.reclaimableText, "about 1.1 GB")
        XCTAssertTrue(measured.isMeasured)
        let none = p.sections[1]
        XCTAssertFalse(none.isMeasured)
        XCTAssertEqual(none.privateText, "Space not measured")
        XCTAssertEqual(none.sharedText, "")
        XCTAssertEqual(none.reclaimableText, "")
        for t in [none.privateText, none.sharedText, none.reclaimableText] { XCTAssertFalse(t.contains("0 B"), t) }
    }

    /// #604: Tadpole never removes the main checkout, so "about 0 B" reclaimable read as a measured estimate when
    /// it is really "not removable".
    func testTheMainCheckoutSaysNotRemovableInsteadOfAboutZeroBytes() throws {
        let ws = try worktrees(space: space(310_000_000, reclaim: 0))
        let main = try XCTUnwrap(ws.first { $0.kind == .main })
        let linked = try XCTUnwrap(ws.first { $0.kind == .linked })
        let p = SpacePresentation.make(worktrees: [main, linked], scans: [:])
        let mainRow = try XCTUnwrap(p.sections.first { $0.id == main.id })
        XCTAssertEqual(mainRow.reclaimableText, "Not removable")
        XCTAssertFalse(mainRow.reclaimableText.contains("0 B"))
        XCTAssertEqual(mainRow.privateText, "310.0 MB", "the main checkout's own size is still a measured number")
        XCTAssertEqual(try XCTUnwrap(p.sections.first { $0.id == linked.id }).reclaimableText, "about 0 B",
                       "a linked worktree keeps the service's estimate, even when it is zero")
        XCTAssertEqual(SpacePresentation.notRemovableWords, "Not removable")
    }

    func testAnUnmeasuredMainCheckoutStillSaysNothingInTheReclaimableColumn() throws {
        let ws = try worktrees(space: unmeasured)
        let main = try XCTUnwrap(ws.first { $0.kind == .main })
        let row = try XCTUnwrap(SpacePresentation.make(worktrees: [main], scans: [:]).sections.first)
        XCTAssertEqual(row.reclaimableText, "", "not measured stays in words in the private column")
    }

    // MARK: Scan

    func testIgnoredFoldersColumnSaysNotScannedThenNamesTheLargestFolder() throws {
        let ws = try worktrees(spaces: [space(10)])
        let id = ws[0].id
        func folders(_ s: ScanState) -> String {
            SpacePresentation.make(worktrees: ws, scans: [id: s]).sections[0].foldersText
        }
        XCTAssertEqual(folders(.notScanned), "Ignored folders not scanned")
        XCTAssertEqual(folders(.scanning), "Scanning ignored folders…")
        let scan = IgnoredScan(directories: [
            IgnoredDirectory(name: "target", stats: DirectoryStats(files: 9, logicalBytes: 5_000, allocatedBytes: 8_192, hardLinkedFiles: 0, truncated: false)),
            IgnoredDirectory(name: "node_modules", stats: DirectoryStats(files: 9, logicalBytes: 2_100_000_000, allocatedBytes: 2_100_000_000, hardLinkedFiles: 0, truncated: true)),
        ], looseFiles: nil, packageManagers: [])
        XCTAssertEqual(folders(.done(scan)), "node_modules 2.1 GB (at least), 1 more")
        XCTAssertEqual(folders(.done(IgnoredScan(directories: [], looseFiles: nil, packageManagers: []))), "Nothing ignored by Git")
    }

    func testScanAllIsOfferedWhileAnyRowCanBeScanned() throws {
        let ws = try worktrees(spaces: [space(10), space(20)])
        let idle = SpacePresentation.make(worktrees: ws, scans: [:])
        XCTAssertTrue(idle.canScanAll)
        let busy = SpacePresentation.make(worktrees: ws, scans: [ws[0].id: .scanning, ws[1].id: .scanning])
        XCTAssertFalse(busy.canScanAll)
        XCTAssertFalse(SpacePresentation.make(worktrees: [], scans: [:]).canScanAll)
    }

    /// #726 M (button half): one scan running, Scan all waits, so a second press cannot start a second batch.
    func testScanAllWaitsWhileOneWorktreeIsBeingScanned() throws {
        let ws = try worktrees(spaces: [space(10), space(20)])
        let one = SpacePresentation.make(worktrees: ws, scans: [ws[0].id: .scanning])
        XCTAssertTrue(one.canStop, "a scan is running")
        XCTAssertTrue(one.sections.contains(where: \.canScan), "another row could still be scanned by hand")
        XCTAssertFalse(one.canScanAll, "but Scan all waits for the running scan")
    }

    // MARK: The wording that must not overclaim

    func testTheSnapshotCaveatSaysFreedMayBeLowerWithTimeMachineSnapshots() {
        let c = SpacePresentation.snapshotCaveat
        XCTAssertTrue(c.contains("Time Machine"), c)
        XCTAssertTrue(c.contains("snapshots"), c)
        XCTAssertTrue(c.contains("lower"), c)
        XCTAssertFalse(c.contains("\n"), "one line")
    }

    func testTheNoticeStaysAsItWasAndTheCaveatIsAddedSeparately() {
        XCTAssertEqual(SpacePresentation.noticeLines.count, 4)
        XCTAssertFalse(SpacePresentation.noticeLines.contains(SpacePresentation.snapshotCaveat))
    }
}
