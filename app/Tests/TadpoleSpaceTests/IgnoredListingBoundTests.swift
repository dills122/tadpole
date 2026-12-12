import Foundation
import XCTest
@testable import TadpoleSpace

/// swift-arch WP5 (S10, ADR-4): what Git lists is read up to a limit. Past it the list is cut at a whole entry, the scan
/// says it is partial, and the app never holds more than the limit however much Git writes. The "Git" is a script in a
/// disposable folder.
final class IgnoredListingBoundTests: XCTestCase {
    var root: URL!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("tp-listing-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }
    override func tearDown() { try? FileManager.default.removeItem(at: root) }

    private func fakeGit(_ body: String) throws -> [String] {
        let script = root.appendingPathComponent("fake-git")
        try "#!/bin/sh\n\(body)\n".write(to: script, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
        return ["/bin/sh", script.path]
    }

    func testAListingOverTheLimitIsCutAtAWholeEntryAndFlagged() throws {
        // 100,000 entries of 10 bytes with their NUL: about 1 MB, against a limit of 1,000 bytes.
        let launch = try fakeGit(#"i=0; while [ $i -lt 100000 ]; do printf 'ignored-%02d\0' $((i % 100)); i=$((i+1)); done"#)
        let lister = GitIgnoredPathLister(timeoutSeconds: 20, launch: launch, maxListingBytes: 1000)
        let listing = try lister.ignoredListing(worktreePath: root.path)
        XCTAssertTrue(listing.truncated)
        XCTAssertFalse(listing.paths.isEmpty)
        XCTAssertLessThanOrEqual(listing.paths.count, 100)
        XCTAssertTrue(listing.paths.allSatisfy { $0.count == 10 && $0.hasPrefix("ignored-") }, "no half entry: \(listing.paths.last ?? "")")
    }

    func testAListingUnderTheLimitIsWholeAndNotFlagged() throws {
        let launch = try fakeGit(#"printf 'node_modules/\0app.log\0'"#)
        let listing = try GitIgnoredPathLister(timeoutSeconds: 20, launch: launch).ignoredListing(worktreePath: root.path)
        XCTAssertEqual(listing, IgnoredListing(paths: ["node_modules/", "app.log"], truncated: false))
    }

    /// A cut listing makes the scan partial: its numbers are lower bounds, and it does not claim to be complete.
    func testACutListingMakesTheScanPartial() {
        struct Cut: IgnoredPathLister {
            func ignoredPaths(worktreePath: String) throws -> [String] { ["a.log"] }
            func ignoredListing(worktreePath: String) throws -> IgnoredListing { IgnoredListing(paths: [], truncated: true) }
        }
        let scan = FileSystemIgnoredScanner.scanSync(
            worktreePath: root.path, lister: Cut(), limits: ScanLimits(), homePath: root.path)
        XCTAssertNil(scan.unavailableReason)
        XCTAssertFalse(scan.isComplete)
        XCTAssertEqual(scan.looseFiles?.truncated, true)
    }
}
