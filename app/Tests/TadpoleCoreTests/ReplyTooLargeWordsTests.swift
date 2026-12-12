import XCTest
import TadpoleClient
@testable import TadpoleCore

/// WP5: an answer over the size cap shows the words of an answer the app cannot read, and adds no new text. The
/// wording of a message of its own is held for the owner.
final class ReplyTooLargeWordsTests: XCTestCase {
    func testTheTooLargeErrorUsesTheExistingWordsAndAddsNoNewText() {
        let error = ClientError.replyTooLarge
        let unreadable = ClientError.decoding("x")
        XCTAssertEqual(RepoActionWording.failure(error), RepoActionWording.failure(unreadable))
        XCTAssertEqual(RepoActionWording.removalFailure(error), RepoActionWording.removalFailure(unreadable))
        XCTAssertNil(RepoActionWording.developerDetails(error))
    }
}
