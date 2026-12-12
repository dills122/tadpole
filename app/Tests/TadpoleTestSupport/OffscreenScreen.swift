import AppKit
import SwiftUI

/// Hosts a screen the way the window's shared page does (`ScreenPage` in TadpoleUI: a `GeometryReader` around a
/// `ScrollView` around a full-width `VStack` with the title), in an `NSWindow` that is never ordered front, so a test
/// can measure layout and count what was built without drawing anything on the display (issue #680). This target does
/// not depend on TadpoleUI, so the page is mirrored here; it has no maximum width (FIX-PAGE-WIDTH).
@MainActor
public final class OffscreenScreen {
    public let host: NSHostingView<AnyView>
    private let window: NSWindow

    public init<V: View>(_ content: V, width: CGFloat, height: CGFloat = 640) {
        let screen = GeometryReader { viewport in
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    Text("Title").font(.title)
                    content
                }
                .frame(maxWidth: .infinity, alignment: .topLeading)
                .padding(20)
                .frame(maxWidth: .infinity, minHeight: viewport.size.height, alignment: .topLeading)
            }
        }
        host = NSHostingView(rootView: AnyView(screen))
        window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        resize(width: width, height: height)
        settle()
    }

    /// Lays the screen out at a new size.
    public func resize(width: CGFloat, height: CGFloat = 640) {
        host.frame = CGRect(x: 0, y: 0, width: width, height: height)
        host.layoutSubtreeIfNeeded()
    }

    /// Twelve frames of a sidebar slide, `from` to `to`. Tests count what was built, never how long it took.
    public func slide(from: CGFloat, to: CGFloat, frames: Int = 12) {
        for i in 1...frames { resize(width: from + CGFloat(i) * (to - from) / CGFloat(frames)) }
    }

    /// Lets SwiftUI apply pending model changes.
    public func settle(_ seconds: TimeInterval = 0.05) {
        RunLoop.current.run(until: Date().addingTimeInterval(seconds))
        host.layoutSubtreeIfNeeded()
    }

    /// Every AppKit view under the hosting view. Checkboxes, menus and focus rings are AppKit views, one or more per
    /// row, so an eager list grows this with the row count and a lazy one with the rows on screen.
    public var builtViews: Int {
        func count(_ v: NSView) -> Int { 1 + v.subviews.reduce(0) { $0 + count($1) } }
        return count(host)
    }

    public func close() { window.contentView = nil }
}
