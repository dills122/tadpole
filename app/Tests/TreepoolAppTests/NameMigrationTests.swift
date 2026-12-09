import Foundation
import XCTest
@testable import TreepoolApp

/// R1 (rename to Tadpole), test 14 of the change request, section 3a: the names the app
/// itself computes. Written first against the new names; they fail until the rename lands.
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
}
