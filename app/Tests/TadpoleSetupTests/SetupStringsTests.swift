import XCTest
@testable import TadpoleSetup

/// Every sentence the first-run screens show is in `SetupStrings`; these rules check the whole list at once.
final class SetupStringsTests: XCTestCase {
    func testNoSentenceUsesJargonOrAnUnfilledPlaceholderOfTheWrongKind() {
        let banned = ["JSON", "json", "CLI", "exit code", "dry run", "dry-run", "manifest", "RPC", "stderr", "nil", "Optional(", "protected"]
        for s in SetupStrings.allCases {
            for word in banned { XCTAssertFalse(s.text.contains(word), "\(s) uses \"\(word)\"") }
            XCTAssertFalse(s.text.hasPrefix(" ") || s.text.hasSuffix(" "), "\(s) has stray spaces")
        }
    }

    func testPlaceholdersAreAllNamedAndBalanced() {
        for s in SetupStrings.allCases {
            XCTAssertEqual(s.text.filter { $0 == "{" }.count, s.text.filter { $0 == "}" }.count, "\(s)")
        }
    }

    func testFillingReplacesEveryNamedPlaceholder() {
        XCTAssertEqual(SetupStrings.pathToggle.filled(["file": "~/.zprofile"]), "Add this line to ~/.zprofile")
        XCTAssertFalse(SetupStrings.pathToggle.filled(["file": "x"]).contains("{"))
    }

    func testTheSentencesFitOnAScreen() {
        for s in SetupStrings.allCases { XCTAssertLessThan(s.text.count, 420, "\(s) is too long to read at a glance") }
    }

    func testNoSentenceIsDuplicatedUnderTwoNames() {
        let texts = SetupStrings.allCases.map(\.text)
        XCTAssertEqual(Set(texts).count, texts.count)
    }

    /// Without the PATH line a bare `tadpole` is "command not found", so a command names the installed program.
    /// `pathLinked` is shown before anything is installed, by a helper the app no longer ships.
    func testNoSentenceAsksForABareTadpoleCommand() {
        let bare = #"(?<![/\w])tadpole (uninstall|service|doctor|setup|app|release|shim)\b"#
        for s in SetupStrings.allCases where s != .pathLinked {
            XCTAssertNil(s.text.range(of: bare, options: .regularExpression), "\(s): \(s.text)")
        }
    }

    func testTheUndoCommandIsNamedOnceAndExistsInTheCommandLine() {
        // `tadpole uninstall` was added by #339 (#424). Only the plan's one sentence names it.
        let withUninstall = SetupStrings.allCases.filter { $0.text.contains("tadpole uninstall") }
        XCTAssertEqual(withUninstall, [.planUndoAll])
        XCTAssertFalse(SetupStrings.planUndoAll.text.contains("not available"))
    }

    /// The app does not check what a person's Terminal runs: a PATH line written by hand is not one it recognises.
    func testNothingSaysFlatlyThatTerminalUsesPlainGit() {
        for s in SetupStrings.allCases where s.text.contains("Terminal") && s.text.contains("plain Git") {
            XCTAssertTrue(s.text.contains(" may "), "\(s): \(s.text)")
        }
    }

    /// A copy with no bundled program (a `swift run` one) cannot run setup, so the launcher rows do not send anyone there.
    func testAMissingHelperPointsToTheAppAndNotToSetup() {
        let said = LauncherStrings.problemProgramMissing.text
        XCTAssertFalse(said.contains("setup"), said)
        XCTAssertTrue(said.contains("Open Tadpole.app"), said)
    }
}
