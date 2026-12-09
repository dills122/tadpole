import Foundation
import XCTest
@testable import TadpoleApp

/// R1 (rename to Tadpole), test 14 of the change request, section 3a: the names the app
/// itself computes. Written before the rename, against the new names.
final class NameMigrationTests: XCTestCase {
    func testTheSingleInstanceLockLivesInTheTadpoleDirectory() {
        XCTAssertTrue(
            InstanceLock.defaultURL().path.hasSuffix("Library/Application Support/Tadpole/tray.lock"),
            InstanceLock.defaultURL().path)
    }

    func testTheResourceBundleNameIsTheOneSwiftPMGeneratesForThePackageAndTarget() {
        // SwiftPM names the bundle `<package>_<target>`: package `Tadpole`, target `TadpoleApp`.
        XCTAssertEqual(BrandImages.resourceBundleName, "Tadpole_TadpoleApp")
    }

    func testTheHandOffNamespaceAndTheProgramNameUseTheNewNames() {
        XCTAssertEqual(DistributedShowWindowChannel.defaultNamespace, "io.github.dills122.tadpole.showWindow")
        XCTAssertEqual(StartupEnvironment.defaultProgram, "TadpoleMenuBar")
    }
}
