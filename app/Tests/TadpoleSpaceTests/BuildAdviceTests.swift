import XCTest
import TadpoleClient
@testable import TadpoleSpace

/// BO-6 (docs/design/build-output-adapters.md 6.3). Pure tests: the exact sentences, each only
/// when its condition holds, and the Cargo config read that feeds the warning.
final class BuildAdviceTests: XCTestCase {
    // MARK: The two Cargo keys

    func testParsesTheTwoKeysFromTheBuildTable() {
        let keys = CargoConfigParser.parse("""
            # a comment
            [net]
            offline = true

            [build]
            jobs = 4
            target-dir = "/shared/target"   # trailing comment
            build-dir = '/shared/build'

            [target.aarch64-apple-darwin]
            target-dir = "not-this-one"
            """)
        XCTAssertEqual(keys, CargoBuildKeys(targetDir: "/shared/target", buildDir: "/shared/build"))
    }

    func testParsesDottedKeysAtTheTopAndSpacesInTheHeader() {
        XCTAssertEqual(CargoConfigParser.parse("build.target-dir = \"/t\"\n"), CargoBuildKeys(targetDir: "/t", buildDir: nil))
        XCTAssertEqual(CargoConfigParser.parse("[ build ]\nbuild-dir=\"b\"\n"), CargoBuildKeys(targetDir: nil, buildDir: "b"))
    }

    func testOtherTablesAndKeysAreNotRead() {
        XCTAssertEqual(CargoConfigParser.parse("[alias]\ntarget-dir = \"x\"\n[build]\nrustflags = [\"-C\"]\n"), CargoBuildKeys())
        XCTAssertEqual(CargoConfigParser.parse("[build]\nmy-target-dir = \"x\"\n"), CargoBuildKeys())
    }

    func testInvalidOrUnsupportedTextGivesNoKeysAndNeverFails() {
        for text in ["", "[[[\n= =\n", "[build]\ntarget-dir = \"unterminated\n", "[build]\ntarget-dir = 5\n",
                     "[build]\ntarget-dir = \"\"\"multi\nline\"\"\"\n", "[build]\ntarget-dir = \"\"\n",
                     "\u{0}\u{1}\u{2}"] {
            XCTAssertEqual(CargoConfigParser.parse(text), CargoBuildKeys(), text)
        }
    }

    func testEscapedQuoteAndBackslashInABasicString() {
        XCTAssertEqual(CargoConfigParser.parse("[build]\ntarget-dir = \"/a\\\\b\"\n").targetDir, "/a\\b")
    }

    // MARK: Is the effective directory shared?

    let wt = "/work/repo-a"

    func file(_ base: String, target: String? = nil, build: String? = nil) -> CargoConfigFile {
        CargoConfigFile(baseDir: base, keys: CargoBuildKeys(targetDir: target, buildDir: build))
    }

    func testNoConfigMeansNothingIsShared() {
        XCTAssertFalse(CargoTargetSharing.isShared(worktreePath: wt, configs: []))
        XCTAssertFalse(CargoTargetSharing.isShared(worktreePath: wt, configs: [file(wt)]))
    }

    func testAnAbsolutePathOutsideTheWorktreeIsShared() {
        XCTAssertTrue(CargoTargetSharing.isShared(worktreePath: wt, configs: [file("/home/u", target: "/cache/target")]))
        XCTAssertTrue(CargoTargetSharing.isShared(worktreePath: wt, configs: [file(wt, build: "/cache/build")]))
    }

    func testARelativePathIsResolvedFromTheConfigsOwnFolder() {
        // In the worktree's own config, "target" is inside the worktree: private.
        XCTAssertFalse(CargoTargetSharing.isShared(worktreePath: wt, configs: [file(wt, target: "target")]))
        XCTAssertFalse(CargoTargetSharing.isShared(worktreePath: wt, configs: [file(wt, target: "out/./deep/..")]))
        // "../shared" from the worktree's config leaves it.
        XCTAssertTrue(CargoTargetSharing.isShared(worktreePath: wt, configs: [file(wt, target: "../shared")]))
        // The same word in a config above the worktrees is one folder for all of them.
        XCTAssertTrue(CargoTargetSharing.isShared(worktreePath: wt, configs: [file("/home/u", target: "target")]))
        XCTAssertTrue(CargoTargetSharing.isShared(worktreePath: wt, configs: [file("/work", target: "target")]))
    }

