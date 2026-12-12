import AppKit

/// WCAG 2 contrast for tests (docs/design/app-ui.md 4.9: 4.5:1 for text up to 17 pt). Colours are resolved in a named
/// appearance and composited in sRGB, so a translucent foreground (the system label colour is 85% black) or a
/// translucent row background is measured as drawn, not by its name (#667).
public enum Contrast {
    /// The text floor of the design.
    public static let textFloor = 4.5

    /// The four appearances a colour must hold in: light, dark and their Increase Contrast forms.
    public static let appearances: [NSAppearance.Name] = [
        .aqua, .darkAqua, .accessibilityHighContrastAqua, .accessibilityHighContrastDarkAqua,
    ]

    public static func linear(_ c: Double) -> Double { c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4) }

    /// Relative luminance of an opaque sRGB colour, components 0...1.
    public static func luminance(_ r: Double, _ g: Double, _ b: Double) -> Double {
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }

    public static func ratio(_ a: Double, _ b: Double) -> Double { (max(a, b) + 0.05) / (min(a, b) + 0.05) }

    /// `top` over `bottom` (both resolved, sRGB), as an opaque colour.
    static func over(_ top: NSColor, _ bottom: (Double, Double, Double)) -> (Double, Double, Double) {
        let c = top.usingColorSpace(.sRGB)!
        let a = Double(c.alphaComponent)
        return (Double(c.redComponent) * a + bottom.0 * (1 - a), Double(c.greenComponent) * a + bottom.1 * (1 - a),
                Double(c.blueComponent) * a + bottom.2 * (1 - a))
    }

    /// The contrast of `text` drawn at `opacity` on `background`, both resolved in `appearance`. The background is first
    /// laid over the window background, as a row is.
    public static func ratio(text: NSColor, opacity: Double = 1, on background: NSColor,
                             in appearance: NSAppearance.Name) -> Double {
        var result = 0.0
        NSAppearance(named: appearance)!.performAsCurrentDrawingAppearance {
            let window = over(NSColor.windowBackgroundColor, (1, 1, 1))
            let row = over(background, window)
            let resolved = text.usingColorSpace(.sRGB)!
            let faded = resolved.withAlphaComponent(resolved.alphaComponent * opacity)
            let fg = over(faded, row)
            result = ratio(luminance(fg.0, fg.1, fg.2), luminance(row.0, row.1, row.2))
        }
        return result
    }

    /// The backgrounds a table row can have in `appearance`: the window, the control background, both alternating row
    /// colours and an inactive (unemphasized) selection. The emphasized selection draws white words and is not here.
    public static func rowBackgrounds() -> [(String, NSColor)] {
        var out: [(String, NSColor)] = [
            ("window", .windowBackgroundColor), ("control", .controlBackgroundColor),
            ("inactive selection", .unemphasizedSelectedContentBackgroundColor),
        ]
        for (i, c) in NSColor.alternatingContentBackgroundColors.enumerated() { out.append(("alternating \(i)", c)) }
        return out
    }

    /// Measured from a drawn picture on an opaque backdrop: the contrast between the backdrop (the most common pixel)
    /// and the pixel of the greatest luminance difference from it, i.e. the cores of the glyphs.
    public static func strongest(in rep: NSBitmapImageRep) -> Double {
        let w = rep.pixelsWide, h = rep.pixelsHigh
        guard w > 0, h > 0 else { return 1 }
        func lum(_ x: Int, _ y: Int) -> Double {
            var p = [Int](repeating: 0, count: 4)
            rep.getPixel(&p, atX: x, y: y)
            return luminance(Double(p[0]) / 255, Double(p[1]) / 255, Double(p[2]) / 255)
        }
        var counts: [Int: Int] = [:]
        var all: [Double] = []
        all.reserveCapacity(w * h)
        for y in 0..<h {
            for x in 0..<w {
                let l = lum(x, y)
                all.append(l)
                counts[Int(l * 1000), default: 0] += 1
            }
        }
        let bg = Double(counts.max { $0.value < $1.value }!.key) / 1000
        return all.map { ratio($0, bg) }.max() ?? 1
    }
}
