import AppKit
import Darwin
import QuartzCore
import SwiftUI

/// The offscreen scroll-cost benchmark of the long-list spike (spike LIST-SCROLL, issue #697, report section 10).
///
/// The screen is hosted the way AppKit hosts the window's content: an `NSHostingController` as the content view
/// controller of an `NSWindow` that is never ordered front, so nothing reaches the display. One frame moves the list's
/// clip view by `step` points, lets SwiftUI run one run-loop pass, lays out, draws and flushes the transaction, the way
/// the spike measured it. It reports:
///
/// - **NSViews**: every AppKit view under the host. A row that brings a `Toggle`, a `Button`, a `Menu` or a pointer
///   modifier adds AppKit views for every row that scrolls in (the cause of the choppy Cleanup scroll). Deterministic,
///   so every pull request checks it.
/// - **CPU time of the main thread per frame** (`CLOCK_THREAD_CPUTIME_ID`): not inflated when other processes take the
///   cores, but it still depends on the machine and the build. Budget tests on it run only in a release build and only
///   when `TADPOLE_SCROLL_BUDGETS=1` (manual pre-release check, `scripts/check.sh scroll`).
///
/// Offscreen there is no display link, so lazy stacks do not prefetch rows in idle time: the numbers are an upper bound
/// of the main thread's work per frame. Trackpad momentum, the render server and real displays are the owner's eye
/// check, never this probe.
@MainActor
public final class ScrollCostProbe {
    public struct Report: CustomStringConvertible, Sendable {
        public let label: String
        public let rows: Int
        public let frames: Int
        public let cpuMedian: Double
        public let cpuP95: Double
        public let cpuMax: Double
        /// Frames over a 120 Hz frame (8.3 ms) and over a 60 Hz frame (16.7 ms).
        public let over8: Int
        public let over16: Int
        public let firstBuildCPU: Double
        /// One frame that jumps from where the steady scroll stopped to the end (a scroller drag).
        public let dragToEndCPU: Double
        /// AppKit views after the first build and after the scroll and the drag.
        public let viewsBuilt: Int
        public let viewsScrolled: Int
        public let documentHeight: CGFloat
        public let scrolledPoints: CGFloat

        public var description: String {
            func f(_ x: Double) -> String { String(format: "%.2f", x) }
            return "SCROLL-COST {\"label\":\"\(label)\",\"rows\":\(rows),\"frames\":\(frames),\"cpu_median_ms\":\(f(cpuMedian)),"
                + "\"cpu_p95_ms\":\(f(cpuP95)),\"cpu_max_ms\":\(f(cpuMax)),\"over8\":\(over8),\"over16\":\(over16),"
                + "\"first_build_cpu_ms\":\(f(firstBuildCPU)),\"drag_to_end_cpu_ms\":\(f(dragToEndCPU)),"
                + "\"nsviews_built\":\(viewsBuilt),\"nsviews_scrolled\":\(viewsScrolled),"
                + "\"doc_height\":\(Int(documentHeight)),\"scrolled_pt\":\(Int(scrolledPoints))}"
        }
    }

    public let controller: NSHostingController<AnyView>
    private let window: NSWindow
    /// Main-thread CPU time of hosting the screen and laying it out the first time.
    public let firstBuildCPU: Double

