import AppKit
import SwiftUI

/// Rung L1 of the UI verification ladder (issue #694): sizes a SwiftUI root the way AppKit hosts it, as the content
/// view controller of a window or panel that is never ordered front, and asks the hosting controller for its size at
/// the proposals AppKit really sends. The blank popover (#692) came from a zero-height proposal that `fittingSize`
/// (a nil proposal) never exercised.
@MainActor
public final class HostedRoot {
    public struct Sizes: CustomStringConvertible, Sendable {
        public let zero: CGSize
        /// `fittingSize`: SwiftUI's answer with no proposal.
        public let unspecified: CGSize
        public let finite: CGSize
        public let large: CGSize
        public let contentMinSize: CGSize

        public var description: String {
            func s(_ c: CGSize) -> String { "\(Int(c.width))x\(Int(c.height))" }
            return "HOSTED-ROOT zero=\(s(zero)) nil=\(s(unspecified)) finite=\(s(finite)) large=\(s(large)) min=\(s(contentMinSize))"
        }

        /// Every answer is a real, finite size (no NaN, no infinity, nothing negative).
        public var allFinite: Bool {
            [zero, unspecified, finite, large, contentMinSize].allSatisfy {
                $0.width.isFinite && $0.height.isFinite && $0.width >= 0 && $0.height >= 0
            }
        }
    }

    public let controller: NSHostingController<AnyView>
    private let window: NSWindow

    /// `panel: true` hosts in a borderless `NSPanel` (popover and sheet shells); otherwise a titled `NSWindow`.
    public init<V: View>(_ content: V, width: CGFloat, height: CGFloat, panel: Bool = false) {
        controller = NSHostingController(rootView: AnyView(content))
        if panel {
            window = NSPanel(
                contentRect: CGRect(x: 0, y: 0, width: width, height: height), styleMask: [.borderless, .nonactivatingPanel],
                backing: .buffered, defer: true)
        } else {
            window = NSWindow(
                contentRect: CGRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled, .resizable],
                backing: .buffered, defer: true)
        }
        window.isReleasedWhenClosed = false
        window.contentViewController = controller
        window.setContentSize(CGSize(width: width, height: height))
        controller.view.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.05))
        controller.view.layoutSubtreeIfNeeded()
    }

    public var isOffscreen: Bool { !window.isVisible }

    /// The hosting controller's answers at a zero, a nil, a finite and a very large proposal, plus the window's
    /// minimum content size.
    public func sizes(finite: CGSize) -> Sizes {
        Sizes(
            zero: controller.sizeThatFits(in: CGSize(width: finite.width, height: 0)),
            unspecified: controller.view.fittingSize,
            finite: controller.sizeThatFits(in: finite),
            large: controller.sizeThatFits(in: CGSize(width: 100_000, height: 100_000)),
            contentMinSize: window.contentMinSize)
    }

    /// Lays the window's content out at a new size, as a resize would.
    public func resize(width: CGFloat, height: CGFloat) {
        window.setContentSize(CGSize(width: width, height: height))
        controller.view.layoutSubtreeIfNeeded()
    }

    public func close() {
        window.contentViewController = nil
        window.close()
    }
}
