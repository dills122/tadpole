import CryptoKit
import Foundation
import Security
import XCTest
@testable import TadpoleSettings

/// The finish run's contract, its argument lists, the process runner and the bundle checks (#909). Every program here is
/// a script in a disposable folder; no real bundle, home or install is touched.
final class UpdateFinishRunTests: XCTestCase {
    var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("tp-finish-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws { try FileManager.default.removeItem(at: dir) }

    // MARK: The contract (finish-updating.md section 13)

    func testTheEventsAreReadAsTheContractWritesThem() {
        XCTAssertEqual(FinishEvent.parse(#"{"event":"plan","of":6,"ids":["manifest","upgrade-prep"]}"#), .plan(of: 6))
        XCTAssertEqual(
            FinishEvent.parse(#"{"event":"step","n":2,"of":6,"id":"upgrade-prep","state":"started"}"#),
            .step(n: 2, of: 6, id: "upgrade-prep", state: "started"))
        XCTAssertEqual(
            FinishEvent.parse(#"{"event":"waiting","id":"upgrade-prep","for":"service_stop"}"#), .waiting("service_stop"))
        XCTAssertNil(FinishEvent.parse(#"{"event":"something new","x":1}"#), "an unknown event is ignored")
        XCTAssertNil(FinishEvent.parse("warning: not JSON"))
        XCTAssertNil(FinishEvent.parse(#"{"event":"step","n":2}"#), "a step without its fields is ignored")
    }

    /// The shapes the CLI prints (crates/cli/src/setup/tests/finish.rs), with extra keys a reader must ignore.
    func testTheFinalReportAndTheUpdateObjectDecode() throws {
        let stdout = """
            {"dry_run": false, "outcome": "stopped", "changed": true, "steps": [
              {"n": 1, "id": "preflight", "status": "ok", "detail": "macOS 15"},
              {"n": 9, "id": "upgrade-verify", "status": "failed", "detail": "The new service does not answer.",
               "fix": "Run `tadpole setup --rollback` to put version 1.2.3 back."}],
             "update": {"pending": true, "from": "1.2.3", "to": "1.3.0", "direction": "upgrade", "interrupted": false,
                        "held": false},
             "finish": {"result": "failed_after_replace", "needs_attention_kind": null, "retry_reason": null,
                        "service_restarted": false, "reason": "The new service does not answer.", "from": "1.2.3",
                        "to": "1.3.0", "something_new": 1},
             "doctor": {"exit_code": 0, "text": "ok"}}

            """
        let doc = try XCTUnwrap(SetupReplyDocument.parse(stdout))
        XCTAssertEqual(doc.outcome, "stopped")
        XCTAssertEqual(
            doc.update,
            UpdateCheck(pending: true, from: "1.2.3", to: "1.3.0", direction: "upgrade", interrupted: false, held: false))
        XCTAssertEqual(
            doc.finish,
            FinishResult(result: .failedAfterReplace, reason: "The new service does not answer.", from: "1.2.3", to: "1.3.0"))
        XCTAssertEqual(
            doc.firstProblem,
            "The new service does not answer. Run `tadpole setup --rollback` to put version 1.2.3 back.")
        // No record yet: `from` and `direction` are null.
        let fresh = try XCTUnwrap(SetupReplyDocument.parse(
            #"{"update":{"pending":false,"from":null,"to":"1.3.0","direction":null,"interrupted":false,"held":false}}"#))
        XCTAssertEqual(fresh.update?.from, nil)
        XCTAssertNil(SetupReplyDocument.parse(""))
        XCTAssertNil(SetupReplyDocument.parse("not json"))
    }

    /// One place for the argument lists, equal to finish-updating.md sections 13.2 and 13.6.
    func testTheArgumentListsAreTheContractsExactly() {
        XCTAssertEqual(FinishCommand.look(app: "/A.app"), ["--json", "setup", "--dry-run", "--app", "/A.app"])
        XCTAssertEqual(
            FinishCommand.finish(app: "/A.app"),
            ["--json", "setup", "--yes", "--keep-app", "--upgrade-only", "--events", "--app", "/A.app"])
        XCTAssertEqual(
            FinishCommand.finish(app: "/A.app", releaseHold: true, git: "/usr/bin/git"),
            ["--json", "setup", "--yes", "--keep-app", "--upgrade-only", "--events", "--app", "/A.app", "--release-hold",
             "--git", "/usr/bin/git"])
        XCTAssertEqual(FinishCommand.goBack, ["--json", "setup", "--rollback", "--keep-app", "--yes"])
        XCTAssertEqual(FinishCommand.retireOldCopy, ["--json", "setup", "--retire-rollback", "--yes"])
        XCTAssertEqual(FinishCommand.replace(app: "/A.app"), ["--json", "setup", "--yes", "--keep-app", "--events", "--app", "/A.app"])
        for args in [FinishCommand.finish(app: "/A.app"), FinishCommand.goBack, FinishCommand.replace(app: "/A.app")] {
            XCTAssertFalse(args.contains("--add-path-line") || args.contains("--login-service") || args.contains("--login-app"))
        }
    }

    // MARK: The process runner

    /// A fake bundle whose helper prints what it was given: arguments, folder, environment.
    private func fakeBundle(body: String) throws -> URL {
        let bundle = dir.appendingPathComponent("Fake.app")
        let helpers = bundle.appendingPathComponent("Contents/Helpers")
        try FileManager.default.createDirectory(at: helpers, withIntermediateDirectories: true)
        let tool = helpers.appendingPathComponent("tadpole")
        try "#!/bin/bash\n\(body)\n".write(to: tool, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: tool.path)
        return bundle
    }

    func testTheRunnerStartsTheBundlesHelperInAnEmptyFolderWithAFixedEnvironmentAndStreamsItsEvents() async throws {
        let bundle = try fakeBundle(body: #"""
            for a in "$@"; do echo "arg=$a"; done
            echo "pwd=$PWD"
            echo "files=$(ls -A | wc -l | tr -d ' ')"
            echo "env=$(env | cut -d= -f1 | grep -v -e '^PWD$' -e '^SHLVL$' -e '^_$' -e '^OLDPWD$' | sort | tr '\n' ',')"
            echo '{"event":"plan","of":2}' 1>&2
            printf '{"event":"step","n":1,"of":2,"id":"binaries","state":"started"}' 1>&2
            """#)
        let temp = dir.appendingPathComponent("tmp")
        try FileManager.default.createDirectory(at: temp, withIntermediateDirectories: true)
        let runner = ProcessFinishRunner(
            bundle: bundle, home: "/Users/nobody-test", temporaryRoot: temp, inherited: ["SHELL": "/bin/zsh", "SECRET": "x"])
        let lines = Lines()
        let out = try await runner.run(arguments: ["--json", "setup", "a b"], onStderrLine: { lines.add($0) })
        XCTAssertEqual(out.exitCode, 0)
        let printed = out.stdout.split(separator: "\n").map(String.init)
        XCTAssertEqual(Array(printed.prefix(3)), ["arg=--json", "arg=setup", "arg=a b"], "an argument list, no shell")
        let pwd = try XCTUnwrap(printed.first { $0.hasPrefix("pwd=") })
        XCTAssertTrue(pwd.contains("/tmp/tadpole-finish-"), pwd)
        XCTAssertTrue(printed.contains("files=0"), "the folder is empty: \(printed)")
        XCTAssertTrue(printed.contains("env=HOME,PATH,SHELL,"), "only the fixed environment: \(printed)")
        XCTAssertEqual(lines.all, [#"{"event":"plan","of":2}"#, #"{"event":"step","n":1,"of":2,"id":"binaries","state":"started"}"#])
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: temp.path), [], "the folder is removed afterwards")
    }

    func testAMissingHelperIsReportedNotRun() async {
        let runner = ProcessFinishRunner(bundle: dir.appendingPathComponent("None.app"), home: "/Users/nobody-test")
        do {
            _ = try await runner.run(arguments: [], onStderrLine: { _ in })
            XCTFail("should throw")
        } catch {
            XCTAssertEqual(error as? FinishRunError, .programMissing)
        }
    }

    final class Lines: @unchecked Sendable {
        private let lock = NSLock()
        private var lines: [String] = []  // Protected by `lock`.
        func add(_ line: String) { lock.withLock { lines.append(line) } }
        var all: [String] { lock.withLock { lines } }
    }

    // MARK: The bundle check

    func testTheRequirementParsesAndNamesTheTeamAndDeveloperID() {
        let text = SecurityBundleVerifier.requirementText(teamID: "ABCDE12345", identifier: "io.example.app")
        var req: SecRequirement?
        XCTAssertEqual(SecRequirementCreateWithString(text as CFString, [], &req), errSecSuccess, text)
        XCTAssertTrue(text.hasPrefix("anchor apple generic"))
        XCTAssertTrue(text.contains("certificate leaf[subject.OU] = \"ABCDE12345\""))
        XCTAssertTrue(text.contains("1.2.840.113635.100.6.1.13"), "the Developer ID leaf")
        XCTAssertTrue(text.contains("identifier \"io.example.app\""))
        XCTAssertFalse(SecurityBundleVerifier.requirementText(teamID: "ABCDE12345", identifier: nil).contains("identifier"))
    }

    func testOnlyAWellFormedTeamIDGoesIntoARequirement() {
        XCTAssertTrue(SecurityBundleVerifier.isTeamID("ABCDE12345"))
        for bad in ["", "abcde12345", "ABCDE1234", "ABCDE123456", "ABCDE\" or", "ÄBCDE12345"] {
            XCTAssertFalse(SecurityBundleVerifier.isTeamID(bad), bad)
        }
    }

    func testABuildWithNoTeamIsADeveloperBuildAndNothingIsChecked() throws {
        let verifier = SecurityBundleVerifier(runningTeamID: { nil }, runningBundleID: { "io.example.app" })
        XCTAssertEqual(verifier.check(bundle: dir.appendingPathComponent("Anything.app")), .unsignedBuild)
    }

    func testAnUnsignedBundleDoesNotCheckOut() throws {
        let bundle = try fakeBundle(body: "exit 0")
        let verifier = SecurityBundleVerifier(runningTeamID: { "ABCDE12345" }, runningBundleID: { "io.example.app" })
        guard case .failed = verifier.check(bundle: bundle) else {
            return XCTFail("an unsigned bundle must not pass")
        }
        let odd = SecurityBundleVerifier(runningTeamID: { "not a team" }, runningBundleID: { nil })
        XCTAssertEqual(odd.check(bundle: bundle), .failed(detail: "the running app's team identifier is not well formed"))
    }

    func testTheHelpersAreHashedWithSHA256() throws {
        let folder = dir.appendingPathComponent("Helpers")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for name in SecurityBundleVerifier.helperNames { try Data("abc".utf8).write(to: folder.appendingPathComponent(name)) }
        let hashes = try XCTUnwrap(SecurityBundleVerifier.hashes(helpersIn: folder))
        XCTAssertEqual(hashes["tadpoled"], "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        XCTAssertEqual(Set(hashes.keys), Set(SecurityBundleVerifier.helperNames))
        try FileManager.default.removeItem(at: folder.appendingPathComponent("tadpole"))
        XCTAssertNil(SecurityBundleVerifier.hashes(helpersIn: folder))
    }

    // MARK: The after-check

    func testTheAfterCheckComparesTheInstalledProgramsAndTheRecordWithTheCheckedHelpers() throws {
        let home = dir.appendingPathComponent("home").path
        let helpers = try FinishFixture.install(home: home, version: "new")
        XCTAssertNil(InstalledProgramsCheck.mismatch(home: home, helpers: helpers))
        // A program on disk that is not the checked one.
        try Data("other".utf8).write(to: URL(fileURLWithPath: home + "/.tadpole/bin/tadpoled"))
        XCTAssertEqual(
            InstalledProgramsCheck.mismatch(home: home, helpers: helpers), "~/.tadpole/bin/tadpoled is not this app's tadpoled")
        // The record names other bytes.
        _ = try FinishFixture.install(home: home, version: "new", recordVersion: "old")
        XCTAssertEqual(
            InstalledProgramsCheck.mismatch(home: home, helpers: helpers),
            "install.json does not record this app's tadpole for ~/.tadpole/bin/tadpole")
        try FileManager.default.removeItem(atPath: home + "/.tadpole/install.json")
        XCTAssertEqual(InstalledProgramsCheck.mismatch(home: home, helpers: helpers), "install.json cannot be read")
    }

    // MARK: Git choices

    func testTheGitChoicesAreRealGitsAndNeverAShim() throws {
        let a = dir.appendingPathComponent("a/git"), b = dir.appendingPathComponent("b/git"), c = dir.appendingPathComponent("c/git")
        for url in [a, b] {
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try "#!/bin/sh\n".write(to: url, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
        }
        try "real_git = /usr/bin/git\n".write(to: b.deletingLastPathComponent().appendingPathComponent("git-shim.conf"),
                                             atomically: true, encoding: .utf8)
        XCTAssertEqual(GitChoices.found(fileManager: .default, places: [a.path, b.path, c.path]), [a.path])
    }

    func testThePinnedGitIsReadFromTheShimConfig() throws {
        let home = dir.appendingPathComponent("home")
        let shimbin = home.appendingPathComponent(".tadpole/shimbin")
        try FileManager.default.createDirectory(at: shimbin, withIntermediateDirectories: true)
        try "# Tadpole\nreal_git = /opt/old/git\n".write(to: shimbin.appendingPathComponent("git-shim.conf"), atomically: true, encoding: .utf8)
        XCTAssertEqual(GitChoices.pinned(home: home.path), "/opt/old/git")
        XCTAssertNil(GitChoices.pinned(home: dir.appendingPathComponent("nobody").path))
    }
}

/// A disposable `~/.tadpole` whose programs and record are given bytes, and the helper checksums that match them.
enum FinishFixture {
    static func digest(_ text: String) -> String { SHA256.hash(data: Data(text.utf8)).map { String(format: "%02x", $0) }.joined() }

    /// Writes `bin/tadpole`, `bin/tadpoled`, `shimbin/git` with `version`'s bytes, and an `install.json` recording
    /// `recordVersion`'s. Returns the checksums of `version`'s helpers, by helper name.
    @discardableResult
    static func install(home: String, version: String, recordVersion: String? = nil) throws -> [String: String] {
        let base = URL(fileURLWithPath: home).appendingPathComponent(".tadpole")
        var files: [[String: String]] = []
        var helpers: [String: String] = [:]
        for (name, rel) in InstalledProgramsCheck.places.sorted(by: { $0.key < $1.key }) {
            let url = base.appendingPathComponent(rel)
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data("\(name) \(version)".utf8).write(to: url)
            helpers[name] = digest("\(name) \(version)")
            files.append(["path": url.path, "sha256": digest("\(name) \(recordVersion ?? version)")])
        }
        let record = try JSONSerialization.data(withJSONObject: ["schema": 1, "version": version, "files": files])
        try record.write(to: base.appendingPathComponent("install.json"))
        return helpers
    }
}
