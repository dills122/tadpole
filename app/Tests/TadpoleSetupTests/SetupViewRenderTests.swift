import AppKit
import SwiftUI
import XCTest
import TadpoleUI
@testable import TadpoleSetup

/// Draws every screen of the setup sheet offscreen, light and dark, with a very long path. Set
/// `TADPOLE_SETUP_RENDER_DIR` to also write the pictures out (the PR's pictures were made this way). The pictures
/// were looked at by the author; nothing here has been seen on a real Mac. [unverified]
@MainActor
final class SetupViewRenderTests: XCTestCase {
    static var outDir: URL? {
        ProcessInfo.processInfo.environment["TADPOLE_SETUP_RENDER_DIR"].map { URL(fileURLWithPath: $0, isDirectory: true) }
    }

    static let longPath = "/Users/example/Code/a-very-long-folder-name-for-a-client-project/with/many/nested/folders/and/a-repository-called-something-quite-long"

    func shoot(_ model: SetupModel, _ name: String, file: StaticString = #filePath, line: UInt = #line) {
        for dark in [false, true] {
            // An opaque backdrop in the window's usual grey: offscreen the window's own background is not drawn, and a
            // transparent picture hides light text on a light viewer. The grey is an approximation. [unverified]
            let backdrop = dark ? Color(white: 0.16) : Color(white: 0.93)
            let host = NSHostingView(rootView: SetupSheetView(model: model).background(backdrop)
                .environment(\.colorScheme, dark ? .dark : .light))
            let window = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = host
            let size = host.fittingSize
            XCTAssertGreaterThan(size.height, 100, name, file: file, line: line)
            XCTAssertLessThanOrEqual(size.height, UISheet<EmptyView>.maxHeight + 1, "\(name): a sheet is never taller than the limit", file: file, line: line)
            XCTAssertEqual(size.width, 520, accuracy: 1, name, file: file, line: line)
            window.setContentSize(size)
            host.frame = CGRect(origin: .zero, size: size)
            host.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            let scale: CGFloat = 2
            guard let rep = NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: Int(size.width * scale), pixelsHigh: Int(size.height * scale),
                bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)
            else { return XCTFail("no bitmap", file: file, line: line) }
            rep.size = size
            host.cacheDisplay(in: host.bounds, to: rep)
            XCTAssertNotNil(rep.cgImage, name, file: file, line: line)
            if let dir = Self.outDir {
                try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                try? rep.representation(using: .png, properties: [:])?
                    .write(to: dir.appendingPathComponent("\(name)-\(dark ? "dark" : "light").png"))
            }
        }
    }

    func longReport(_ fixture: String) -> String {
        Fixture.text(fixture).replacingOccurrences(of: "/Users/example/Code/repo1", with: Self.longPath)
    }

    func testEveryScreenDrawsInBothAppearances() async {
        let runner = FakeRunner([
            .success(SetupRunOutput(exitCode: 0, stdout: Fixture.text("dryrun-maximal"), stderr: "")),
            .success(SetupRunOutput(exitCode: 0, stdout: longReport("dryrun-withrepo"), stderr: "")),
            .success(SetupRunOutput(exitCode: 0, stdout: Fixture.text("run-done"), stderr: "")),
        ])
        let picker = FakePicker()
        let m = SetupModel(runner: runner, picker: picker, clipboard: FakeClipboard(), appPath: "/Applications/Tadpole.app", need: .firstTime)
        m.open()
        shoot(m, "1-welcome")
        await m.next()
        shoot(m, "2-plan")
        await m.next()
        shoot(m, "3-path-line-no")
        m.choices.addPathLine = true
        shoot(m, "3-path-line-yes")
        await m.next()
        shoot(m, "4-service-and-login")
        await m.next()
        shoot(m, "5-repositories-none")
        picker.next = [Self.longPath, "/Users/example/Code/second"]
        m.addFolders()
        shoot(m, "5-repositories-chosen")
        await m.next()
        shoot(m, "6-review")
        await m.setUp()
        shoot(m, "8-result-done")
    }

    func testTheWorkingScreenDraws() async {
        let gated = GatedRunner(answer: SetupRunOutput(exitCode: 0, stdout: Fixture.text("run-done"), stderr: ""))
        let first = FakeRunner(fixtures: ["dryrun-maximal", "dryrun-withrepo"])
        let m = SetupModel(runner: SequenceRunner([first, gated]), picker: FakePicker(), clipboard: FakeClipboard(), appPath: nil, need: .firstTime)
        m.open()
        for _ in 0..<5 { await m.next() }
        let task = Task { await m.setUp() }
        var it = gated.enteredStream.makeAsyncIterator()
        _ = await it.next()
        shoot(m, "7-working")
        gated.release()
        await task.value
    }

    func testAStoppedRunAndARefusalDraw() async {
        let stopped = FakeRunner(fixtures: ["dryrun-maximal", "dryrun-default"])
        let m = SetupModel(runner: SequenceRunner([stopped, FakeRunner([.success(SetupRunOutput(exitCode: 1, stdout: Fixture.text("run-stopped"), stderr: ""))])]),
                           picker: FakePicker(), clipboard: FakeClipboard(), appPath: nil, need: .firstTime)
        m.open()
        for _ in 0..<5 { await m.next() }
        await m.setUp()
        shoot(m, "8-result-stopped")

        let refused = SetupModel(runner: FakeRunner(fixtures: ["dryrun-refused"], exit: 4), picker: FakePicker(), clipboard: FakeClipboard(), appPath: nil, need: .finishUpdating)
        refused.open()
        shoot(refused, "1-welcome-update")
        await refused.next()
        shoot(refused, "2-plan-refused")
    }
}
