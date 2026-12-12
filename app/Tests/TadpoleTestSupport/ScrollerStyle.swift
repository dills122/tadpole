import AppKit
import XCTest

/// Runs a layout test as on a Mac with a chosen scroller style, whatever this host's scroll bar setting is.
///
/// Legacy scrollers (a Mac with only a mouse, the "Always" setting, the macOS CI runner) take `legacyWidth` from the
/// scrolled view's width; overlay scrollers (a Mac with a trackpad, the author's Mac) take none, so a layout test can
/// pass on one host and fail on the other (#688, FIX-MAIN-RED). AppKit caches the setting per process and SwiftUI
/// re-applies it on every update, so the class getter is replaced for this process only and restored before returning.
@MainActor
public enum ScrollerStyle {
    /// The width a legacy vertical scroller takes from the view it scrolls.
    public static var legacyWidth: CGFloat { NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy) }

    public static func with(_ style: NSScroller.Style, _ body: () async throws -> Void) async throws {
        let method = try XCTUnwrap(
            class_getClassMethod(NSScroller.self, #selector(getter: NSScroller.preferredScrollerStyle)))
        let block: @convention(block) (AnyObject) -> NSScroller.Style = { _ in style }
        let original = method_setImplementation(method, imp_implementationWithBlock(block))
        defer { method_setImplementation(method, original) }
        XCTAssertEqual(NSScroller.preferredScrollerStyle, style)
        try await body()
    }
}
