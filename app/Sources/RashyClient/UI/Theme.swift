import AppKit
import SwiftUI

/// Rashy design tokens. Every colour, font,
/// radius, spring and timing used by the overlay and the app comes from here.
public enum Theme {
    /// Light/dark colour from two hex values (alpha optional).
    static func dynamic(_ light: UInt32, _ dark: UInt32, la: CGFloat = 1, da: CGFloat = 1) -> Color {
        Color(nsColor: NSColor(name: nil) { app in
            let isDark = app.bestMatch(from: [.darkAqua, .vibrantDark, .accessibilityHighContrastDarkAqua]) != nil
            return isDark ? NSColor(hex: dark, alpha: da) : NSColor(hex: light, alpha: la)
        })
    }

    public enum Palette {
        public struct Swatch: Sendable {
            public let light: UInt32
            public let dark: UInt32

            init(_ light: UInt32, _ dark: UInt32) { self.light = light; self.dark = dark }
            var color: Color { dynamic(light, dark) }
        }

        public enum Values {
            public static let sage = Swatch(0x7CA994, 0x78A58F)
            public static let heading = Swatch(0x242424, 0xFFFFFF)
            public static let caption = Swatch(0x6B6B6B, 0xD2D2D2)
            public static let canvas = Swatch(0xF8F8F8, 0x1F2229)
            public static let recessed = Swatch(0xECECEC, 0x2E313A)
            public static let elevated = Swatch(0xFFFFFF, 0x1F2229)
            public static let border = Swatch(0xD2D2D2, 0x3B414D)
            public static let onSage = Swatch(0x242424, 0x242424)
            public static let accentText = Swatch(0x484949, 0x78A58F)
            public static let focus = Swatch(0x6B6B6B, 0x78A58F)
            public static let artBand = [recessed, canvas, elevated, Swatch(0xF8F8F8, 0x242424)]
        }

        // Site colors from site-aesthetics.md; use contrast-safe pairings for small app controls.
        public static let canopy = Values.sage.color
        public static let canopySoft = dynamic(Values.sage.light, Values.sage.dark, la: 0.14, da: 0.18)
        public static let focus = Values.focus.color
        public static let sky = dynamic(0x0063BA, 0xEB653F)
        public static let hold = dynamic(0xEB653F, 0xEB653F)
        public static let cutaway = hold
        public static let landed = Values.accentText.color
        public static let ink = Values.heading.color
        public static let onAction = Values.onSage.color
        public static let onAlert = dynamic(0x000000, 0x000000)
        public static let ink2 = Values.caption.color
        public static let ink3 = dynamic(0x6B6B6B, 0xA1A1A1)
        public static let hairline = Values.border.color
        public static let hairlineStrong = dynamic(0xA0A0A0, 0x3B414D)
        public static let surface = Values.canvas.color
        public static let surfaceSunken = Values.recessed.color
        public static let elevated = Values.elevated.color
        public static let black = dynamic(0x000000, 0x000000)
        public static let white = dynamic(0xFFFFFF, 0xFFFFFF)
        public static let paperBorder = dynamic(0xD2D2D2, 0xD2D2D2)
        public static let paperCaption = dynamic(0x6B6B6B, 0x6B6B6B)
        public static let paperRecess = dynamic(0xECECEC, 0xECECEC)
        public static let windowDots = [hold, dynamic(0xA0A0A0, 0xA0A0A0), canopy]

        public static let appKitInk = NSColor(ink)
        public static let appKitCaption = NSColor(ink2)
        static let appKitFocus = NSColor(focus)
        static let appKitSelection = NSColor(canopy)
        static let appKitSelectionInk = NSColor(onAction)
        public static let appKitAccent = NSColor(hex: 0xEB653F)

        static func drawing(_ rgba: (r: Double, g: Double, b: Double, a: Double)?) -> (fill: Color, text: Color) {
            guard let rgba else { return (canopy, onAction) }
            let swatches: [(hex: UInt32, isLight: Bool)] = [
                (0x000000, false), (0x242424, false), (0x3B414D, false), (0x6B6B6B, false),
                (0xA1A1A1, true), (0xD2D2D2, true), (0xFFFFFF, true),
                (0x7CA994, true), (0xEB653F, true), (0x0063BA, false),
            ]
            func distance(_ hex: UInt32) -> Double {
                let r = Double((hex >> 16) & 0xFF) / 255 - rgba.r
                let g = Double((hex >> 8) & 0xFF) / 255 - rgba.g
                let b = Double(hex & 0xFF) / 255 - rgba.b
                return r * r + g * g + b * b
            }
            let best = swatches.min { distance($0.hex) < distance($1.hex) } ?? swatches[0]
            return (dynamic(best.hex, best.hex).opacity(rgba.a), best.isLight ? black : white)
        }
    }

    public enum Gradient {
        public static func colors(for s: BuddyState) -> [Color] {
            switch s {
            case .waiting, .paused: return [Palette.hold.opacity(0.85), Palette.hold, Palette.hold]
            case .error: return [Palette.cutaway.opacity(0.85), Palette.cutaway, Palette.cutaway]
            default: return [Palette.canopy.opacity(0.75), Palette.canopy, Palette.focus]
            }
        }
        public static func body(for s: BuddyState) -> LinearGradient {
            LinearGradient(colors: colors(for: s), startPoint: .topLeading, endPoint: .bottomTrailing)
        }
        /// Site surfaces behind the demo and onboarding art.
        public static let altitude = LinearGradient(
            colors: Palette.Values.artBand.map(\.color),
            startPoint: .top, endPoint: .bottom)
    }

