import AppKit
import SwiftUI
import XCTest

/// Rung L1 and L3 of the UI verification ladder (#694): hosts a SwiftUI root the way AppKit hosts a sheet, a popover or
/// a window, an `NSHostingController` as the content view controller of an `NSPanel` that is never ordered front, and
/// asks it for its size at every kind of proposal AppKit makes.
///
/// Why: the blank menu-bar popover (#692) answered 0 pt to a zero-height proposal while `fittingSize` (the only thing
/// the tests read) reported the ideal 462 pt. AppKit takes a hosted window's minimum content size from the zero
/// proposal, so a root that answers "insets only" there can open collapsed. #691 found the same answer in every sheet.
@MainActor
public final class HostProbe {
    /// What the hosted root answered.
    public struct Sizes: CustomStringConvertible {
        /// `sizeThatFits` at width × 0: what AppKit asks for a minimum.
        public let zero: CGSize
        /// `sizeThatFits` at 0 × 0.
        public let zeroByZero: CGSize
        /// `fittingSize` of the hosting view: the ideal (nil) proposal.
        public let ideal: CGSize
        /// `sizeThatFits` at width × `finite`.
        public let finite: CGSize
        /// `sizeThatFits` at width × 10 000.
        public let large: CGSize
        /// The panel's `contentMinSize` once the controller published it.
        public let minimum: CGSize
        /// The size the panel content settled at after being set to its minimum.
        public let settled: CGSize

        public var description: String {
            "zero=\(Self.fmt(zero)) zeroByZero=\(Self.fmt(zeroByZero)) ideal=\(Self.fmt(ideal)) finite=\(Self.fmt(finite)) "
                + "large=\(Self.fmt(large)) minimum=\(Self.fmt(minimum)) settled=\(Self.fmt(settled))"
        }

        private static func fmt(_ s: CGSize) -> String { "\(Int(s.width.rounded()))x\(Int(s.height.rounded()))" }
    }

    public let controller: NSHostingController<AnyView>
    public let panel: NSPanel

