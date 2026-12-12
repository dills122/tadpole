import Foundation
import XCTest
@testable import TadpoleCore

/// The paths `tadpole setup` writes, in one place. They are a contract with the setup program and the command line, so the
/// strings are pinned.
final class InstallLayoutTests: XCTestCase {
    func testPathsUnderTheHomeFolder() {
        XCTAssertEqual(InstallLayout.directory(home: "/Users/a"), "/Users/a/.tadpole")
        XCTAssertEqual(InstallLayout.recordPath(home: "/Users/a"), "/Users/a/.tadpole/install.json")
        XCTAssertEqual(InstallLayout.installedProgramPath(home: "/Users/a"), "/Users/a/.tadpole/bin/tadpole")
        XCTAssertEqual(InstallLayout.shimDirectory(home: "/Users/a"), "/Users/a/.tadpole/shimbin")
        XCTAssertEqual(InstallLayout.sourceBuildAppPath(home: "/Users/a"), "/Users/a/.tadpole/Tadpole.app")
    }

    private func home(writing record: String?) throws -> String {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("install-layout-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir.appendingPathComponent(".tadpole"), withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        if let record { try record.write(to: URL(fileURLWithPath: InstallLayout.recordPath(home: dir.path)), atomically: true, encoding: .utf8) }
        return dir.path
    }

    func testTheRecordIsMissingUnreadableOrAVersion() throws {
        XCTAssertEqual(InstallRecord.read(home: try home(writing: nil)), .missing)
        XCTAssertEqual(InstallRecord.read(home: try home(writing: "not json")), .unreadable)
        XCTAssertEqual(InstallRecord.read(home: try home(writing: #"{"app_path":"/x"}"#)), .unreadable)
        XCTAssertEqual(InstallRecord.read(home: try home(writing: #"{"version":"0.1.0"}"#)), .version("0.1.0"))
    }

    func testTheRecordedAppPathIsReadFromTheSameFile() throws {
        XCTAssertNil(InstallRecord.appPath(home: try home(writing: nil)))
        XCTAssertNil(InstallRecord.appPath(home: try home(writing: #"{"app_path":""}"#)))
        XCTAssertEqual(InstallRecord.appPath(home: try home(writing: #"{"version":"1","app_path":"/Applications/Tadpole.app"}"#)), "/Applications/Tadpole.app")
    }
}