    /// The 890 × 640 pt content is the Cleanup detail width the spike and the earlier audit used.
    public init<V: View>(_ content: V, width: CGFloat = 890, height: CGFloat = 640) {
        let start = Self.cpuMs()
        controller = NSHostingController(rootView: AnyView(content))
        window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled, .resizable],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = controller
        window.setContentSize(CGSize(width: width, height: height))
        controller.view.frame = CGRect(x: 0, y: 0, width: width, height: height)
        controller.view.layoutSubtreeIfNeeded()
        controller.view.displayIfNeeded()
        CATransaction.flush()
        firstBuildCPU = Self.cpuMs() - start
        settle()
    }

    /// The window's content view: the hosting controller's view.
    public var host: NSView { controller.view }

    /// True while the window has never been put on screen. Every test asserts it.
    public var isOffscreen: Bool { !window.isVisible }

    /// Main-thread CPU time, in milliseconds.
    public static func cpuMs() -> Double { Double(clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)) / 1e6 }

    /// Lets SwiftUI apply pending changes.
    public func settle(_ seconds: TimeInterval = 0.05) {
        RunLoop.current.run(until: Date().addingTimeInterval(seconds))
        host.layoutSubtreeIfNeeded()
    }

    /// Every AppKit view under the host.
    public var builtViews: Int {
        func count(_ v: NSView) -> Int { 1 + v.subviews.reduce(0) { $0 + count($1) } }
        return count(host)
    }

    /// The scroll view that scrolls the list: the one with the tallest document.
    public var listScrollView: NSScrollView? {
        func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
        return all(host).compactMap { $0 as? NSScrollView }
            .max { ($0.documentView?.frame.height ?? 0) < ($1.documentView?.frame.height ?? 0) }
    }

    /// The scroll position of the list, in points from its top.
    public var scrollOffset: CGFloat { listScrollView?.contentView.bounds.origin.y ?? 0 }

    /// The legacy (always shown) or overlay scrollers on every scroll view, as the person's General setting would.
    public func useScrollers(_ style: NSScroller.Style) {
        func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
        for case let sv as NSScrollView in all(host) { sv.scrollerStyle = style }
        host.layoutSubtreeIfNeeded()
    }

    /// One frame: move the clip view to `y`, one run-loop pass, layout, draw, flush. Returns the main thread's CPU ms.
    @discardableResult
    public func frame(to y: CGFloat) -> Double {
        guard let sv = listScrollView else { return 0 }
        let c0 = Self.cpuMs()
        let clip = sv.contentView
        clip.scroll(to: NSPoint(x: 0, y: y))
        sv.reflectScrolledClipView(clip)
        _ = CFRunLoopRunInMode(.defaultMode, 0, true)
        host.layoutSubtreeIfNeeded()
        host.displayIfNeeded()
        CATransaction.flush()
        return Self.cpuMs() - c0
    }

    /// The furthest the list can scroll.
    public var maxOffset: CGFloat {
        guard let sv = listScrollView, let doc = sv.documentView else { return 0 }
        return max(0, doc.frame.height - sv.contentView.bounds.height)
    }

    /// Steady scroll from the top, `step` points a frame, then one jump to the end. `rows` only labels the report.
    public func run(_ label: String, rows: Int, step: CGFloat = 40, frames: Int = 120) -> Report {
        let built = builtViews
        var cpus: [Double] = []
        var y: CGFloat = 0
        frame(to: 0)
        for _ in 0..<frames {
            let limit = maxOffset
            if y >= limit { break }
            y = min(limit, y + step)
            cpus.append(frame(to: y))
        }
        let drag = frame(to: maxOffset)
        frame(to: maxOffset)  // estimate corrections after the jump
        let sorted = cpus.sorted()
        func pct(_ p: Double) -> Double {
            sorted.isEmpty ? 0 : sorted[min(sorted.count - 1, Int((Double(sorted.count - 1) * p).rounded()))]
        }
        return Report(
            label: label, rows: rows, frames: cpus.count, cpuMedian: pct(0.5), cpuP95: pct(0.95), cpuMax: sorted.last ?? 0,
            over8: cpus.filter { $0 > ScrollBudget.frame120Hz }.count, over16: cpus.filter { $0 > ScrollBudget.frame60Hz }.count,
            firstBuildCPU: firstBuildCPU, dragToEndCPU: drag, viewsBuilt: built, viewsScrolled: builtViews,
            documentHeight: listScrollView?.documentView?.frame.height ?? 0, scrolledPoints: y)
    }

    /// A bitmap of the hosted content as drawn offscreen (L3 evidence), over the window background of that appearance
    /// (the hosting view itself is transparent, so dark text would otherwise sit on nothing). Nothing reaches the display.
    public func image(appearance name: NSAppearance.Name) -> NSBitmapImageRep? {
        let appearance = NSAppearance(named: name)
        host.appearance = appearance
        settle()
        host.displayIfNeeded()
        guard let content = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { return nil }
        host.cacheDisplay(in: host.bounds, to: content)
        guard let out = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: content.pixelsWide, pixelsHigh: content.pixelsHigh, bitsPerSample: 8,
            samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0),
            let context = NSGraphicsContext(bitmapImageRep: out)
        else { return nil }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = context
        // The bitmap context works in pixels: the picture keeps the display's scale.
        let rect = NSRect(x: 0, y: 0, width: content.pixelsWide, height: content.pixelsHigh)
        (appearance ?? NSAppearance.currentDrawing()).performAsCurrentDrawingAppearance {
            NSColor.windowBackgroundColor.setFill()
            rect.fill()
        }
        content.draw(in: rect, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
        NSGraphicsContext.restoreGraphicsState()
        out.size = content.size
        return out
    }

    /// The share of sampled pixels that differ from the picture's background (its corner) by more than a little, in the
    /// whole picture and in its lower half. A blank or collapsed list has (almost) none in its lower half.
    public static func contentShare(_ rep: NSBitmapImageRep) -> (whole: Double, lowerHalf: Double) {
        guard let corner = rep.colorAt(x: 1, y: 1)?.usingColorSpace(.deviceRGB) else { return (0, 0) }
        var differing = 0, lower = 0, total = 0, lowerTotal = 0
        for y in stride(from: 0, to: rep.pixelsHigh, by: 2) {
            for x in stride(from: 0, to: rep.pixelsWide, by: 2) {
                let isLower = y >= rep.pixelsHigh / 2
                total += 1
                if isLower { lowerTotal += 1 }
                guard let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.deviceRGB) else { continue }
                let d = abs(c.redComponent - corner.redComponent) + abs(c.greenComponent - corner.greenComponent)
                    + abs(c.blueComponent - corner.blueComponent)
                if d > 0.15 {
                    differing += 1
                    if isLower { lower += 1 }
                }
            }
        }
        return (Double(differing) / Double(max(total, 1)), Double(lower) / Double(max(lowerTotal, 1)))
    }

    public func close() {
        window.contentViewController = nil
        window.close()
    }
}

