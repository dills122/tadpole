import XCTest
@testable import TreepoolSpace

final class DetectionTests: XCTestCase {
    func ev(_ names: [String], yarn: String? = nil, pnpmDir: Bool = false, npmHidden: Bool = false) -> PackageManagerEvidence {
        PackageManagerEvidence(rootNames: Set(names), yarnLockHead: yarn, hasPnpmStore: pnpmDir, hasNpmHiddenLockfile: npmHidden)
    }

    func testEachManagerFromItsLockfile() {
        XCTAssertEqual(PackageManagerDetector.detect(ev(["package-lock.json"])), [.npm])
        XCTAssertEqual(PackageManagerDetector.detect(ev(["pnpm-lock.yaml"])), [.pnpm])
        XCTAssertEqual(PackageManagerDetector.detect(ev(["bun.lock"])), [.bun])
        XCTAssertEqual(PackageManagerDetector.detect(ev(["bun.lockb"])), [.bun])
    }

    func testYarnClassicAndOtherAreToldApartByTheLockfileHeader() {
        XCTAssertEqual(PackageManagerDetector.detect(ev(["yarn.lock"], yarn: "# yarn lockfile v1\n\n")), [.yarnClassic])
        XCTAssertEqual(PackageManagerDetector.detect(ev(["yarn.lock"], yarn: "__metadata:\n  version: 8\n")), [.yarnOther])
        // An unreadable or unrecognised header is not guessed as classic.
        XCTAssertEqual(PackageManagerDetector.detect(ev(["yarn.lock"], yarn: nil)), [.yarnOther])
    }

    func testInstalledTreeMarkersCountWithoutALockfile() {
        XCTAssertEqual(PackageManagerDetector.detect(ev([], pnpmDir: true)), [.pnpm])
        XCTAssertEqual(PackageManagerDetector.detect(ev([], npmHidden: true)), [.npm])
    }

    func testNoEvidenceMeansNothingDetected() {
        XCTAssertEqual(PackageManagerDetector.detect(ev(["README.md", "src"])), [])
    }

    func testTwoLockfilesAreBothReported() {
        XCTAssertEqual(PackageManagerDetector.detect(ev(["package-lock.json", "pnpm-lock.yaml"])), [.npm, .pnpm])
    }

    func testLinkEvidence() {
        XCTAssertEqual(LinkEvidence.from(files: 0, hardLinked: 0), .noFiles)
        XCTAssertEqual(LinkEvidence.from(files: 100, hardLinked: 0), .noHardLinks)
        XCTAssertEqual(LinkEvidence.from(files: 100, hardLinked: 50), .hardLinks)
        XCTAssertEqual(LinkEvidence.from(files: 100, hardLinked: 10), .someHardLinks)
    }
}
