import XCTest
@testable import TadpoleSetup

final class SetupChoicesTests: XCTestCase {
    func testTheApprovedDefaults() {
        let c = SetupChoices()
        XCTAssertFalse(c.addPathLine, "the PATH line is asked about and the answer starts as No")
        XCTAssertTrue(c.startService)
        XCTAssertTrue(c.serviceAtLogin)
        XCTAssertFalse(c.appAtLogin, "opening the app at login starts as No")
        XCTAssertTrue(c.selfTest)
        XCTAssertEqual(c.repositories, [])
    }

    func testPreviewWithDefaults() {
        XCTAssertEqual(
            SetupChoices().arguments(dryRun: true, appPath: nil),
            ["--json", "setup", "--dry-run", "--login-service", "--self-test"])
    }

    func testARunNeverIncludesThePathLineUnlessAskedFor() {
        let args = SetupChoices().arguments(dryRun: false, appPath: "/Applications/Tadpole.app")
        XCTAssertEqual(args, ["--json", "setup", "--login-service", "--self-test", "--app", "/Applications/Tadpole.app", "--yes"])
        XCTAssertFalse(args.contains("--add-path-line"))
        XCTAssertFalse(args.contains("--login-app"))
    }

    func testEveryChoiceMapsToItsOwnFlag() {
        var c = SetupChoices()
        c.addPathLine = true
        c.appAtLogin = true
        c.selfTest = false
        c.add(repository: "/Users/example/Code/one")
        c.add(repository: "/Users/example/Code/two")
        XCTAssertEqual(
            c.arguments(dryRun: true, appPath: nil),
            ["--json", "setup", "--dry-run", "--add-path-line", "--login-service", "--login-app",
             "--repo", "/Users/example/Code/one", "--repo", "/Users/example/Code/two"])
    }

    func testNoServiceMeansNoLoginServiceEither() {
        var c = SetupChoices()
        c.startService = false
        c.selfTest = false
        XCTAssertEqual(c.arguments(dryRun: true, appPath: nil), ["--json", "setup", "--dry-run", "--no-service"])
    }

    func testPickedSiblingsStayDistinctInThePreviewAndTheRun() {
        var c = SetupChoices()
        c.add(repository: "/fixture/app ")
        c.add(repository: "/fixture/app")
        c.add(repository: "/fixture/app ")
        XCTAssertEqual(c.repositories, ["/fixture/app ", "/fixture/app"])
        for dryRun in [true, false] {
            let args = c.arguments(dryRun: dryRun, appPath: nil)
            XCTAssertEqual(args.indices.filter { args[$0] == "--repo" }.map { args[$0 + 1] }, c.repositories)
        }
        c.remove(repository: "/fixture/app")
        XCTAssertEqual(c.repositories, ["/fixture/app "])
    }

    func testAnEmptyOrDuplicateRepositoryIsNotSentTwice() {
        var c = SetupChoices()
        c.selfTest = false
        c.serviceAtLogin = false
        c.add(repository: "/Users/example/Code/one")
        c.add(repository: "/Users/example/Code/one")
        c.add(repository: "   ")
        XCTAssertEqual(c.repositories, ["/Users/example/Code/one"])
    }

    func testThePlanLooksAtEveryOptionalStepSoItCanShowTheExactLines() {
        let args = SetupChoices.planArguments(appPath: nil)
        XCTAssertEqual(args, ["--json", "setup", "--dry-run", "--add-path-line", "--login-service", "--login-app", "--self-test"])
        XCTAssertTrue(args.contains("--dry-run"), "a plan never changes anything")
    }
}
