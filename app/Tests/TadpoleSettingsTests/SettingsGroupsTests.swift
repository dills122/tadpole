import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleSettings

/// Settings B (#1000, part of #992): four headed preference groups behind a switch. Today's page stays the default until
/// the groups pass the Mac checks (#1005). Offscreen: no window is ordered front. Nothing here was seen on a screen.
@MainActor
final class SettingsGroupsTests: XCTestCase {
    // MARK: The switch

    func testTodaysPageStaysUntilTheSwitchIsSet() throws {
        let suite = "SettingsGroupsTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        XCTAssertEqual(SettingsLayout.defaultsKey, "tadpole.settings.layout")
        XCTAssertEqual(SettingsLayout.saved(in: defaults), .folds, "nothing set: today's page")
        defaults.set("groups", forKey: SettingsLayout.defaultsKey)
        XCTAssertEqual(SettingsLayout.saved(in: defaults), .groups)
        defaults.set("something else", forKey: SettingsLayout.defaultsKey)
        XCTAssertEqual(SettingsLayout.saved(in: defaults), .folds)
    }

    // MARK: Nothing removed

    func testEverySectionOfTodaysPageIsInAGroupOrStillFolded() {
        XCTAssertEqual(SettingsGroup.allCases.map(\.title), ["General", "Cleanup", "Low free space", "Updates"])
        XCTAssertEqual(SettingsLayout.folds.foldedSections, SettingsSection.allCases)
        XCTAssertEqual(SettingsLayout.groups.foldedSections, [.paused, .shim, .help], "no confirmed new home yet: still folded")
        let grouped = SettingsGroup.allCases.compactMap(\.replaces)
        XCTAssertEqual(Set(grouped).union(SettingsLayout.groups.foldedSections), Set(SettingsSection.allCases))
    }

    // MARK: Typed idle days

    func testIdleDaysThatCannotBeSavedSayWhy() {
        for text in ["0", "10001", "-1", "1.5", "abc", "99999999999999999999"] {
            XCTAssertEqual(
                SettingsGroupsView.daysProblem(text, saved: 30), "Enter a whole number of days from 1 to 10,000.", text)
            XCTAssertNil(SettingsGroupsView.daysToSave(text, saved: 30, isSaving: false), text)
        }
    }

    func testTheBoundariesSaveAndAnUnchangedOrEmptyFieldDoesNot() {
        XCTAssertEqual(SettingsGroupsView.daysToSave("1", saved: 30, isSaving: false), 1)
        XCTAssertEqual(SettingsGroupsView.daysToSave(" 10000 ", saved: 30, isSaving: false), 10_000)
        for text in ["30", " 30 ", ""] {
            XCTAssertNil(SettingsGroupsView.daysToSave(text, saved: 30, isSaving: false), text)
            XCTAssertNil(SettingsGroupsView.daysProblem(text, saved: 30), text)
        }
    }

    func testReturnAndTheButtonWaitForARunningSave() {
        XCTAssertNil(SettingsGroupsView.daysToSave("45", saved: 30, isSaving: true))
    }

    // MARK: What the groups build

    func testTheDaysAndEveryVolumeMinimumAreFieldsWithoutOpeningAnything() throws {
        let p = try present()
        XCTAssertEqual(shownFields(SettingsGroupsView(presentation: p)), ["", "20", "30"], "one volume has no minimum")
        XCTAssertEqual(shownFields(SettingsContentView(presentation: p)), [], "today's folded page has no field in sight")
    }

    func testBeforeTheServiceAnswersThereIsNoMadeUpNumber() {
        XCTAssertEqual(shownFields(SettingsGroupsView(presentation: .empty)), [])
    }

    func testReturnInTheDaysFieldSavesAValidNumberOnly() throws {
        let p = try present()
        var sent: [Int] = []
        for typed in ["0", "45"] {
            try pressReturn(in: typed, of: SettingsGroupsView(presentation: p, onInactivityDays: { sent.append($0) }, daysText: typed))
        }
        XCTAssertEqual(sent, [45])
    }