    public enum Typography {
        public static let display = Font.system(size: 26, weight: .regular, design: .serif)
        public static let title = Font.system(size: 20, weight: .regular, design: .serif)
        public static let headline = Font.system(size: 13, weight: .semibold)
        public static let body = Font.system(size: 13)
        public static let bubble = Font.system(size: 13.5, weight: .medium)
        public static let label = Font.system(size: 11, weight: .medium)
        public static let eyebrow = Font.system(size: 10.5, weight: .medium, design: .monospaced)
        public static let callout = Font.system(size: 12)
        public static let caption = Font.system(size: 11, weight: .medium)
        public static let mono = Font.system(size: 11, design: .monospaced)
        public static let monoStrong = Font.system(size: 11, weight: .semibold, design: .monospaced)
    }

    public enum Radius {
        public static let bubble: CGFloat = 14, popover: CGFloat = 0, window: CGFloat = 0, card: CGFloat = 0
        public static let field: CGFloat = 0, button: CGFloat = 0, segment: CGFloat = 0, keycap: CGFloat = 0
    }

    public enum Space {
        public static let s4: CGFloat = 4, s6: CGFloat = 6, s8: CGFloat = 8, s12: CGFloat = 12
        public static let s16: CGFloat = 16, s20: CGFloat = 20, s24: CGFloat = 24, s32: CGFloat = 32
        public static let popoverPadding: CGFloat = 14
    }

    public enum Motion {
        public static var reduce: Bool { NSWorkspace.shared.accessibilityDisplayShouldReduceMotion }
        static func spring(_ r: Double, _ d: Double) -> Animation {
            reduce ? .easeOut(duration: 0.2) : .spring(response: r, dampingFraction: d)
        }
        public static var snappy: Animation { spring(0.28, 0.82) }
        public static var buddy: Animation { spring(0.42, 0.72) }
        public static var soft: Animation { spring(0.55, 0.90) }
        public static var pop: Animation { spring(0.32, 0.60) }
    }

    public enum Duration {
        public static let micro = 0.12, fast = 0.18, base = 0.24, slow = 0.40
    }

    public enum Buddy {
        public static let size: CGFloat = 28
        public static let tip = CGPoint(x: 3, y: 3)
        public static let tipToCenter = CGSize(width: 13, height: 13)
        public static let restOffset = CGSize(width: 24, height: 20)
        public static let breathPeriod: Double = 3.6
        public static func flightDuration(_ d: CGFloat) -> Double { min(max(Double(d) / 900, 0.55), 1.2) / speed.factor }

        /// How fast the companion glides to a target (Settings > Drawings).
        public enum Speed: String, CaseIterable, Sendable {
            case slow, normal, fast
            public var factor: Double { self == .slow ? 0.65 : self == .fast ? 1.6 : 1 }
        }
        nonisolated(unsafe) public static var speed: Speed = .normal
        public static func arcLift(_ d: CGFloat) -> CGFloat { min(d * 0.22, 110) }
        public static let trailSamples = 12
        public static let trailStep: Double = 0.022
        public static let maxTilt: Double = 40
        public static let pillGap: CGFloat = 22
    }

    public enum Accessibility {
        public static var increaseContrast: Bool { NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast }
        public static var reduceTransparency: Bool { NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency }
    }
}

/// What the companion shows. One mapping from protocol labels, in one place.
/// The state → cursor-face table lives in `CursorSprite.face(for:)`.
public enum BuddyState: String, CaseIterable, Sendable {
    case idle, listening, thinking, working, waiting, paused, error, done

    public init(label: String) {
        switch label {
        case "Listening": self = .listening
        case "Thinking": self = .thinking
        case "Working": self = .working
        case "Paused": self = .paused
        case "Waiting for you": self = .waiting
        default: self = .idle
        }
    }

    public var word: String {
        switch self {
        case .idle: return ""
        case .listening: return "Listening"
        case .thinking: return "Thinking"
        case .working: return "Working"
        case .waiting: return "Waiting for you"
        case .paused: return "Paused"
        case .error: return "Error"
        case .done: return "Done"
        }
    }

    public var dot: Color {
        switch self {
        case .waiting, .paused: return Theme.Palette.hold
        case .error: return Theme.Palette.cutaway
        case .done: return Theme.Palette.landed
        default: return Theme.Palette.canopy
        }
    }
}

extension NSColor {
    convenience init(hex: UInt32, alpha: CGFloat = 1) {
        self.init(srgbRed: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
                  blue: CGFloat(hex & 0xFF) / 255, alpha: alpha)
    }
}

public struct FloatingSurface<S: Shape>: ViewModifier {
    let shape: S
    public func body(content: Content) -> some View {
        content
            .background(shape.fill(Theme.Palette.surface))
            .overlay(shape.stroke(Theme.Palette.hairlineStrong, lineWidth: 1))
    }
}

extension View {
    public func floatingSurface<S: Shape>(_ shape: S) -> some View {
        modifier(FloatingSurface(shape: shape))
    }
}
