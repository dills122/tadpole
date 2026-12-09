import XCTest
import TadpoleClient
import TadpoleSetup
@testable import TadpoleApp

private struct NeverRuns: SetupRunner {
    func run(arguments: [String]) async throws -> SetupRunOutput { throw SetupRunError.programMissing }
}

@MainActor
private final class NoFolders: FolderPicking { func chooseFolders() -> [String] { [] } }

@MainActor
private final class NoClipboard: ClipboardWriting { func write(_ text: String) {} }

/// How the first-run setup sheet joins the window (item #347). The screens themselves are tested in TadpoleSetupTests.
@MainActor
final class SetupWiringTests: XCTestCase {
    func modelWithSetup(need: SetupNeed) -> AppModel {
        let client = DaemonClient(socketPath: NSTemporaryDirectory() + "tp-setup-\(UInt32.random(in: 0..<999_999))/s.sock")
        let setup = SetupModel(runner: NeverRuns(), picker: NoFolders(), clipboard: NoClipboard(), appPath: nil, need: need)
        return AppModel(client: client, registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), setup: setup)
    }

    func testWithNothingWiredTheSetupSheetNeverOffersItself() {
        let model = makeWindowTestModel()
        XCTAssertFalse(model.setup.launchOfferDue)
        XCTAssertFalse(model.windowSetupOpen)
    }

    func testAnAppWithARecordMissingOffersSetupOnceAndTheWindowShowsIt() {
        let model = modelWithSetup(need: .firstTime)
        XCTAssertTrue(model.setup.launchOfferDue)
        XCTAssertTrue(model.setup.takeLaunchOffer())
        XCTAssertTrue(model.windowSetupOpen)
        XCTAssertFalse(model.setup.launchOfferDue, "once per launch")
    }

    func testTheMenuCanOpenItAgainWhateverTheNeed() {
        let model = modelWithSetup(need: .notNeeded)
        XCTAssertFalse(model.windowSetupOpen)
        model.setup.open()
        XCTAssertTrue(model.windowSetupOpen)
    }

    func testTheMenuItemHasNoKeyEquivalent() {
        XCTAssertEqual(AppShortcuts.setUpTitle, "Set Up Tadpole…")
        XCTAssertFalse(AppShortcuts.all.contains { $0.title == AppShortcuts.setUpTitle })
    }

    func testNoTestBuildsTheRealSetupModel() throws {
        var dir = URL(fileURLWithPath: #filePath)
        dir.deleteLastPathComponent()
        dir.deleteLastPathComponent()
        let me = URL(fileURLWithPath: #filePath).lastPathComponent
        // `live` reads the real home folder; tests build the model with fakes.
        let name = "SetupModel" + ".live" + "("
        for case let url as URL in FileManager.default.enumerator(at: dir, includingPropertiesForKeys: nil)! where url.pathExtension == "swift" {
            if url.lastPathComponent == me { continue }
            XCTAssertFalse(try String(contentsOf: url, encoding: .utf8).contains(name), "\(url.lastPathComponent) builds the real setup model")
        }
    }
}
