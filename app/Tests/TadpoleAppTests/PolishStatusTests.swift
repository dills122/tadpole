import XCTest
import TadpoleClient
@testable import TadpoleApp

final class PolishStatusTests: XCTestCase {
    func testMenuBarStatusExplainsBusyAttentionAndConnection() {
        XCTAssertEqual(MenuBarStatus.value(connection: .idle, attention: 0, busy: false), "Service is not connected")
        XCTAssertEqual(MenuBarStatus.value(connection: .connecting(attempt: 1), attention: 0, busy: false), "Connecting to the service")
        XCTAssertEqual(MenuBarStatus.value(connection: .idle, attention: 0, busy: true), "Setting up or removing something")
        XCTAssertEqual(MenuBarStatus.value(connection: .idle, attention: 2, busy: false), "2 items need a look; service is not connected")
    }
}