/// The frame budgets and the switch for the timing checks (report section 10).
public enum ScrollBudget {
    /// One frame of a 120 Hz (ProMotion) display, and of a 60 Hz one, in milliseconds.
    public static let frame120Hz = 8.3
    public static let frame60Hz = 16.7
    /// Steady scrolling: the median frame leaves headroom, the 95th percentile fits a 120 Hz frame.
    public static let medianCPU = 5.0
    public static let p95CPU = frame120Hz
    /// A scroller drag to the end of the list.
    public static let dragToEndCPU = 100.0
    /// A daemon answer applied while the list is on screen (main-thread share), at 2,000 rows.
    public static let updateCPU = frame60Hz

    /// CPU-time budgets are machine and build dependent: they run only in a release build with
    /// `TADPOLE_SCROLL_BUDGETS=1` (manual pre-release check, `scripts/check.sh scroll`). The deterministic checks run everywhere.
    public static var timingEnabled: Bool {
        #if DEBUG
        return false
        #else
        return ProcessInfo.processInfo.environment["TADPOLE_SCROLL_BUDGETS"] == "1"
        #endif
    }

    /// Set `TADPOLE_SCROLL_REPORT=1` to print a report line for every probed list (used for the PR's tables).
    public static var printsReports: Bool { ProcessInfo.processInfo.environment["TADPOLE_SCROLL_REPORT"] == "1" }

    /// The row counts every long list is probed at.
    public static var rowCounts: [Int] {
        ProcessInfo.processInfo.environment["TADPOLE_SCROLL_ROWS"].map { $0.split(separator: ",").compactMap { Int($0) } }
            ?? [200, 2_000]
    }
}

/// A screen hosted in the shape of the window's shared page (`MainSectionContent`, and `ScreenPage` once the page
/// container lands): a `GeometryReader` around a vertical `ScrollView` around a full-width column with the title.
public struct ProbePage<Content: View>: View {
    let content: Content
    public init(@ViewBuilder content: () -> Content) { self.content = content() }
    public var body: some View {
        GeometryReader { viewport in
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: 20) {
                    Text("Title").font(.title2)
                    content
                }
                .frame(maxWidth: .infinity, alignment: .topLeading)
                .padding(20)
                .frame(maxWidth: .infinity, minHeight: viewport.size.height, alignment: .topLeading)
            }
        }
    }
}
