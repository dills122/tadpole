import Foundation
import XCTest

/// Runs the REAL `treepoold` binary as a child process of one test, on a temp socket, a temp
/// registry and a temp HOME. Nothing is registered with launchd, nothing is written outside
/// the temp directory, and the child is terminated when the test ends.
///
/// Binary lookup: `$TREEPOOLD_BIN`, else `target/{debug,release}/treepoold` at the repository
/// root. If neither exists the harness builds the daemon once with `cargo build -p
/// treepool-daemon` (into the repository's own `target/`). If there is no `cargo` either the
/// test is skipped, with the reason, rather than passing without having run anything.
final class RealDaemon: @unchecked Sendable {
    let dir: String
    let socket: String
    let db: String
    let home: String
    private var process: Process?

    static var repoRoot: URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        return url
    }

    static func locateBinary() throws -> String {
        let fm = FileManager.default
        if let env = ProcessInfo.processInfo.environment["TREEPOOLD_BIN"], fm.isExecutableFile(atPath: env) { return env }
        let candidates = ["debug", "release"].map { repoRoot.appendingPathComponent("target/\($0)/treepoold").path }
        if let found = candidates.first(where: fm.isExecutableFile(atPath:)) { return found }
        guard let cargo = which("cargo") else {
            throw XCTSkip("no treepoold binary and no cargo: set TREEPOOLD_BIN or run `cargo build -p treepool-daemon`")
        }
        let build = Process()
        build.executableURL = URL(fileURLWithPath: cargo)
        build.arguments = ["build", "-p", "treepool-daemon"]
        build.currentDirectoryURL = repoRoot
        try build.run()
        build.waitUntilExit()
        guard build.terminationStatus == 0, fm.isExecutableFile(atPath: candidates[0]) else {
            throw NSError(domain: "RealDaemon", code: 1, userInfo: [NSLocalizedDescriptionKey: "cargo build -p treepool-daemon failed"])
        }
        return candidates[0]
    }

    static func which(_ tool: String) -> String? {
        let path = ProcessInfo.processInfo.environment["PATH"] ?? "/usr/bin:/bin"
        return path.split(separator: ":").map { "\($0)/\(tool)" }.first(where: FileManager.default.isExecutableFile(atPath:))
    }

    init() throws {
        var template = Array((NSTemporaryDirectory() + "tp-real-XXXXXX").utf8CString)
        guard mkdtemp(&template) != nil else { throw POSIXError(.EIO) }
        dir = String(decoding: template.prefix(while: { $0 != 0 }).map { UInt8(bitPattern: $0) }, as: UTF8.self)
        socket = dir + "/s.sock"
        db = dir + "/registry.db"
        home = dir + "/home"
        try FileManager.default.createDirectory(atPath: home, withIntermediateDirectories: true)
    }

    func start() throws {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: try Self.locateBinary())
        p.arguments = ["--socket", socket, "--db", db]
        var env = ProcessInfo.processInfo.environment
        env["HOME"] = home
        env["GIT_CONFIG_GLOBAL"] = "/dev/null"
        env["GIT_CONFIG_NOSYSTEM"] = "1"
        p.environment = env
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        try p.run()
        process = p
        let deadline = Date().addingTimeInterval(10)
        while !FileManager.default.fileExists(atPath: socket) {
            if !p.isRunning { throw NSError(domain: "RealDaemon", code: 2, userInfo: [NSLocalizedDescriptionKey: "treepoold exited early"]) }
            if Date() > deadline { throw NSError(domain: "RealDaemon", code: 3, userInfo: [NSLocalizedDescriptionKey: "no socket after 10 s"]) }
            Thread.sleep(forTimeInterval: 0.02)
        }
    }

    /// Stops the child and removes the temp directory. Safe to call twice.
    func stop() {
        if let p = process, p.isRunning { p.terminate(); p.waitUntilExit() }
        process = nil
        try? FileManager.default.removeItem(atPath: dir)
    }

    /// A small repository with one commit, inside the temp directory. Git runs with no
    /// global or system configuration.
    func makeRepository(named name: String = "app2-fixture") throws -> String {
        let path = dir + "/" + name
        try FileManager.default.createDirectory(atPath: path, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(atPath: path + "/src", withIntermediateDirectories: true)
        for i in 0..<5 { try "file \(i)\n".write(toFile: "\(path)/src/f\(i).txt", atomically: true, encoding: .utf8) }
        try git(path, "init", "-q", "-b", "main")
        try git(path, "add", ".")
        try git(path, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "-m", "init")
        // Resolve /var -> /private/var the way the daemon reports it.
        return URL(fileURLWithPath: path).resolvingSymlinksInPath().path
    }

    @discardableResult
    func git(_ cwd: String, _ args: String...) throws -> Int32 {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        p.arguments = ["git"] + args
        p.currentDirectoryURL = URL(fileURLWithPath: cwd)
        var env = ProcessInfo.processInfo.environment
        env["HOME"] = home
        env["GIT_CONFIG_GLOBAL"] = "/dev/null"
        env["GIT_CONFIG_NOSYSTEM"] = "1"
        p.environment = env
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        try p.run()
        p.waitUntilExit()
        guard p.terminationStatus == 0 else {
            throw NSError(domain: "RealDaemon", code: Int(p.terminationStatus), userInfo: [NSLocalizedDescriptionKey: "git \(args.joined(separator: " ")) failed"])
        }
        return p.terminationStatus
    }
}
