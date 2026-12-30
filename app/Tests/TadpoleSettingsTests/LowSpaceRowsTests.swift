import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleSettings

/// The rows under "Low free space", as the page draws them once that section is open. Offscreen: no window is ordered front.
@MainActor
final class LowSpaceRowsTests: XCTestCase {
    func testReturnInAMinimumFieldSavesThatVolume() throws {
        var sent: [String] = []
        let view = lowSpace(
            try present(), typed: ["vol_internal": "45"], onMinimum: { id, gigabytes in sent.append("\(id)=\(gigabytes ?? -1)") })
        let screen = OffscreenScreen(view, width: 849, height: 1200)
        defer { screen.close() }
        let field = try XCTUnwrap(editableFields(screen.host).first { $0.stringValue == "45" })
        XCTAssertEqual(field.window?.makeFirstResponder(field), true)
        try XCTUnwrap(field.currentEditor()).insertNewline(nil)
        screen.settle()
        XCTAssertEqual(sent, ["vol_internal=45"])
    }

    func testSavedIsSaidOnlyBesideTheNumberItSaved() throws {
        let p = try present()
        func saysSaved(typed: [String: String] = [:]) -> Bool {
            said(lowSpace(p, saved: .minimum(volumeId: "vol_internal"), typed: typed)).contains("Saved")
        }
        XCTAssertTrue(saysSaved())
        XCTAssertFalse(saysSaved(typed: ["vol_internal": "45"]), "45 is typed, not saved")
    }

    func testAVolumeBelowItsMinimumSaysSoInWords() throws {
        let healthy = said(lowSpace(try present()))
        XCTAssertFalse(healthy.isEmpty, "the tree was built")
        XCTAssertFalse(healthy.contains("Below minimum"))
        let low = try present(volumes: { $0[0]["free_bytes"] = 1_000_000_000 })
        XCTAssertTrue(said(lowSpace(low)).contains("Below minimum"), "in words, not only a symbol")
    }

    // MARK: Helpers

    private func present(volumes edit: (inout [[String: Any]]) -> Void = { _ in }) throws -> SettingsPresentation {
        let settings: SettingsGetResult = try golden("settings.get")
        let status: StatusResult = try golden("diagnostics.status") { result in
            var volumes = result["volumes"] as! [[String: Any]]
            edit(&volumes)
            result["volumes"] = volumes
        }
        return SettingsPresentation.make(
            app: settings.app, overrides: settings.repoOverrides, status: status, repos: [], shim: .first(dir: "/s"),
            serviceDown: false)
    }

    private func lowSpace(
        _ p: SettingsPresentation, saved: SettingsField? = nil, typed: [String: String] = [:],
        onMinimum: @escaping (String, Int?) -> Void = { _, _ in }
    ) -> some View {
        SettingsFoldedSections(
            presentation: p, saved: saved, isSaving: false, isOpen: { $0 == .lowSpace }, setOpen: { _, _ in },
            onResume: { _ in }, onMinimum: onMinimum, minimumText: typed)
    }

    private func editableFields(_ view: NSView) -> [NSTextField] {
        ((view as? NSTextField).map { $0.isEditable ? [$0] : [] } ?? []) + view.subviews.flatMap(editableFields)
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
}
