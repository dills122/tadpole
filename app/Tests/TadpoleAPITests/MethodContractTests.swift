import Foundation
import XCTest

/// swift-arch WP6 (report S-minor, "typed client methods are not checked against `x-methods`"): the methods the
/// Swift client can call are exactly the methods the frozen schema lists, in both directions.
///
/// A method in the schema that the client never calls is a feature the app cannot reach; a method the client calls
/// that the schema does not list is a call the daemon will refuse. Either one is a contract change that went in on
/// one side only. The schema is read, never edited (it is frozen, charter section 4). The client side is read from
/// the string literals handed to `call(` and `rawCall(` in `app/Sources/Client`, the same way the guard tests read
/// sources, so there is no second list to keep in step.
final class MethodContractTests: XCTestCase {
    private var appRoot: URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<3 { url.deleteLastPathComponent() }  // MethodContractTests.swift, TadpoleAPITests, Tests -> app/
        return url
    }

    func schemaMethods() throws -> Set<String> {
        let schema = appRoot.deletingLastPathComponent().appendingPathComponent("api/schema.json")
        let doc = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: schema)) as? [String: Any])
        let methods = try XCTUnwrap(doc["x-methods"] as? [String: Any], "api/schema.json has no x-methods")
        return Set(methods.keys)
    }

    func clientMethods() throws -> Set<String> {
        let dir = appRoot.appendingPathComponent("Sources/Client")
        let pattern = try NSRegularExpression(pattern: #"\b(?:call|rawCall)\(\s*"([a-z]+\.[A-Za-z]+)""#)
        var found = Set<String>()
        for url in try FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)
        where url.pathExtension == "swift" {
            let text = try String(contentsOf: url, encoding: .utf8)
            for match in pattern.matches(in: text, range: NSRange(text.startIndex..., in: text)) {
                found.insert(String(text[Range(match.range(at: 1), in: text)!]))
            }
        }
        return found
    }

    func testTheClientCallsExactlyTheMethodsTheSchemaLists() throws {
        let schema = try schemaMethods()
        let client = try clientMethods()
        XCTAssertGreaterThan(schema.count, 10, "the schema's method list was read")
        XCTAssertGreaterThan(client.count, 10, "the client's method calls were found")
        XCTAssertEqual(
            schema.subtracting(client).sorted(), [],
            "in the schema but never called by the typed client (add the method to DaemonClient+Methods.swift)")
        XCTAssertEqual(
            client.subtracting(schema).sorted(), [],
            "called by the client but not in the schema's x-methods (a contract change needs a gate change request)")
    }
}
