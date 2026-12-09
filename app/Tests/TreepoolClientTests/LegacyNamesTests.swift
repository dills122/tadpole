import Foundation
import XCTest
@testable import TreepoolClient

/// R1 (rename to Tadpole): what the client must NOT do with old names. This file holds old
/// names on purpose; its name is on the grep test's allow-list.
final class LegacyNamesTests: XCTestCase {
    func testTheOldSocketVariableDoesNotSelectASocket() {
        // CR 1.6: no silent fallback for the socket variable.
        let old = ["TREEPOOL_SOCKET": "/x/old.sock"]
        XCTAssertEqual(
            SocketLocator.defaultPath(environment: old, home: "/Users/u"),
            "/Users/u/Library/Application Support/Tadpole/tadpole.sock")
    }

    func testTheOldEnvelopeKeyIsNeverSent() throws {
        let request = RPCRequest(id: .int(1), method: "diagnostics.status", params: [String: String]())
        let data = try JSONEncoder().encode(request)
        let object = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        XCTAssertNil(object["treepool"])
    }
}