    func testAnAbsolutePathInsideTheWorktreeIsPrivateAndAPrefixLookalikeIsNot() {
        XCTAssertFalse(CargoTargetSharing.isShared(worktreePath: wt, configs: [file("/x", target: "/work/repo-a/target")]))
        XCTAssertTrue(CargoTargetSharing.isShared(worktreePath: wt, configs: [file("/x", target: "/work/repo-a-target")]))
    }

    func testTheNearestConfigDecidesEachKey() {
        // Worktree config overrides the user's shared directory with its own.
        XCTAssertFalse(CargoTargetSharing.isShared(
            worktreePath: wt, configs: [file(wt, target: "target"), file("/home/u", target: "/cache/target")]))
        // The worktree sets only target-dir, so the user's build-dir still applies.
        XCTAssertTrue(CargoTargetSharing.isShared(
            worktreePath: wt, configs: [file(wt, target: "target"), file("/home/u", build: "/cache/build")]))
    }

    func testBuildDirTemplatesThatNameTheWorkspaceArePerWorktree() {
        XCTAssertFalse(CargoTargetSharing.isShared(worktreePath: wt, configs: [file("/home/u", build: "/cache/{workspace-path-hash}")]))
        XCTAssertFalse(CargoTargetSharing.isShared(worktreePath: wt, configs: [file("/home/u", build: "{workspace-root}/build")]))
        // A template this code does not know is no verdict, never a warning.
        XCTAssertFalse(CargoTargetSharing.isShared(worktreePath: wt, configs: [file("/home/u", build: "/cache/{mystery}")]))
    }

    func testAHomeRelativeTildeIsNoVerdict() {
        XCTAssertFalse(CargoTargetSharing.isShared(worktreePath: wt, configs: [file("/home/u", target: "~/cargo-target")]))
    }

    // MARK: Reading the config files (read only, tolerant)

    func testLoaderReadsWorktreeAncestorsAndHomeNearestFirst() {
        let files = [
            "/work/repo-a/.cargo/config.toml": "[build]\ntarget-dir = \"target\"\n",
            "/work/.cargo/config": "[build]\nbuild-dir = \"b\"\n",
            "/home/u/.cargo/config.toml": "[build]\ntarget-dir = \"/shared\"\n",
        ]
        var asked: [String] = []
        let loaded = CargoConfigLoader.load(worktreePath: wt, homePath: "/home/u") { path in
            asked.append(path)
            return files[path]
        }
        XCTAssertEqual(loaded.map(\.baseDir), ["/work/repo-a", "/work", "/home/u"])
        XCTAssertEqual(loaded[0].keys.targetDir, "target")
        XCTAssertEqual(loaded[1].keys.buildDir, "b")
        XCTAssertEqual(loaded[2].keys.targetDir, "/shared")
        XCTAssertTrue(asked.allSatisfy { $0.hasSuffix("/.cargo/config.toml") || $0.hasSuffix("/.cargo/config") }, "\(asked)")
    }

    func testLoaderReadsAHomeOutsideTheWorktreesAncestorsAndPrefersTheExtensionlessConfigLikeCargo() {
        let files = [
            "/elsewhere/.cargo/config.toml": "[build]\ntarget-dir = \"new\"\n",
            "/elsewhere/.cargo/config": "[build]\ntarget-dir = \"old\"\n",
        ]
        let loaded = CargoConfigLoader.load(worktreePath: wt, homePath: "/elsewhere") { files[$0] }
        XCTAssertEqual(loaded.map(\.baseDir), ["/elsewhere"])
        // Cargo reads `.cargo/config` when both files exist (and warns), swift-audit C1 D17; this test used to expect "new".
        XCTAssertEqual(loaded.first?.keys.targetDir, "old")
    }

    func testLoaderSkipsFilesWithNoKeysSoAnUnreadableOrInvalidFileIsHarmless() {
        let loaded = CargoConfigLoader.load(worktreePath: wt, homePath: "/home/u") { _ in "not toml at all [[[" }
        XCTAssertEqual(loaded, [])
        XCTAssertEqual(CargoConfigLoader.load(worktreePath: wt, homePath: "/home/u") { _ in nil }, [])
    }

    // MARK: The sentences

    func advice(_ e: BuildEvidence, count: Int = 2, settings: BuildAdviceSettings = .all) -> [BuildAdviceItem] {
        BuildAdvice.items(evidence: e, worktreeCount: count, settings: settings)
    }

    static let pythonText = "This Python environment is a full copy in each worktree. Using uv with its cache on the same volume measured about 2 MiB per extra worktree instead of about 115 MiB (measured, Gate 1e)."
    static let cargoText = "Several worktrees share one Cargo target directory. A build in one can run another's code (measured, SPIKE-RUST). Use a target directory per worktree."

