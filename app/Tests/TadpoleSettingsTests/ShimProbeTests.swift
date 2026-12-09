import XCTest
@testable import TadpoleSettings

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

    /// Always against a home inside the temp root: never the real one.
    func probe(_ dirs: [String]) -> ShimState {
        PathShimProbe(path: dirs.joined(separator: ":"), home: root.appendingPathComponent("home").path).check()
    }

    /// Installs a shim the way `tadpole shim install` lays it out, under the fixture home.
    @discardableResult
    func install(realGit: String? = nil, conf: String? = nil) throws -> String {
        let shimbin = root.appendingPathComponent("home/.tadpole/shimbin")
        try FileManager.default.createDirectory(at: shimbin, withIntermediateDirectories: true)
        let shim = shimbin.appendingPathComponent("git")
        try Data("shim-bytes".utf8).write(to: shim)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: shim.path)
        let real = try realGit ?? dir("realgit-home") + "/git"
        try Data((conf ?? "real_git = \(real)\n").utf8).write(to: shimbin.appendingPathComponent("git-shim.conf"))
        return shimbin.path
    }

    // An app started by launchd has a minimal PATH that never lists the shim directory.
    let minimalPath = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]

    func testAnInstalledShimIsInstalledEvenWhenThisPathDoesNotListIt() throws {
        let shimbin = try install()
        XCTAssertEqual(probe(minimalPath), .installed(dir: shimbin))
        XCTAssertEqual(probe([]), .installed(dir: shimbin))
    }

    func testTheShimFirstOnPathIsStillFirstAndABehindShimIsStillNotFirst() throws {
        try install()
        let shim = try dir("shim", shim: true), real = try dir("real")
        XCTAssertEqual(probe([shim, real]), .first(dir: shim))
        XCTAssertEqual(probe([real, shim]), .notFirst(shimDir: shim, firstGit: real + "/git"))
    }

    func testAnInstallThatCannotWorkIsNotInstalled() throws {
        let real = try dir("real")
        // The config points at a Git that does not exist.
        try install(realGit: root.path + "/nowhere/git")
        XCTAssertEqual(probe([real]), .notFound(firstGit: real + "/git"))
        // A relative real_git.
        try install(conf: "real_git = git\n")
        XCTAssertEqual(probe([real]), .notFound(firstGit: real + "/git"))
        // No real_git at all.
        try install(conf: "# nothing\n")
        XCTAssertEqual(probe([real]), .notFound(firstGit: real + "/git"))
        // The "real git" is the shim itself.
        let shimbin = try install()
        try install(realGit: shimbin + "/git")
        XCTAssertEqual(probe([real]), .notFound(firstGit: real + "/git"))
    }

    func testARealGitThatIsAnotherCopyOfTheShimIsNotInstalled() throws {
        let other = try dir("copy")
        try Data("shim-bytes".utf8).write(to: URL(fileURLWithPath: other + "/git"))
        try install(realGit: other + "/git")
        XCTAssertEqual(probe([]), .notFound(firstGit: nil))
    }

    func testNoShimInstalledAnywhereIsNotFound() throws {
        XCTAssertEqual(probe([]), .notFound(firstGit: nil))
    }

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
        XCTAssertEqual(PathShimProbe(path: "::bin:./x:\(shim)", home: root.path).check(), .first(dir: shim))
    }
}
