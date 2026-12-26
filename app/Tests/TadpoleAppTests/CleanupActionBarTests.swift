import AppKit
import SwiftUI
import XCTest
@testable import TadpoleCleanup
import TadpoleClient
@testable import TadpoleApp
import TadpoleTestSupport

/// The real page, in a window never ordered on screen. No app, daemon or live repository is used.
@MainActor
final class CleanupActionBarTests: XCTestCase {
    @MainActor private final class Screen {
        let host: NSHostingView<AnyView>
        let window: NSWindow
        final class Frames { var value: [String: CGRect] = [:] }
        let frames = Frames()

        init(_ model: AppModel, width: CGFloat, dark: Bool = false) {
            let frames = frames
            let page = MainSectionContent(model: model)
                .overlayPreferenceValue(CleanupActionBarFramesKey.self) { anchors in
                    GeometryReader { proxy in
                        let _ = { frames.value = anchors.mapValues { proxy[$0] } }()
                        Color.clear
                    }
                }
            host = NSHostingView(rootView: AnyView(page.environment(\.colorScheme, dark ? .dark : .light)))
            window = NSWindow(
                contentRect: CGRect(x: 0, y: 0, width: width, height: 640),
                styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = host
            host.frame = CGRect(x: 0, y: 0, width: width, height: 640)
            host.layoutSubtreeIfNeeded()
        }

        func frame(_ id: String, file: StaticString = #filePath, line: UInt = #line) throws -> CGRect {
            host.layoutSubtreeIfNeeded()
            return try XCTUnwrap(frames.value[id], id, file: file, line: line)
        }

        func close() { window.contentView = nil }
    }

    @MainActor struct Control {
        let label: Text
        let enabled: Bool
    }

    /// Inspect the actual SwiftUI Buttons, including the environment transform made by `.disabled`, without
    /// opening a visible window or enabling system accessibility. Fail explicitly if SwiftUI changes its storage.
    private func controls(_ model: AppModel) throws -> (texts: [Text], buttons: [Control]) {
        let bar = try XCTUnwrap(MainSectionContent(model: model).cleanupActionBar)
        var texts: [Text] = []
        var buttons: [Control] = []
        func walk(_ value: Any, enabled: Bool = true, depth: Int = 0) throws {
            guard depth < 40 else { return XCTFail("unexpected SwiftUI view storage depth") }
            let mirror = Mirror(reflecting: value)
            if let button = value as? Button<Text> {
                let fields = Mirror(reflecting: button)
                guard let label = fields.descendant("label") as? Text else {
                    return XCTFail("SwiftUI's button label storage changed")
                }
                buttons.append(Control(label: label, enabled: enabled))
                return
            }
            if let text = value as? Text { texts.append(text); return }
            if let content = mirror.descendant("content"), let modifier = mirror.descendant("modifier") {
                var childEnabled = enabled
                let fields = Mirror(reflecting: modifier)
                if let keyPath = fields.descendant("keyPath") as? WritableKeyPath<EnvironmentValues, Bool>,
                   keyPath == \EnvironmentValues.isEnabled {
                    guard let transform = fields.descendant("transform") as? (inout Bool) -> Void else {
                        return XCTFail("SwiftUI's enabled transform storage changed")
                    }
                    transform(&childEnabled)
                }
                try walk(content, enabled: childEnabled, depth: depth + 1)
                return
            }
            for child in mirror.children { try walk(child.value, enabled: enabled, depth: depth + 1) }
        }
        try walk(bar.body)
        XCTAssertEqual(buttons.count, 2)
        return (texts, buttons)
    }

    private func makeModel() async throws -> (AppModel, ScriptedCleanupPerformer, CleanupModel) {
        let candidates: CandidatesResult = try golden("cleanup.candidates") { r in
            let base = (r["candidates"] as! [[String: Any]])[0]
            r["candidates"] = (0..<3).map { i -> [String: Any] in
                var candidate = base
                var worktree = candidate["worktree"] as! [String: Any]
                worktree["id"] = "wt_\(i)"
                worktree["path"] = "/fixtures/worktree-\(i)"
                candidate["worktree"] = worktree
                candidate["selectable"] = true
                return candidate
            }
        }
        let performer = ScriptedCleanupPerformer(lists: [candidates])
        let model = makeWindowTestModel(cleanup: performer)
        await model.openRepository("repo_a", section: .cleanup)
        return (model, performer, try XCTUnwrap(model.workspace.cleanup))
    }

