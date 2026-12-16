import Foundation
import XCTest
import TadpoleCore
@testable import TadpoleSetup

/// The real runner against a FAKE `tadpole` (a shell script in a disposable folder) and a scratch HOME. No test
/// starts the real tadpole program and none reads or writes the real home folder (review checklist 3.5).
final class SetupRunnerTests: XCTestCase {
    var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("tadpole-setup-tests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws { try? FileManager.default.removeItem(at: dir) }

    /// A script that prints what it was given, so the test can see exactly what the runner did.
    func fakeProgram(body: String) throws -> URL {
        let url = dir.appendingPathComponent("tadpole")
        try "#!/bin/sh\n\(body)\n".write(to: url, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
        return url
    }

    func testPassesTheArgumentsAndReturnsTheAnswer() async throws {
        let program = try fakeProgram(body: #"printf '%s|' "$@"; echo; echo "oops" 1>&2; exit 4"#)
        let runner = ProcessSetupRunner(program: program, home: dir.path, workingDirectory: dir)
        let out = try await runner.run(arguments: ["--json", "setup", "--dry-run"])
        XCTAssertEqual(out.exitCode, 4)
        XCTAssertEqual(out.stdout.trimmingCharacters(in: .whitespacesAndNewlines), "--json|setup|--dry-run|")
        XCTAssertEqual(out.stderr.trimmingCharacters(in: .whitespacesAndNewlines), "oops")
    }

    func testRunsWithTheGivenHomeAndAFolderThatIsNotARepository() async throws {
        let program = try fakeProgram(body: #"echo "$HOME"; pwd"#)
        let runner = ProcessSetupRunner(program: program, home: dir.path, workingDirectory: dir)
        let out = try await runner.run(arguments: [])
        let lines = out.stdout.split(separator: "\n").map(String.init)
        XCTAssertEqual(lines.first, dir.path)
        XCTAssertEqual(URL(fileURLWithPath: lines.last ?? "").resolvingSymlinksInPath().path, dir.resolvingSymlinksInPath().path,
                       "the program starts in the folder given, so setup never meets a repository the app happened to start in")
    }

    func testShellRedirectsSurviveDiscoveryReviewAndApplyWithoutInheritingOtherSettings() async throws {
        let program = try fakeProgram(body: #"printf '%s|' "$HOME" "$PATH" "$SHELL" "$ZDOTDIR" "$XDG_CONFIG_HOME" "$UNRELATED""#)
        let runner = ProcessSetupRunner(
            program: program, home: dir.path, workingDirectory: dir, runner: ProgramRunner(),
            inherited: ["HOME": "/other", "PATH": "/other/bin", "SHELL": "/bin/fish",
                        "ZDOTDIR": "custom zsh", "XDG_CONFIG_HOME": "custom fish", "UNRELATED": "omit"])
        for arguments in [
            ["--json", "setup", "--dry-run"],
            ["setup", "--shells", "all", "--json", "--shell-plan", "--dry-run"],
            ["launchers", "setup", "cursor", "--shell", "zsh", "--json", "--shell-plan", "--dry-run"],
            ["launchers", "setup", "cursor", "--shell", "zsh", "--json", "--apply-shell-plan", "token"],
        ] {
            let output = try await runner.run(arguments: arguments)
            XCTAssertEqual(output.stdout, "\(dir.path)|/usr/bin:/bin:/usr/sbin:/sbin|/bin/fish|custom zsh|custom fish||")
        }
    }

    func testAMissingProgramIsAnErrorNotACrash() async {
        let runner = ProcessSetupRunner(program: dir.appendingPathComponent("nope"), home: dir.path, workingDirectory: dir)
        do { _ = try await runner.run(arguments: []); XCTFail("should throw") } catch {
            XCTAssertEqual(error as? SetupRunError, .programMissing)
        }
    }

    func testAProgramThatCannotStartIsAnError() async throws {
        let url = dir.appendingPathComponent("tadpole")
        try "not executable".write(to: url, atomically: true, encoding: .utf8)
        let runner = ProcessSetupRunner(program: url, home: dir.path, workingDirectory: dir)
        do { _ = try await runner.run(arguments: []); XCTFail("should throw") } catch {
            XCTAssertEqual(error as? SetupRunError, .programMissing, "a file that is not a program counts as missing")
        }
    }

    // MARK: finding the program

    func testTheBundledProgramIsPreferred() throws {
        let bundle = dir.appendingPathComponent("Tadpole.app")
        let helpers = bundle.appendingPathComponent("Contents/Helpers")
        try FileManager.default.createDirectory(at: helpers, withIntermediateDirectories: true)
        let bundled = helpers.appendingPathComponent("tadpole")
        try "x".write(to: bundled, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: bundled.path)
        let installed = dir.appendingPathComponent(".tadpole/bin/tadpole")
        try FileManager.default.createDirectory(at: installed.deletingLastPathComponent(), withIntermediateDirectories: true)
        try "x".write(to: installed, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: installed.path)
        XCTAssertEqual(SetupProgramLocator.locate(bundleURL: bundle, home: dir.path), bundled)
    }

    func testTheInstalledProgramIsTheFallbackAndNothingIsTheLastAnswer() throws {
        let installed = dir.appendingPathComponent(".tadpole/bin/tadpole")
        XCTAssertNil(SetupProgramLocator.locate(bundleURL: dir.appendingPathComponent("Tadpole.app"), home: dir.path))
        try FileManager.default.createDirectory(at: installed.deletingLastPathComponent(), withIntermediateDirectories: true)
        try "x".write(to: installed, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: installed.path)
        XCTAssertEqual(SetupProgramLocator.locate(bundleURL: dir.appendingPathComponent("Tadpole.app"), home: dir.path), installed)
    }
}

final class SetupNeedTests: XCTestCase {
    func testNoRecordMeansFirstTime() {
        XCTAssertEqual(SetupNeed.decide(record: .missing, bundleVersion: "0.1.0", hasBundledProgram: true), .firstTime)
    }

    func testAnOlderRecordMeansFinishUpdating() {
        XCTAssertEqual(SetupNeed.decide(record: .version("0.1.0-alpha.1"), bundleVersion: "0.1.0-alpha.2", hasBundledProgram: true), .finishUpdating)
        XCTAssertEqual(SetupNeed.decide(record: .version("0.9.0"), bundleVersion: "0.10.0", hasBundledProgram: true), .finishUpdating)
    }

    func testASameOrNewerRecordNeedsNothing() {
        XCTAssertEqual(SetupNeed.decide(record: .version("0.1.0"), bundleVersion: "0.1.0", hasBundledProgram: true), .notNeeded)
        XCTAssertEqual(SetupNeed.decide(record: .version("0.2.0"), bundleVersion: "0.1.0", hasBundledProgram: true), .notNeeded)
    }

    func testARehearsalBuildSortsBeforeItsRelease() {
        // A rehearsal tag is the release tag plus -rc<N> (docs/release.md); the app must offer Finish Updating
        // from a rehearsal install to the release it rehearses (#866).
        func compare(_ a: String, _ b: String) -> ComparisonResult { SemanticVersion.compare(a, b) }
        XCTAssertEqual(compare("0.1.0-alpha.4-rc1", "0.1.0-alpha.4"), .orderedAscending)
        XCTAssertEqual(compare("0.1.0-alpha.4-rc1", "0.1.0-alpha.4-rc2"), .orderedAscending)
        XCTAssertEqual(compare("0.1.0-alpha.4-rc2", "0.1.0-alpha.4"), .orderedAscending)
        XCTAssertEqual(compare("0.1.0-alpha.4-rc2", "0.1.0-alpha.4-rc10"), .orderedAscending, "rc numbers compare as numbers")
        XCTAssertEqual(compare("0.1.0-alpha.4", "0.1.0-alpha.5"), .orderedAscending)
        XCTAssertEqual(compare("0.1.0-alpha.4-rc1", "0.1.0-alpha.5-rc1"), .orderedAscending)
        XCTAssertEqual(compare("0.1.0-alpha.3", "0.1.0-alpha.4-rc1"), .orderedAscending)
        XCTAssertEqual(compare("0.1.0-alpha.4-rc1", "0.1.0-alpha.4-rc1"), .orderedSame)
        XCTAssertEqual(compare("0.1.0-alpha.4", "0.1.0-alpha.4"), .orderedSame)
        // A plain `-rc<N>` after the release numbers is a rehearsal too (scripts/appcast-ci.sh stops at -rc<number>).
        XCTAssertEqual(compare("0.1.0-rc1", "0.1.0"), .orderedAscending)
        XCTAssertEqual(compare("0.1.0-rc2", "0.1.0-rc10"), .orderedAscending, "rc numbers compare as numbers")
        // The existing SemVer cases (#757 D16) keep their answers.
        XCTAssertEqual(compare("0.1.0", "0.1.0-alpha.2"), .orderedDescending)
        XCTAssertEqual(compare("0.1.0-alpha.2", "0.1.0"), .orderedAscending)
        XCTAssertEqual(compare("0.1.0-alpha.2", "0.1.0-alpha.10"), .orderedAscending)
        XCTAssertEqual(compare("0.1.0+7", "0.1.0+9"), .orderedSame)
        let installed = SetupNeed.decide(record: .version("0.1.0-alpha.4"), bundleVersion: "0.1.0-alpha.4-rc1", hasBundledProgram: true)
        XCTAssertEqual(installed, .notNeeded, "a rehearsal is not an update to its release")
        let rehearsal = SetupNeed.decide(record: .version("0.1.0-alpha.4-rc1"), bundleVersion: "0.1.0-alpha.4", hasBundledProgram: true)
        XCTAssertEqual(rehearsal, .finishUpdating, "the release finishes its rehearsal")
    }

    func testWithoutABundledProgramTheScreenIsNeverOffered() {
        // A build run from the command line (no .app) must not pop a setup screen on its developer.
        XCTAssertEqual(SetupNeed.decide(record: .missing, bundleVersion: "0.1.0", hasBundledProgram: false), .notNeeded)
    }

    func testAnUnreadableRecordIsOfferedSoTheScreenCanSayWhy() {
        XCTAssertEqual(SetupNeed.decide(record: .unreadable, bundleVersion: "0.1.0", hasBundledProgram: true), .firstTime)
    }

    func testUnknownBundleVersionWithARecordNeedsNothing() {
        XCTAssertEqual(SetupNeed.decide(record: .version("0.1.0"), bundleVersion: nil, hasBundledProgram: true), .notNeeded)
    }

    func testReadingTheRecordFromAScratchHome() throws {
        let home = FileManager.default.temporaryDirectory.appendingPathComponent("tadpole-need-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: home) }
        XCTAssertEqual(InstallRecord.read(home: home.path), .missing)
        let folder = home.appendingPathComponent(".tadpole")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try #"{"schema":1,"version":"0.1.0"}"#.write(to: folder.appendingPathComponent("install.json"), atomically: true, encoding: .utf8)
        XCTAssertEqual(InstallRecord.read(home: home.path), .version("0.1.0"))
        try "garbage".write(to: folder.appendingPathComponent("install.json"), atomically: true, encoding: .utf8)
        XCTAssertEqual(InstallRecord.read(home: home.path), .unreadable)
    }
}