    func testTheCargoWarningIsExactAndLinksTheEvidenceFile() throws {
        let items = advice(BuildEvidence(hasCargoManifest: true, cargoTargetShared: true))
        let w = try XCTUnwrap(items.first)
        XCTAssertEqual(items.count, 1)
        XCTAssertEqual(w.kind, .warning)
        XCTAssertEqual(w.text, Self.cargoText)
        XCTAssertEqual(w.docPath, "docs/gates/evidence/rust-target.md")
        XCTAssertEqual(w.docURL.absoluteString, "https://github.com/dills122/tadpole/blob/main/docs/gates/evidence/rust-target.md")
    }

    func testTheCargoWarningNeedsAManifestASharedDirAndMoreThanOneWorktree() {
        XCTAssertEqual(advice(BuildEvidence(hasCargoManifest: false, cargoTargetShared: true)), [])
        XCTAssertEqual(advice(BuildEvidence(hasCargoManifest: true, cargoTargetShared: false)), [])
        XCTAssertEqual(advice(BuildEvidence(hasCargoManifest: true, cargoTargetShared: true), count: 1), [])
    }

    func testEachOtherEcosystemHasItsExactSentenceAndDocsLinkOnlyWhenItsConditionHolds() throws {
        let cases: [(BuildEvidence, String, String)] = [
            (BuildEvidence(pythonVenv: true),
             Self.pythonText,
             "docs/gates/gate-1e.md#2-p-1-r14-uv-sync-clone-link-mode-cache-on-the-images-volume"),
            (BuildEvidence(goModule: true),
             "This is a Go module. Go keeps one build cache for all worktrees, but without -trimpath its entries depend on each worktree's folder. Build with -trimpath (for example GOFLAGS=-trimpath) so worktrees can reuse each other's compiled packages.",
             "docs/design/build-output-adapters.md#44-go"),
            (BuildEvidence(cmakeBuildDir: true),
             "This worktree has a CMake build folder. A build folder records the folder it was configured in, so it cannot be copied to another worktree. Use a compiler cache such as ccache, with its file-clone option, on the same volume as your worktrees.",
             "docs/design/build-output-adapters.md#43-c-and-c-cmake-and-ninja"),
            (BuildEvidence(gradleDir: true),
             "This worktree has a Gradle project folder (.gradle). Turn on the Gradle build cache (org.gradle.caching=true) so worktrees can reuse each other's task outputs. This mainly saves time: each worktree's build folder still holds its own unpacked outputs, so disk may not fall.",
             "docs/design/build-output-adapters.md#46-jvm-gradle-and-maven"),
        ]
        for (evidence, text, doc) in cases {
            let items = advice(evidence)
            XCTAssertEqual(items.count, 1, text)
            XCTAssertEqual(items.first?.kind, .advice)
            XCTAssertEqual(items.first?.text, text)
            XCTAssertEqual(items.first?.docPath, doc)
        }
        XCTAssertEqual(advice(BuildEvidence()), [], "no evidence, no advice")
    }

    func testEveryAdviceItemIsTextAndALinkNothingElse() {
        let all = BuildEvidence(
            hasCargoManifest: true, cargoTargetShared: true, pythonVenv: true, goModule: true, cmakeBuildDir: true, gradleDir: true)
        let items = advice(all)
        XCTAssertEqual(items.count, 5)
        XCTAssertEqual(Set(items.map(\.id)).count, 5, "ids are unique")
        for i in items { XCTAssertTrue(i.docURL.absoluteString.hasPrefix("https://github.com/dills122/tadpole/blob/main/docs/"), i.docPath) }
    }

    // MARK: Switches

    func testShippedSettingsHaveOnlyTheCargoWarningAndPythonOn() {
        XCTAssertTrue(BuildAdviceGate.cargoSharedTargetWarning)
        XCTAssertTrue(BuildAdviceGate.enabled(.python), "P-1 passed (Gate 1e)")
        XCTAssertTrue(BuildAdviceSettings.shipped.enabled.contains(.python))
        for e in [BuildEcosystem.go, .cpp, .gradle] {
            XCTAssertFalse(BuildAdviceGate.enabled(e), "\(e) stays off: G-1 failed, C-1 skipped, J-1 pending")
            XCTAssertFalse(BuildAdviceSettings.shipped.enabled.contains(e))
        }
        XCTAssertEqual(BuildAdviceSettings.shipped.enabled, [.python])
        XCTAssertTrue(BuildAdviceSettings.shipped.cargoWarning)
        let everything = BuildEvidence(
            hasCargoManifest: true, cargoTargetShared: true, pythonVenv: true, goModule: true, cmakeBuildDir: true, gradleDir: true)
        XCTAssertEqual(advice(everything, settings: .shipped).map(\.text), [Self.cargoText, Self.pythonText])
    }