    /// `appearance`: `.aqua` or `.darkAqua` (the panel's, so system colours resolve as they would on screen).
    public init<V: View>(_ root: V, width: CGFloat, appearance: NSAppearance.Name = .aqua) {
        controller = NSHostingController(rootView: AnyView(root))
        panel = NSPanel(contentRect: CGRect(x: 0, y: 0, width: width, height: 1),
                        styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.isReleasedWhenClosed = false
        panel.appearance = NSAppearance(named: appearance)
        panel.contentViewController = controller
    }

    /// Measures every proposal, then sets the panel to its own minimum content size and lays it out there, the size
    /// a host that trusts the minimum would show.
    public func measure(width: CGFloat, finite: CGFloat = 300) -> Sizes {
        settle()
        let zero = controller.sizeThatFits(in: CGSize(width: width, height: 0))
        let zeroByZero = controller.sizeThatFits(in: .zero)
        let ideal = controller.view.fittingSize
        let finiteSize = controller.sizeThatFits(in: CGSize(width: width, height: finite))
        let large = controller.sizeThatFits(in: CGSize(width: width, height: 10_000))
        for _ in 0..<4 {
            panel.contentView?.updateConstraintsForSubtreeIfNeeded()
            let minimum = panel.contentMinSize
            panel.setContentSize(CGSize(width: max(minimum.width, 1), height: max(minimum.height, 1)))
            settle()
        }
        return Sizes(zero: zero, zeroByZero: zeroByZero, ideal: ideal, finite: finiteSize, large: large,
                     minimum: panel.contentMinSize, settled: controller.view.bounds.size)
    }

    /// Lays the panel content out at `size`.
    public func resize(_ size: CGSize) {
        panel.setContentSize(size)
        settle()
    }

    /// Lets SwiftUI apply pending updates, then lays the hosted view out.
    public func settle() {
        RunLoop.current.run(until: Date().addingTimeInterval(0.02))
        panel.contentView?.updateConstraintsForSubtreeIfNeeded()
        controller.view.layoutSubtreeIfNeeded()
    }

    /// Rung L3: draws the hosted view as it is laid out now, at 2x, offscreen. `nil` if AppKit gave no bitmap.
    public func snapshot() -> NSBitmapImageRep? {
        let view = controller.view
        let size = view.bounds.size
        guard size.width >= 1, size.height >= 1,
              let rep = NSBitmapImageRep(
                  bitmapDataPlanes: nil, pixelsWide: Int(size.width * 2), pixelsHigh: Int(size.height * 2), bitsPerSample: 8,
                  samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)
        else { return nil }
        rep.size = size
        if let appearance = panel.appearance {
            appearance.performAsCurrentDrawingAppearance { view.cacheDisplay(in: view.bounds, to: rep) }
        } else {
            view.cacheDisplay(in: view.bounds, to: rep)
        }
        return rep
    }

    /// The machine blank check: the share of pixels that differ clearly (colour or alpha) from the most common pixel, the
    /// background.
    /// A collapsed or empty root is close to 0; a sheet with a title, words and buttons is well above 1%.
    public static func inkShare(_ rep: NSBitmapImageRep) -> Double {
        let w = rep.pixelsWide, h = rep.pixelsHigh
        guard w > 0, h > 0 else { return 0 }
        func px(_ x: Int, _ y: Int) -> (Int, Int, Int, Int) {
            var p = [Int](repeating: 0, count: 4)
            rep.getPixel(&p, atX: x, y: y)
            return (p[0], p[1], p[2], p.count > 3 ? p[3] : 255)
        }
        var counts: [Int: Int] = [:]
        let step = max(1, min(w, h) / 64)
        for y in stride(from: 0, to: h, by: step) {
            for x in stride(from: 0, to: w, by: step) {
                let (r, g, b, a) = px(x, y)
                counts[(r >> 3) << 15 | (g >> 3) << 10 | (b >> 3) << 5 | a >> 3, default: 0] += 1
            }
        }
        let key = counts.max { $0.value < $1.value }?.key ?? 0
        let bg = ((key >> 15 & 31) << 3, (key >> 10 & 31) << 3, (key >> 5 & 31) << 3, (key & 31) << 3)
        var ink = 0, total = 0
        for y in 0..<h {
            for x in 0..<w {
                let (r, g, b, a) = px(x, y)
                total += 1
                // Alpha counts too: offscreen the backdrop is transparent, and light-mode words are opaque black on it.
                if abs(r - bg.0) + abs(g - bg.1) + abs(b - bg.2) + abs(a - bg.3) > 60 { ink += 1 }
            }
        }
        return Double(ink) / Double(total)
    }

    /// Writes `rep` as `<name>.png` under `$TADPOLE_HOST_PROBE_DIR` when that is set; does nothing otherwise.
    public static func write(_ rep: NSBitmapImageRep, _ name: String) {
        guard let dir = ProcessInfo.processInfo.environment["TADPOLE_HOST_PROBE_DIR"] else { return }
        let url = URL(fileURLWithPath: dir, isDirectory: true)
        try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        try? rep.representation(using: .png, properties: [:])?.write(to: url.appendingPathComponent("\(name).png"))
    }

    /// Detaches the controller; the panel was never shown.
    public func close() {
        panel.contentViewController = nil
        panel.close()
    }
}

// MARK: The ladder's pass rules

public extension HostProbe {
    /// The L1 rule for every budgeted root: the zero, zero-by-zero, large and nil answers and the panel's minimum
    /// are all the ideal height; the ideal is within the budget and taller than the chrome alone. `fittingSize` is
    /// rounded up to a whole point and `sizeThatFits` is not, so the proposals are compared rounded up: a host whose
    /// font metrics are fractional (the macOS CI runner: 373.2275 against 374) agrees with one whose are whole.
    static func assertHoldsItsHeight(_ sizes: HostProbe.Sizes, budget: CGFloat, atLeast floor: CGFloat, _ label: String,
                                     file: StaticString = #filePath, line: UInt = #line) {
        print("HOST-PROBE \(label) \(sizes)")
        XCTAssertGreaterThanOrEqual(sizes.ideal.height, floor, "\(label): ideal collapsed", file: file, line: line)
        XCTAssertLessThanOrEqual(sizes.ideal.height, budget + 0.5, "\(label): over its budget", file: file, line: line)
        XCTAssertEqual(sizes.zero.height.rounded(.up), sizes.ideal.height, accuracy: 0.5,
                       "\(label): a zero-height proposal must answer the ideal height", file: file, line: line)
        XCTAssertEqual(sizes.zeroByZero.height.rounded(.up), sizes.ideal.height, accuracy: 0.5,
                       "\(label): a 0 x 0 proposal must answer the ideal height", file: file, line: line)
        XCTAssertEqual(sizes.large.height.rounded(.up), sizes.ideal.height, accuracy: 0.5,
                       "\(label): a very large proposal must not grow past the ideal", file: file, line: line)
        XCTAssertEqual(sizes.minimum.height, sizes.ideal.height, accuracy: 0.5,
                       "\(label): the hosting panel's minimum must be the ideal height", file: file, line: line)
        XCTAssertEqual(sizes.settled.height, sizes.ideal.height, accuracy: 0.5,
                       "\(label): the panel at its minimum shows the whole root", file: file, line: line)
        XCTAssertGreaterThan(sizes.finite.height, 0, "\(label): a finite proposal answered nothing", file: file, line: line)
        XCTAssertLessThanOrEqual(sizes.finite.height, sizes.ideal.height + 0.5, label, file: file, line: line)
    }

    /// The L3 rule: drawn at the size the panel settled at, light and dark, the picture is not blank.
    static func assertDrawsContent(_ probe: HostProbe, _ name: String, file: StaticString = #filePath, line: UInt = #line) {
        guard let rep = probe.snapshot() else { return XCTFail("\(name): no bitmap", file: file, line: line) }
        HostProbe.write(rep, name)
        let ink = HostProbe.inkShare(rep)
        print("HOST-PROBE \(name) ink=\(String(format: "%.4f", ink))")
        XCTAssertGreaterThan(ink, 0.005, "\(name): the hosted root drew blank", file: file, line: line)
    }
}
