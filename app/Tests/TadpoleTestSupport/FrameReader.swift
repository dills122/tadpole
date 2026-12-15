import AppKit
import SwiftUI

/// Rung L1 of the UI verification ladder (#694): lays a SwiftUI view out in a never-shown window and returns the bounds
/// its `uiReportFrame` marks reported, in the view's own coordinates. No window is ordered in.
@MainActor
public enum FrameReader {
    private final class Box { var value: [String: CGRect] = [:] }

    public static func frames<K: PreferenceKey, V: View>(
        _ key: K.Type, of view: V, width: CGFloat, height: CGFloat = 600
    ) -> [String: CGRect] where K.Value == [String: Anchor<CGRect>] {
        let box = Box()
        let root = view
            .frame(width: width, height: height, alignment: .topLeading)
            .overlayPreferenceValue(key) { anchors in
                GeometryReader { proxy in
                    let _ = { box.value = anchors.mapValues { proxy[$0] } }()
                    Color.clear
                }
            }
        let host = NSHostingView(rootView: root)
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.frame = CGRect(x: 0, y: 0, width: width, height: height)
        host.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        host.layoutSubtreeIfNeeded()
        window.contentView = nil
        return box.value
    }
}
