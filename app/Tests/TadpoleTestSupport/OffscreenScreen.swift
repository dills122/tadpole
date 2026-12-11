import AppKit
import SwiftUI

/// Hosts a screen the way the window's shared scroll column does (`MainSectionContent`: a `GeometryReader` around a
/// `ScrollView` around a `VStack` with the title), in an `NSWindow` that is never ordered front, so a test can measure
/// layout and count what was built without drawing anything on the display (issue #680).
@MainActor
public final class OffscreenScreen {
    public let host: NSHostingView<AnyView>
    private let window: NSWindow

    /// `maxWidth` is the content column's widest (720 pt for text screens, nil for Cleanup, which takes the window's width).
    public init<V: View>(_ content: V, width: CGFloat, height: CGFloat = 640, maxWidth: CGFloat? = 720) {
        let screen = GeometryReader { viewport in
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    Text("Title").font(.title)
                    content
                }
                .padding(20)
                .frame(maxWidth: maxWidth ?? .infinity, alignment: .topLeading)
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

    /// Lays the screen out at a new size; returns how long the layout took, in milliseconds.
    @discardableResult
    public func resize(width: CGFloat, height: CGFloat = 640) -> Double {
        let start = ContinuousClock.now
        host.frame = CGRect(x: 0, y: 0, width: width, height: height)
        host.layoutSubtreeIfNeeded()
        let d = ContinuousClock.now - start
        return Double(d.components.seconds) * 1000 + Double(d.components.attoseconds) / 1e15
    }

    /// Twelve frames of a sidebar slide, `from` to `to`: the mean layout time per frame, in milliseconds.
    public func slide(from: CGFloat, to: CGFloat, frames: Int = 12) -> Double {
        var total = 0.0
        for i in 1...frames { total += resize(width: from + CGFloat(i) * (to - from) / CGFloat(frames)) }
        return total / Double(frames)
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