    func testReturnInAMinimumFieldStillSavesThatVolume() throws {
        let p = try present()
        var sent: [String] = []
        let view = SettingsGroupsView(
            presentation: p, onMinimum: { id, gigabytes in sent.append("\(id)=\(gigabytes ?? -1)") },
            minimumText: ["vol_internal": "45"])
        try pressReturn(in: "45", of: view)
        XCTAssertEqual(sent, ["vol_internal=45"])
    }

    func testAnUnusableNumberIsExplainedWhereItIsTyped() throws {
        let p = try present()
        func height(days: String? = nil, minimum: [String: String] = [:]) -> CGFloat {
            fitted(SettingsGroupsView(presentation: p, daysText: days, minimumText: minimum), width: 600).height
        }
        XCTAssertGreaterThan(height(days: "0"), height(days: "45") + 8)
        XCTAssertGreaterThan(height(minimum: ["vol_internal": "abc"]), height(minimum: ["vol_internal": "45"]) + 8)
    }

    func testTheServiceBeingDownIsSaidAboveTheGroups() throws {
        let up = fitted(SettingsGroupsView(presentation: try present()), width: 600).height
        let down = fitted(SettingsGroupsView(presentation: try present(serviceDown: true)), width: 600).height
        XCTAssertGreaterThan(down, up + 20)
    }

    func testTheGroupsFitANarrowColumnAndDrawLightAndDark() throws {
        let p = try present()
        for width: CGFloat in [849, 609, 420] {
            XCTAssertLessThanOrEqual(fitted(SettingsGroupsView(presentation: p), width: width).width, width + 0.5, "\(width)")
            for dark in [false, true] {
                let view = SettingsGroupsView(presentation: p).frame(width: width)
                    .environment(\.colorScheme, dark ? .dark : .light)
                let renderer = ImageRenderer(content: view)
                renderer.scale = 1
                XCTAssertNotNil(renderer.cgImage, "\(width) \(dark)")
            }
        }
    }

    // MARK: The page

    func testThePageShowsTheLayoutItIsGiven() async throws {
        let model = SettingsModel(performer: try FakePerformer(), status: try .seededFromGolden(), shim: shimOK)
        await model.refresh()
        XCTAssertEqual(shownFields(SettingsScreen(model: model, layout: .groups)), ["", "20", "30"])
        XCTAssertEqual(shownFields(SettingsScreen(model: model, layout: .folds)), [])
    }

    // MARK: Helpers

    private func present(serviceDown: Bool = false) throws -> SettingsPresentation {
        let settings: SettingsGetResult = try golden("settings.get")
        let status: StatusResult = try golden("diagnostics.status")
        return SettingsPresentation.make(
            app: settings.app, overrides: settings.repoOverrides, status: status, repos: [], shim: .first(dir: "/s"),
            serviceDown: serviceDown)
    }

    private func fitted<V: View>(_ view: V, width: CGFloat) -> CGSize {
        NSHostingController(rootView: view).sizeThatFits(in: CGSize(width: width, height: 10_000))
    }

    private func editableFields(_ view: NSView) -> [NSTextField] {
        ((view as? NSTextField).map { $0.isEditable ? [$0] : [] } ?? []) + view.subviews.flatMap(editableFields)
    }

    /// The text in every editable field the view builds, sorted.
    private func shownFields<V: View>(_ view: V) -> [String] {
        let screen = OffscreenScreen(view, width: 849, height: 1200)
        defer { screen.close() }
        return editableFields(screen.host).map(\.stringValue).sorted()
    }

    /// Return, pressed in the field that holds `text`.
    private func pressReturn<V: View>(in text: String, of view: V) throws {
        let screen = OffscreenScreen(view, width: 849, height: 1200)
        defer { screen.close() }
        let field = try XCTUnwrap(editableFields(screen.host).first { $0.stringValue == text }, "a field holding \(text)")
        XCTAssertEqual(field.window?.makeFirstResponder(field), true)
        try XCTUnwrap(field.currentEditor()).insertNewline(nil)
        screen.settle()
    }
}