    func testShippedPythonAdviceAppearsOnlyForAVenvAndOtherEcosystemsStayQuiet() {
        XCTAssertEqual(advice(BuildEvidence(pythonVenv: true), settings: .shipped).map(\.text), [Self.pythonText])
        XCTAssertEqual(advice(BuildEvidence(), settings: .shipped), [], "no venv, no Python advice")
        for off in [BuildEvidence(goModule: true), BuildEvidence(cmakeBuildDir: true), BuildEvidence(gradleDir: true)] {
            XCTAssertEqual(advice(off, settings: .shipped), [], "\(off)")
        }
    }

    func testTheCargoWarningCanBeSwitchedOffAndAnEcosystemOnOnItsOwn() {
        let everything = BuildEvidence(
            hasCargoManifest: true, cargoTargetShared: true, pythonVenv: true, goModule: true, cmakeBuildDir: true, gradleDir: true)
        XCTAssertEqual(advice(everything, settings: BuildAdviceSettings(cargoWarning: false, enabled: [])), [])
        let go = advice(everything, settings: BuildAdviceSettings(cargoWarning: false, enabled: [.go]))
        XCTAssertEqual(go.map(\.docPath), ["docs/design/build-output-adapters.md#44-go"])
    }

    // MARK: In the Space presentation

    func presentation(_ scan: IgnoredScan, worktreeCount: Int = 2, settings: BuildAdviceSettings = .shipped) throws -> SpacePresentation.Section {
        let all = try worktrees(space: ["shared_bytes": 1, "private_bytes": 1, "estimated_reclaimable_bytes": 0])
        let ws = Array(all.prefix(worktreeCount))
        XCTAssertEqual(ws.count, worktreeCount, "the golden file has enough worktrees")
        return try XCTUnwrap(SpacePresentation.make(worktrees: ws, scans: [ws[0].id: .done(scan)], advice: settings).sections.first)
    }

    func testTheSectionCarriesTheShippedBuildAdviceWithoutTouchingThePackageManagerAdvice() throws {
        let scan = IgnoredScan(
            directories: [], looseFiles: nil, packageManagers: [.bun],
            build: BuildEvidence(hasCargoManifest: true, cargoTargetShared: true, pythonVenv: true))
        let s = try presentation(scan)
        XCTAssertEqual(s.buildAdvice.map(\.text), [Self.cargoText, Self.pythonText])
        XCTAssertEqual(s.advice.count, 1, "bun advice is unchanged")
    }

    func testNoWarningBeforeAScanOrWhenGitCouldNotListOrForOneWorktree() throws {
        let ws = try worktrees(space: ["shared_bytes": 1, "private_bytes": 1, "estimated_reclaimable_bytes": 0])
        let shared = BuildEvidence(hasCargoManifest: true, cargoTargetShared: true)
        let notScanned = SpacePresentation.make(worktrees: ws, scans: [:]).sections
        XCTAssertTrue(notScanned.allSatisfy { $0.buildAdvice.isEmpty })
        let unavailable = IgnoredScan(directories: [], looseFiles: nil, packageManagers: [], build: shared, unavailableReason: "no git")
        XCTAssertEqual(try presentation(unavailable).buildAdvice, [])
        let one = IgnoredScan(directories: [], looseFiles: nil, packageManagers: [], build: shared)
        XCTAssertEqual(try presentation(one, worktreeCount: 1).buildAdvice, [])
    }

    func testTheDefaultMakeUsesTheShippedSettings() throws {
        let ws = try worktrees(space: ["shared_bytes": 1, "private_bytes": 1, "estimated_reclaimable_bytes": 0])
        let scan = IgnoredScan(
            directories: [], looseFiles: nil, packageManagers: [],
            build: BuildEvidence(hasCargoManifest: true, cargoTargetShared: true, goModule: true))
        let s = try XCTUnwrap(SpacePresentation.make(worktrees: ws, scans: [ws[0].id: .done(scan)]).sections.first)
        XCTAssertEqual(s.buildAdvice.map(\.text), [Self.cargoText], "Go advice is off by default")
    }
}
