import XCTest
@testable import TreepoolSettings

final class ShimProbeTests: XCTestCase {
    var root: URL!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("tp-shim-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws { try? FileManager.default.removeItem(at: root) }

    /// A directory holding an executable `git`, plus a `git-shim.conf` when it is a shim.
    func dir(_ name: String, shim: Bool = false, git: Bool = true) throws -> String {
        let d = root.appendingPathComponent(name)
        try FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
        if git {
            let f = d.appendingPathComponent("git")
            try Data("#!/bin/sh\n".utf8).write(to: f)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: f.path)
        }
        if shim { try Data("real_git = /usr/bin/git\n".utf8).write(to: d.appendingPathComponent("git-shim.conf")) }
        return d.path
    }

    func probe(_ dirs: [String]) -> ShimState { PathShimProbe(path: dirs.joined(separator: ":")).check() }

    func testShimFirstOnPath() throws {
        let shim = try dir("shim", shim: true), real = try dir("real")
        XCTAssertEqual(probe([shim, real]), .first(dir: shim))
    }

    func testShimBehindAnotherGit() throws {
        let shim = try dir("shim", shim: true), real = try dir("real")
        XCTAssertEqual(probe([real, shim]), .notFirst(shimDir: shim, firstGit: real + "/git"))
    }

    func testNoShimOnPath() throws {
        let real = try dir("real")
        XCTAssertEqual(probe([real]), .notFound(firstGit: real + "/git"))
        XCTAssertEqual(probe([]), .notFound(firstGit: nil))
    }

    func testADirectoryWithoutAGitFileIsSkippedAndAConfAloneIsNotAShim() throws {
        let empty = try dir("empty", git: false), confOnly = try dir("confonly", shim: true, git: false)
        let real = try dir("real")
        XCTAssertEqual(probe([empty, confOnly, real]), .notFound(firstGit: real + "/git"))
    }

    func testRelativeAndEmptyEntriesAreIgnored() throws {
        let shim = try dir("shim", shim: true)
        XCTAssertEqual(PathShimProbe(path: "::bin:./x:\(shim)").check(), .first(dir: shim))
    }
}
