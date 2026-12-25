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

    // MARK: What VoiceOver is told

    func testSavedIsSaidOnlyBesideTheNumberItSaved() throws {
        let p = try present()
        func saysSaved(_ field: SettingsField, days: String? = nil, minimum: [String: String] = [:]) -> Bool {
            said(SettingsGroupsView(presentation: p, saved: field, daysText: days, minimumText: minimum)).contains("Saved")
        }
        XCTAssertTrue(saysSaved(.inactivityDays))
        XCTAssertTrue(saysSaved(.inactivityDays, days: " 30 "), "typed back to the saved number")
        for draft in ["60", "0", ""] {
            XCTAssertFalse(saysSaved(.inactivityDays, days: draft), "the draft '\(draft)' was not saved")
        }
        let volume = SettingsField.minimum(volumeId: "vol_internal")
        XCTAssertTrue(saysSaved(volume))
        XCTAssertFalse(saysSaved(volume, minimum: ["vol_internal": "45"]))
    }

    func testTheLowSpaceGroupSaysWhatTodaysFoldLineSaid() throws {
        let healthy = said(SettingsGroupsView(presentation: try present()))
        XCTAssertTrue(healthy.contains("General"), "the tree was built")
        XCTAssertFalse(healthy.contains("Below minimum"))
        XCTAssertFalse(healthy.contains("No volume reported yet"))
        let low = try present(volumes: { $0[0]["free_bytes"] = 1_000_000_000 })
        XCTAssertTrue(said(SettingsGroupsView(presentation: low)).contains("Below minimum"), "in words, not only a symbol")
        let none = try present(volumes: { $0.removeAll() })
        XCTAssertTrue(said(SettingsGroupsView(presentation: none)).contains("No volume reported yet"))
    }

    // MARK: The page

    func testThePageShowsTheLayoutItIsGiven() async throws {
        let model = SettingsModel(performer: try FakePerformer(), status: try .seededFromGolden(), shim: shimOK)
        await model.refresh()
        XCTAssertEqual(shownFields(SettingsScreen(model: model, layout: .groups)), ["", "20", "30"])
        XCTAssertEqual(shownFields(SettingsScreen(model: model, layout: .folds)), [])
    }

    // MARK: Helpers

    private func present(
        serviceDown: Bool = false, volumes edit: (inout [[String: Any]]) -> Void = { _ in }
    ) throws -> SettingsPresentation {
        let settings: SettingsGetResult = try golden("settings.get")
        let status: StatusResult = try golden("diagnostics.status") { result in
            var volumes = result["volumes"] as! [[String: Any]]
            edit(&volumes)
            result["volumes"] = volumes
        }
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

    /// Every label and value in the hosted accessibility tree. SwiftUI builds the tree only when a client asks; this asks
    /// for this test process alone, as an assistive app would, and changes no system setting.
    private func said<V: View>(_ view: V) -> [String] {
        let attribute = NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface")
        NSApplication.shared.accessibilitySetValue(true, forAttribute: attribute)
        defer { NSApplication.shared.accessibilitySetValue(false, forAttribute: attribute) }
        let screen = OffscreenScreen(view, width: 849, height: 1200)
        defer { screen.close() }
        screen.settle(0.1)
        // SwiftUI's nodes are not all `NSAccessibilityProtocol`, so each question is asked by selector.
        func ask(_ node: NSObject, _ name: String) -> Any? {
            let selector = NSSelectorFromString(name)
            return node.responds(to: selector) ? node.perform(selector)?.takeUnretainedValue() : nil
        }
        var seen = Set<ObjectIdentifier>()
        var queue: [NSObject] = [screen.host]
        var words: [String] = []
        while let node = queue.popLast() {
            guard seen.insert(ObjectIdentifier(node)).inserted else { continue }
            words += ["accessibilityLabel", "accessibilityValue"].compactMap { ask(node, $0) as? String }
            queue += ask(node, "accessibilityChildren") as? [NSObject] ?? []
        }
        return words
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