    func testBarIsAtPageBottomWithReadableSummaryAndSeparateButtonsAtEveryWindowWidth() async throws {
        for width: CGFloat in [860, 1100, 1400] {
            for count in [0, 3] {
                for dark in [false, true] {
                    let (model, _, cleanup) = try await makeModel()
                    for i in 0..<count { cleanup.toggle("wt_\(i)") }
                    // Subtract the default sidebar, as the main window does. Its content owns the bar.
                    let screen = Screen(model, width: width - MainWindowMetrics.sidebarIdeal, dark: dark)
                    defer { screen.close() }
                    XCTAssertFalse(screen.window.isVisible, "headless only")
                    let bar = try screen.frame("bar")
                    let summary = try screen.frame("summary")
                    let clear = try screen.frame("clear")
                    let review = try screen.frame("review")
                    let content = try controls(model)
                    XCTAssertTrue(content.texts.contains(Text(verbatim: count == 0 ? "Nothing selected" : "3 selected")), "texts: \(content.texts)")
                    let clearControl = try XCTUnwrap(content.buttons.first)
                    let reviewControl = try XCTUnwrap(content.buttons.last)
                    XCTAssertEqual(clearControl.label, Text("Clear"))
                    XCTAssertEqual(reviewControl.label, Text("Review removal…").foregroundStyle(
                        CleanupActionBarColors.reviewText(enabled: count > 0, active: EnvironmentValues().appearsActive)))
                    XCTAssertEqual(clearControl.enabled, count > 0)
                    XCTAssertEqual(reviewControl.enabled, count > 0)
                    XCTAssertGreaterThan(summary.width, 0)
                    XCTAssertGreaterThan(clear.width, 0)
                    XCTAssertGreaterThan(review.width, 0)
                    XCTAssertLessThanOrEqual(summary.maxX, clear.minX)
                    XCTAssertLessThanOrEqual(clear.maxX, review.minX)
                    XCTAssertEqual(bar.maxY, screen.host.bounds.maxY, accuracy: 1, "fixed at the page bottom")
                    XCTAssertLessThanOrEqual(review.maxX, screen.host.bounds.maxX)
                    await model.stop()
                }
            }
        }
    }

    func testClearButtonClearsTheSameSelectionWithoutCallingTheService() async throws {
        let (model, performer, cleanup) = try await makeModel()
        defer { cleanup.stop() }
        for i in 0..<3 { cleanup.toggle("wt_\(i)") }
        let screen = Screen(model, width: 890)
        defer { screen.close() }
        try XCTUnwrap(MainSectionContent(model: model).cleanupActionBar).clear()
        XCTAssertEqual(cleanup.selection, [])
        XCTAssertEqual(performer.dryRuns, 0)
        XCTAssertTrue(try controls(model).texts.contains(Text(verbatim: "Nothing selected")))
        XCTAssertFalse(try XCTUnwrap(controls(model).buttons.last).enabled)
        await model.stop()
    }

    /// #1003: the button says what it will do. Clear stays usable; a list that may be old can still be unticked.
    func testReviewButtonIsOffWhileTheListCouldNotBeReadAgain() async throws {
        let (model, performer, cleanup) = try await makeModel()
        cleanup.toggle("wt_0")
        performer.failNext = true
        await cleanup.refresh()
        let screen = Screen(model, width: 890)
        defer { screen.close() }
        let content = try controls(model)
        XCTAssertTrue(try XCTUnwrap(content.buttons.first).enabled, "Clear")
        XCTAssertFalse(try XCTUnwrap(content.buttons.last).enabled, "Review removal")
        await model.requestCleanupReview()
        XCTAssertEqual(performer.dryRuns, 0)
        performer.failNext = false
        await cleanup.refresh()
        XCTAssertTrue(try XCTUnwrap(controls(model).buttons.last).enabled)
        await model.stop()
    }

    func testReviewButtonUsesTheExistingGuardedDryRunEntryPoint() async throws {
        let (model, performer, cleanup) = try await makeModel()
        cleanup.toggle("wt_0")
        let screen = Screen(model, width: 890)
        defer { screen.close() }
        await (try XCTUnwrap(MainSectionContent(model: model).cleanupActionBar)).review()
        XCTAssertEqual(performer.dryRuns, 1)
        guard case .reviewing = cleanup.phase else { return XCTFail("Review must only open the preview") }
        XCTAssertTrue(model.cleanupSheetOpen)
        cleanup.cancel()
        model.openAbout()
        XCTAssertFalse(model.mayOpen(.cleanup))
        XCTAssertFalse(try XCTUnwrap(controls(model).buttons.first).enabled)
        XCTAssertFalse(try XCTUnwrap(controls(model).buttons.last).enabled)
        await model.requestCleanupReview()
        XCTAssertEqual(performer.dryRuns, 1, "another sheet still refuses a review")
        await model.stop()
    }

    func testWindowToolbarContainsOnlyRefreshAndEnroll() throws {
        let source = try appSource("App/Window/MainWindowView.swift")
        let toolbar = try XCTUnwrap(source.components(separatedBy: ".toolbar {").dropFirst().first?
            .components(separatedBy: "// The dialogs").first)
        XCTAssertFalse(toolbar.contains("CleanupToolbarItems"))
        XCTAssertFalse(toolbar.contains("CleanupActionBar"))
        XCTAssertFalse(toolbar.contains("borderedProminent"))
        XCTAssertTrue(toolbar.contains("Label(\"Refresh\""))
        XCTAssertTrue(toolbar.contains("Label(\"Enroll Repository…\""))
        let bar = try appSource("Cleanup/CleanupActionBar.swift")
        XCTAssertTrue(bar.contains("Button(\"Clear\", action: clear)"), "the tested callback is wired to Clear")
        XCTAssertTrue(bar.contains("Button { Task { await review() } }"), "the tested guarded callback is wired to Review")
        XCTAssertFalse(bar.contains("keyboardShortcut"), "Return and Escape keep their existing meaning")
        for id in ["selectionActions", "selectionSummary", "clearSelection", "reviewRemoval"] {
            XCTAssertTrue(bar.contains("accessibilityIdentifier(\"cleanup.\(id)\")"))
        }
        XCTAssertTrue(bar.contains(".accessibilityLabel(p.selectionText)"), "VoiceOver reads the count")
    }
}
