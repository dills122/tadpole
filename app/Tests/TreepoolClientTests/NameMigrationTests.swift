import Foundation
import XCTest
@testable import TreepoolClient

/// R1 (rename to Tadpole), test 14 of the change request, section 3a: the names the client
/// side computes. Written first against the new names; they fail until the rename lands.
final class NameMigrationTests: XCTestCase {
    func testDefaultSocketPathIsInTheTadpoleDirectory() {
        let path = SocketLocator.defaultPath(environment: [:], home: "/Users/u")
        XCTAssertEqual(path, "/Users/u/Library/Application Support/Tadpole/tadpole.sock")
    }

    func testOnlyTheNewSocketVariableIsHonoured() {
        XCTAssertEqual(SocketLocator.environmentKey, "TADPOLE_SOCKET")
        let viaNew = SocketLocator.defaultPath(environment: ["TADPOLE_SOCKET": "/x/new.sock"], home: "/Users/u")
        XCTAssertEqual(viaNew, "/x/new.sock")
    }

    func testTheRequestEnvelopeCarriesTheTadpoleKeyAndVersion() throws {
        let request = RPCRequest(id: .int(1), method: "diagnostics.status", params: [String: String]())
        let data = try JSONEncoder().encode(request)
        let object = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        XCTAssertEqual(object["tadpole"] as? String, "tadpole/0")
    }

    func testTheLoginItemPlistNamesTheSameAgentAsTheCommandLine() {
        XCTAssertEqual(
            ServiceManagementLaunchAgentRegistrar().plistName,
            "io.github.dills122.tadpole.service.plist")
    }
}
