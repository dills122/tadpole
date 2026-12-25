import AppKit

/// One element of a hosted SwiftUI accessibility tree, read in this process: what a control says, whether it is on and
/// whether it can be used. SwiftUI's nodes are not all `NSAccessibilityProtocol`, so each question is asked by selector.
@MainActor
public struct HostedControl {
    public let object: NSObject

    /// SwiftUI builds the tree only when a client asks. This asks for this test process alone, as an assistive app
    /// would; no system setting changes. Turn it off again in `tearDown`.
    public static func buildTree(_ on: Bool) {
        // By selector: AppKit marks the setter deprecated and has no replacement for this attribute.
        _ = NSApplication.shared.perform(
            NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: NSNumber(value: on),
            with: "AXEnhancedUserInterface" as NSString)
    }

    /// Every element under `root`, once.
    public static func all(under root: NSObject) -> [HostedControl] {
        var seen = Set<ObjectIdentifier>()
        var out: [HostedControl] = []
        var queue = [root]
        while let next = queue.popLast() {
            guard seen.insert(ObjectIdentifier(next)).inserted else { continue }
            let node = HostedControl(object: next)
            out.append(node)
            queue.append(contentsOf: (node.ask("accessibilityChildren") as? [NSObject]) ?? [])
        }
        return out
    }

    private func ask(_ name: String) -> Any? {
        let selector = NSSelectorFromString(name)
        guard object.responds(to: selector) else { return nil }
        return object.perform(selector)?.takeUnretainedValue()
    }

    private func askBool(_ name: String) -> Bool {
        let selector = NSSelectorFromString(name)
        guard object.responds(to: selector) else { return false }
        typealias Method = @convention(c) (NSObject, Selector) -> Bool
        return unsafeBitCast(object.method(for: selector), to: Method.self)(object, selector)
    }

    public var label: String? { ask("accessibilityLabel") as? String }
    public var title: String? { ask("accessibilityTitle") as? String }
    /// The words a control goes by: its label, or for a control drawn by AppKit its title.
    public var name: String { label.flatMap { $0.isEmpty ? nil : $0 } ?? title ?? "" }
    public var value: String? { ask("accessibilityValue") as? String }
    public var role: String? { ask("accessibilityRole") as? String }
    public var help: String? { ask("accessibilityHelp") as? String }
    public var isEnabled: Bool { askBool("isAccessibilityEnabled") }
    public func says(_ words: String) -> Bool { label == words || value == words }
    /// VoiceOver's default action.
    public func press() { _ = askBool("accessibilityPerformPress") }

}

/// Keys handed straight to one window of this process with `NSWindow`'s own dispatch. Nothing is posted to the system, so
/// no other app sees them and the person's keyboard is untouched. There is no pointer here: a synthesized mouse event did
/// not reach a drawn SwiftUI control in a window that is never shown.
@MainActor
public enum WindowEvents {
    public enum Key {
        case escape, `return`

        var characters: String {
            switch self {
            case .escape: "\u{1b}"
            case .return: "\r"
            }
        }

        var code: UInt16 {
            switch self {
            case .escape: 53
            case .return: 36
            }
        }
    }

    /// A key press offered to the window's key equivalents, the way a sheet's Cancel and default buttons hear it. True
    /// when a control took it.
    @discardableResult
    public static func keyEquivalent(_ key: Key, in window: NSWindow) -> Bool {
        guard let event = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: window.windowNumber, context: nil, characters: key.characters,
            charactersIgnoringModifiers: key.characters, isARepeat: false, keyCode: key.code)
        else { return false }
        return window.performKeyEquivalent(with: event)
    }
}
