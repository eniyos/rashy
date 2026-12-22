import AppKit
import RashyClient
import SwiftUI

private func splashColor(_ hex: UInt32, alpha: Double = 1) -> Color {
    Color(.sRGB, red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255,
          blue: Double(hex & 0xFF) / 255, opacity: alpha)
}

/// Cosmic colours for the splash: Rashy's sage and copper against deep space.
enum SplashPalette {
    static let space = splashColor(0x080B10)
    static let slate = splashColor(0x1E232C)
    static let slateDeep = splashColor(0x11151C)
    static let ink = Color.white
    static let sage = splashColor(0x78A58F)
    static let sageLight = splashColor(0xCFE4D7)
    static let cool = splashColor(0x6BAEB3)
    static let copper = splashColor(0xEB653F)
    static let gold = splashColor(0xF2D7AE)
}

/// Procedural nebula painted once into a texture, then drifted behind the
/// vector starfield. Original artwork built from Rashy's palette.
enum SplashNebulaTexture {
    static let image: CGImage? = make()

    private struct Blob {
        let x: Double, y: Double, radius: Double
        let scaleX: Double, scaleY: Double, degrees: Double
        let color: (Double, Double, Double), alpha: Double
    }

    private static let lit: [Blob] = [
        Blob(x: 0.15, y: 0.43, radius: 0.66, scaleX: 1.00, scaleY: 1.32, degrees: -26, color: (0.08, 0.43, 0.49), alpha: 0.62),
        Blob(x: 0.30, y: 0.24, radius: 0.46, scaleX: 1.26, scaleY: 0.80, degrees: 12, color: (0.18, 0.56, 0.63), alpha: 0.44),
        Blob(x: 0.40, y: 0.71, radius: 0.52, scaleX: 0.94, scaleY: 1.24, degrees: -10, color: (0.34, 0.62, 0.49), alpha: 0.52),
        Blob(x: 0.64, y: 0.25, radius: 0.52, scaleX: 1.12, scaleY: 0.90, degrees: 24, color: (0.79, 0.35, 0.16), alpha: 0.58),
        Blob(x: 0.85, y: 0.46, radius: 0.46, scaleX: 0.98, scaleY: 1.28, degrees: -30, color: (0.87, 0.45, 0.20), alpha: 0.48),
        Blob(x: 0.77, y: 0.79, radius: 0.42, scaleX: 1.24, scaleY: 0.86, degrees: 8, color: (0.93, 0.76, 0.52), alpha: 0.42),
        Blob(x: 0.52, y: 0.09, radius: 0.54, scaleX: 1.30, scaleY: 0.72, degrees: 4, color: (0.10, 0.24, 0.49), alpha: 0.46),
        Blob(x: 0.06, y: 0.79, radius: 0.38, scaleX: 1.16, scaleY: 0.90, degrees: 18, color: (0.76, 0.33, 0.18), alpha: 0.44),
        Blob(x: 0.57, y: 0.57, radius: 0.32, scaleX: 0.90, scaleY: 1.12, degrees: 22, color: (0.64, 0.86, 0.75), alpha: 0.28),
        Blob(x: 0.70, y: 0.18, radius: 0.34, scaleX: 1.55, scaleY: 0.45, degrees: -18, color: (0.92, 0.55, 0.28), alpha: 0.36),
        Blob(x: 0.22, y: 0.62, radius: 0.38, scaleX: 1.60, scaleY: 0.42, degrees: 32, color: (0.26, 0.70, 0.70), alpha: 0.30),
    ]

    private static let dust: [Blob] = [
        Blob(x: 0.27, y: 0.52, radius: 0.52, scaleX: 0.62, scaleY: 1.55, degrees: -38, color: (0.01, 0.02, 0.03), alpha: 0.88),
        Blob(x: 0.51, y: 0.42, radius: 0.56, scaleX: 0.58, scaleY: 1.48, degrees: 24, color: (0.01, 0.02, 0.03), alpha: 0.86),
        Blob(x: 0.73, y: 0.61, radius: 0.46, scaleX: 0.68, scaleY: 1.52, degrees: -16, color: (0.01, 0.02, 0.03), alpha: 0.82),
        Blob(x: 0.92, y: 0.26, radius: 0.38, scaleX: 0.64, scaleY: 1.40, degrees: -42, color: (0.01, 0.02, 0.03), alpha: 0.74),
        Blob(x: 0.08, y: 0.18, radius: 0.36, scaleX: 0.70, scaleY: 1.35, degrees: 34, color: (0.01, 0.02, 0.03), alpha: 0.68),
    ]

    private static let highlights: [Blob] = [
        Blob(x: 0.22, y: 0.40, radius: 0.26, scaleX: 1.12, scaleY: 0.82, degrees: -22, color: (0.34, 0.82, 0.88), alpha: 0.54),
        Blob(x: 0.67, y: 0.32, radius: 0.24, scaleX: 1.22, scaleY: 0.76, degrees: 18, color: (1.00, 0.62, 0.30), alpha: 0.58),
        Blob(x: 0.81, y: 0.67, radius: 0.22, scaleX: 1.00, scaleY: 1.12, degrees: -10, color: (1.00, 0.88, 0.62), alpha: 0.46),
        Blob(x: 0.42, y: 0.65, radius: 0.24, scaleX: 1.36, scaleY: 0.60, degrees: 26, color: (0.58, 0.92, 0.72), alpha: 0.34),
        Blob(x: 0.10, y: 0.72, radius: 0.20, scaleX: 1.18, scaleY: 0.78, degrees: 12, color: (0.96, 0.46, 0.24), alpha: 0.40),
    ]

    private static func make() -> CGImage? {
        let w = 900, h = 600
        let space = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
        guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                                  space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        ctx.clear(CGRect(x: 0, y: 0, width: w, height: h))
        for blob in lit { draw(blob, in: ctx, width: w, height: h, blend: .plusLighter) }
        for blob in dust { draw(blob, in: ctx, width: w, height: h, blend: .normal) }
        for blob in highlights { draw(blob, in: ctx, width: w, height: h, blend: .plusLighter) }
        return ctx.makeImage()
    }

    private static func draw(_ blob: Blob, in ctx: CGContext, width: Int, height: Int, blend: CGBlendMode) {
        let r = blob.color.0, g = blob.color.1, b = blob.color.2, a = blob.alpha
        let colors = [
            CGColor(srgbRed: r, green: g, blue: b, alpha: a),
            CGColor(srgbRed: r, green: g, blue: b, alpha: a * 0.66),
            CGColor(srgbRed: r, green: g, blue: b, alpha: a * 0.24),
            CGColor(srgbRed: r, green: g, blue: b, alpha: 0),
        ]
        guard let gradient = CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB(),
                                        colors: colors as CFArray, locations: [0, 0.34, 0.70, 1]) else { return }
        let cx = blob.x * Double(width)
        let cy = (1 - blob.y) * Double(height)
        let radius = blob.radius * Double(height)
        ctx.saveGState()
        ctx.setBlendMode(blend)
        ctx.translateBy(x: cx, y: cy)
        ctx.rotate(by: blob.degrees * .pi / 180)
        ctx.scaleBy(x: blob.scaleX, y: blob.scaleY)
        ctx.drawRadialGradient(gradient, startCenter: .zero, startRadius: 0, endCenter: .zero, endRadius: radius, options: [])
        ctx.restoreGState()
    }
}

private struct SplashStar {
    let x: Double, y: Double, radius: Double, alpha: Double, phase: Double, glint: Bool
}

private enum SplashStars {
    static let all: [SplashStar] = {
        var seed: UInt64 = 0x5A17_C0DE
        func next() -> Double {
            seed = seed &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
            return Double((seed >> 33) & 0xFF_FFFF) / Double(0xFF_FFFF)
        }
        return (0..<230).map { i in
            let bright = next()
            return SplashStar(x: next(), y: next(), radius: 0.55 + pow(next(), 2.2) * 1.55,
                              alpha: 0.22 + bright * 0.72, phase: next() * 6.283, glint: i % 29 == 7)
        }
    }()
}

/// Full-bleed cosmic backdrop: deep space, the lifted slate finish, nebula and stars.
struct SplashBackdropView: View {
    let look: SplashLook

    var body: some View {
        Canvas { context, size in draw(&context, size: size) }
            .accessibilityHidden(true)
    }

    private func draw(_ context: inout GraphicsContext, size: CGSize) {
        let w = size.width, h = size.height
        let rect = CGRect(origin: .zero, size: size)
        context.fill(Path(rect), with: .color(SplashPalette.space))

        if look.backdropLift > 0.001 {
            context.drawLayer { layer in
                layer.opacity = look.backdropLift
                let center = CGPoint(x: w * 0.5, y: h * 0.45)
                let radius = max(w, h) * 0.85
                let gradient = Gradient(stops: [
                    .init(color: SplashPalette.slate, location: 0),
                    .init(color: SplashPalette.slateDeep, location: 0.62),
                    .init(color: SplashPalette.space, location: 1),
                ])
                layer.fill(Path(rect), with: .radialGradient(gradient, center: center, startRadius: 0, endRadius: radius))
            }
        }

        if look.nebulaOpacity > 0.001, let texture = SplashNebulaTexture.image {
            context.drawLayer { layer in
                layer.opacity = look.nebulaOpacity
                let d = look.nebulaDrift
                let texW: CGFloat = 900, texH: CGFloat = 600
                let cover = max(w / texW, h / texH) * 1.12
                let scale = cover * (1.0 + 0.20 * d)
                let center = CGPoint(x: w * (0.5 + 0.028 * (d - 0.5) + 0.012 * sin(d * 3.0)),
                                     y: h * (0.48 - 0.030 * (d - 0.5) + 0.020 * sin(d * 2.3 + 1.1)))
                layer.translateBy(x: center.x, y: center.y)
                layer.rotate(by: .radians((d - 0.5) * 0.15))
                layer.scaleBy(x: scale, y: scale)
                layer.draw(Image(decorative: texture, scale: 1),
                           in: CGRect(x: -texW / 2, y: -texH / 2, width: texW, height: texH))
            }
        }

        // Soft top and bottom scrims keep the hint and controls readable over the nebula.
        let topScrim = Gradient(colors: [Color.black.opacity(0.46), Color.black.opacity(0)])
        context.fill(Path(CGRect(x: 0, y: 0, width: w, height: h * 0.15)),
                     with: .linearGradient(topScrim, startPoint: .zero, endPoint: CGPoint(x: 0, y: h * 0.15)))
        let bottomScrim = Gradient(colors: [Color.black.opacity(0), Color.black.opacity(0.42)])
        context.fill(Path(CGRect(x: 0, y: h * 0.78, width: w, height: h * 0.22)),
                     with: .linearGradient(bottomScrim, startPoint: CGPoint(x: 0, y: h * 0.78), endPoint: CGPoint(x: 0, y: h)))

        drawStars(&context, size: size)
    }

    private func drawStars(_ context: inout GraphicsContext, size: CGSize) {
        let w = size.width, h = size.height
        let t = look.time
        let scale = min(max(min(w, h) / 640, 0.75), 1.7)
        let starAlpha = min(max(look.starOpacity, 0), 1)
        for star in SplashStars.all {
            let twinkle = 0.72 + 0.28 * sin(t * 1.7 + star.phase)
            let alpha = star.alpha * starAlpha * twinkle
            if alpha < 0.012 { continue }
            let r = star.radius * scale
            let x = star.x * w, y = star.y * h
            context.fill(Path(ellipseIn: CGRect(x: x - r, y: y - r, width: r * 2, height: r * 2)),
                         with: .color(Color.white.opacity(alpha)))
            if star.glint, alpha > 0.3 {
                let arm = r * 4.8
                var cross = Path()
                cross.move(to: CGPoint(x: x - arm, y: y))
                cross.addLine(to: CGPoint(x: x + arm, y: y))
                cross.move(to: CGPoint(x: x, y: y - arm))
                cross.addLine(to: CGPoint(x: x, y: y + arm))
                context.stroke(cross, with: .color(Color.white.opacity(alpha * 0.30)), lineWidth: 0.8)
            }
        }
    }
}

/// Rashy's comet: a white head trailing three tapered sage and copper ribbons,
/// with small stars around it. Drawn in a 220 × 180 box so it scales cleanly.
struct RashyCometMark: View {
    let head: Double
    let tail: Double

    var body: some View {
        Canvas { context, size in
            guard head > 0.001 else { return }
            let s = min(size.width / 220, size.height / 180)
            context.translateBy(x: (size.width - 220 * s) / 2, y: (size.height - 180 * s) / 2)
            context.scaleBy(x: s, y: s)
            draw(&context)
        }
        .accessibilityHidden(true)
    }

    private struct Curve {
        let p0: CGPoint, c1: CGPoint, c2: CGPoint, p3: CGPoint

        func point(_ t: Double) -> CGPoint {
            let u = 1 - t
            let a = u * u * u, b = 3 * u * u * t, c = 3 * u * t * t, d = t * t * t
            return CGPoint(x: a * Double(p0.x) + b * Double(c1.x) + c * Double(c2.x) + d * Double(p3.x),
                           y: a * Double(p0.y) + b * Double(c1.y) + c * Double(c2.y) + d * Double(p3.y))
        }

        func tangent(_ t: Double) -> CGPoint {
            let u = 1 - t
            let a = 3 * u * u, b = 6 * u * t, c = 3 * t * t
            return CGPoint(x: a * Double(c1.x - p0.x) + b * Double(c2.x - c1.x) + c * Double(p3.x - c2.x),
                           y: a * Double(c1.y - p0.y) + b * Double(c2.y - c1.y) + c * Double(p3.y - c2.y))
        }
    }

    private func draw(_ context: inout GraphicsContext) {
        let h = min(max(head, 0), 1)
        let t = min(max(tail, 0), 1)

        // Soft halo behind the head.
        let headCenter = CGPoint(x: 146, y: 56)
        let haloRadius = (58 + 20 * h)
        let halo = Gradient(stops: [
            .init(color: SplashPalette.sageLight.opacity(0.26 * h), location: 0),
            .init(color: SplashPalette.sage.opacity(0.13 * h), location: 0.48),
            .init(color: SplashPalette.sage.opacity(0), location: 1),
        ])
        context.fill(Path(ellipseIn: CGRect(x: headCenter.x - haloRadius, y: headCenter.y - haloRadius,
                                            width: haloRadius * 2, height: haloRadius * 2)),
                     with: .radialGradient(halo, center: headCenter, startRadius: 0, endRadius: haloRadius))

        let copper = Curve(p0: CGPoint(x: 150, y: 74), c1: CGPoint(x: 130, y: 108),
                           c2: CGPoint(x: 114, y: 136), p3: CGPoint(x: 96, y: 170))
        drawRibbon(&context, curve: copper, length: t * 0.78, width: 10,
                   from: splashColor(0xEB653F), to: splashColor(0xB8533A), opacity: 0.88)

        let upper = Curve(p0: CGPoint(x: 134, y: 50), c1: CGPoint(x: 96, y: 58),
                          c2: CGPoint(x: 58, y: 76), p3: CGPoint(x: 22, y: 104))
        drawRibbon(&context, curve: upper, length: t * 0.90, width: 12,
                   from: splashColor(0x8FC1BA), to: splashColor(0x4E8E97), opacity: 0.90)

        let main = Curve(p0: CGPoint(x: 138, y: 68), c1: CGPoint(x: 100, y: 84),
                         c2: CGPoint(x: 66, y: 112), p3: CGPoint(x: 30, y: 156))
        drawRibbon(&context, curve: main, length: t, width: 21,
                   from: splashColor(0xFFFFFF), to: SplashPalette.sage, opacity: 1)

        // The head.
        let radius = 18 * h
        if radius > 0.05 {
            let headRect = CGRect(x: headCenter.x - radius, y: headCenter.y - radius, width: radius * 2, height: radius * 2)
            let headGradient = Gradient(colors: [Color.white, splashColor(0xF2F8F4)])
            context.fill(Path(ellipseIn: headRect), with: .linearGradient(headGradient,
                                                                         startPoint: CGPoint(x: headCenter.x - radius, y: headCenter.y - radius),
                                                                         endPoint: CGPoint(x: headCenter.x + radius, y: headCenter.y + radius)))
        }

        // Small originals sparks around the comet.
        drawSpark(&context, at: CGPoint(x: 180, y: 30), radius: 6.4 * h, opacity: 0.92 * h)
        drawSpark(&context, at: CGPoint(x: 192, y: 86), radius: 4.0 * h, opacity: 0.62 * h)
        drawSpark(&context, at: CGPoint(x: 116, y: 32), radius: 3.2 * h, opacity: 0.52 * h)
    }

    private func drawRibbon(_ context: inout GraphicsContext, curve: Curve, length: Double, width: Double,
                            from: Color, to: Color, opacity: Double) {
        let span = min(max(length, 0), 1)
        guard span > 0.004 else { return }
        let samples = 40
        var left: [CGPoint] = [], right: [CGPoint] = []
        left.reserveCapacity(samples + 1)
        right.reserveCapacity(samples + 1)
        for i in 0...samples {
            let n = Double(i) / Double(samples)
            let t = n * span
            let point = curve.point(t)
            let tangent = curve.tangent(t)
            let mag = max(0.0001, sqrt(Double(tangent.x * tangent.x + tangent.y * tangent.y)))
            let nx = -Double(tangent.y) / mag, ny = Double(tangent.x) / mag
            let half = width * 0.5 * pow(max(0, 1 - t), 0.86)
            left.append(CGPoint(x: Double(point.x) + nx * half, y: Double(point.y) + ny * half))
            right.append(CGPoint(x: Double(point.x) - nx * half, y: Double(point.y) - ny * half))
        }
        var path = Path()
        path.move(to: left[0])
        for p in left.dropFirst() { path.addLine(to: p) }
        for p in right.reversed() { path.addLine(to: p) }
        path.closeSubpath()
        let start = curve.p0, end = curve.p3
        let gradient = Gradient(colors: [from.opacity(opacity), from.opacity(opacity * 0.94), to.opacity(opacity)])
        context.fill(path, with: .linearGradient(gradient, startPoint: start, endPoint: end))
    }

    private func drawSpark(_ context: inout GraphicsContext, at center: CGPoint, radius: CGFloat, opacity: Double) {
        guard radius > 0.2, opacity > 0.01 else { return }
        let inner = radius * 0.24
        var path = Path()
        path.move(to: CGPoint(x: center.x, y: center.y - radius))
        path.addLine(to: CGPoint(x: center.x + inner, y: center.y - inner))
        path.addLine(to: CGPoint(x: center.x + radius, y: center.y))
        path.addLine(to: CGPoint(x: center.x + inner, y: center.y + inner))
        path.addLine(to: CGPoint(x: center.x, y: center.y + radius))
        path.addLine(to: CGPoint(x: center.x - inner, y: center.y + inner))
        path.addLine(to: CGPoint(x: center.x - radius, y: center.y))
        path.addLine(to: CGPoint(x: center.x - inner, y: center.y - inner))
        path.closeSubpath()
        context.fill(path, with: .color(Color.white.opacity(opacity)))
    }
}

struct SplashLayout {
    let size: CGSize
    let compact: Bool
    let k: CGFloat
    let mark: CGSize
    let wordmarkSize: CGFloat
    let taglineSize: CGFloat
    let sidePadding: CGFloat
    let controlPadding: CGFloat
    let topPadding: CGFloat
    let bottomPadding: CGFloat
    let lockupOffsetY: CGFloat
    let continueMinWidth: CGFloat

    init(size: CGSize) {
        self.size = size
        let ratio = size.width / max(size.height, 1)
        compact = size.width < 820 || ratio < 1.12
        let unit = compact ? min(size.width / 680, size.height / 520) : min(size.width / 1040, size.height / 640)
        k = min(max(unit, 0.62), 1.45)
        mark = compact ? CGSize(width: 150 * k, height: 123 * k) : CGSize(width: 216 * k, height: 177 * k)
        wordmarkSize = (compact ? 58 : 84) * k
        taglineSize = (compact ? 15 : 19) * k
        sidePadding = (compact ? 22 : 48) * k
        controlPadding = (compact ? 20 : 30) * k
        topPadding = (compact ? 16 : 22) * k
        bottomPadding = (compact ? 22 : 32) * k
        lockupOffsetY = compact ? -8 * k : -22 * k
        continueMinWidth = compact ? 170 : 218
    }
}

struct SplashPrimaryButtonStyle: ButtonStyle {
    let focused: Bool
    var forcePressed = false
    var reduceMotion = false
    var onPressChange: ((Bool) -> Void)?

    func makeBody(configuration: Configuration) -> some View {
        let down = configuration.isPressed || forcePressed
        return configuration.label
            .font(.system(size: 14, weight: .semibold)).tracking(0.04)
            .foregroundStyle(OB.actionText)
            .padding(.horizontal, 26)
            .frame(minHeight: 44)
            .background(Rectangle().fill(OB.action))
            .overlay(Rectangle().fill(Color.black.opacity(down ? 0.16 : 0)).allowsHitTesting(false))
            .overlay(Rectangle().strokeBorder(OB.focus, lineWidth: 1).allowsHitTesting(false))
            .overlay {
                if focused {
                    Rectangle().strokeBorder(OB.focus, lineWidth: 2)
                        .padding(-4)
                        .allowsHitTesting(false)
                }
            }
            .opacity(down ? 0.9 : 1)
            .scaleEffect(down ? 0.985 : 1)
            .contentShape(Rectangle())
            .animation(reduceMotion ? nil : .easeOut(duration: 0.10), value: down)
            .onChange(of: configuration.isPressed) { _, isDown in
                if !forcePressed { onPressChange?(isDown) }
            }
    }
}

struct SplashSkipButtonStyle: ButtonStyle {
    let focused: Bool
    var forcePressed = false
    var reduceMotion = false
    var onPressChange: ((Bool) -> Void)?

    func makeBody(configuration: Configuration) -> some View {
        let down = configuration.isPressed || forcePressed
        return configuration.label
            .font(.system(size: 14, weight: .medium)).tracking(0.02)
            .foregroundStyle(OB.ink2)
            .padding(.vertical, 8).padding(.horizontal, 10)
            .background(Rectangle().fill(down ? OB.ink.opacity(0.12) : Color.clear))
            .overlay {
                if focused {
                    Rectangle().strokeBorder(OB.focus, lineWidth: 2)
                        .padding(-1)
                        .allowsHitTesting(false)
                }
            }
            .opacity(down ? 0.66 : 1)
            .scaleEffect(down ? 0.98 : 1)
            .contentShape(Rectangle())
            .animation(reduceMotion ? nil : .easeOut(duration: 0.10), value: down)
            .onChange(of: configuration.isPressed) { _, isDown in
                if !forcePressed { onPressChange?(isDown) }
            }
    }
}

/// The splash visuals and controls at one instant. Live play wraps this in a
/// TimelineView; `--render-splash` draws it directly at chosen moments.
struct LaunchSplashStage: View {
    let look: SplashLook
    let focused: SplashControl?
    let pressed: SplashControl?
    let reduceMotion: Bool
    var onContinue: () -> Void = {}
    var onSkip: () -> Void = {}
    var onPressChange: (SplashControl, Bool) -> Void = { _, _ in }
    var onBackgroundTap: () -> Void = {}

    var body: some View {
        GeometryReader { geo in
            let size = geo.size
            let layout = SplashLayout(size: size)
            ZStack {
                SplashBackdropView(look: look)
                    .frame(width: size.width, height: size.height)
                    .contentShape(Rectangle())
                    .onTapGesture { onBackgroundTap() }
                lockup(layout: layout)
                controls(layout: layout)
            }
            .frame(width: size.width, height: size.height)
            .clipped()
        }
    }

    @ViewBuilder private func lockup(layout: SplashLayout) -> some View {
        let flight = CGFloat(look.cometProgress)
        let mark = RashyCometMark(head: look.cometHead, tail: look.cometTail)
            .frame(width: layout.mark.width, height: layout.mark.height)
            .scaleEffect(0.50 + 0.50 * flight)
            .rotationEffect(.degrees(-48 * (1 - flight)))
            .offset(x: 86 * layout.k * (1 - flight), y: -62 * layout.k * (1 - flight))
            .opacity(look.cometHead <= 0.001 ? 0 : 1)

        let words = VStack(alignment: layout.compact ? .center : .leading, spacing: 8 * layout.k) {
            Text("Rashy")
                .font(OB.display(layout.wordmarkSize, weight: .regular))
                .tracking(-layout.wordmarkSize * 0.018)
                .foregroundStyle(OB.ink)
                .obLabel("Rashy")
                .accessibilityAddTraits(.isHeader)
                .blur(radius: (1 - look.wordmark) * 16)
                .opacity(look.wordmark)
                .offset(y: (1 - look.wordmark) * 12 * layout.k)
            Text("Say it once. It runs the steps.")
                .font(.system(size: layout.taglineSize, weight: .regular))
                .tracking(0.3)
                .foregroundStyle(OB.ink2)
                .fixedSize(horizontal: false, vertical: true)
                .multilineTextAlignment(layout.compact ? .center : .leading)
                .obLabel("Say it once. It runs the steps.")
                .blur(radius: (1 - look.tagline) * 10)
                .opacity(look.tagline)
                .offset(y: (1 - look.tagline) * 8 * layout.k)
        }

        Group {
            if layout.compact {
                VStack(spacing: 12 * layout.k) {
                    mark
                    words
                }
            } else {
                HStack(alignment: .center, spacing: 38 * layout.k) {
                    mark
                    words
                }
            }
        }
        .allowsHitTesting(false)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .center)
        .offset(y: layout.lockupOffsetY)
        .padding(.horizontal, layout.sidePadding)
    }

    @ViewBuilder private func controls(layout: SplashLayout) -> some View {
        VStack(spacing: 0) {
            HStack(alignment: .center, spacing: 8 * layout.k) {
                if !look.isFinal {
                    Text(layout.compact ? "Click anywhere to skip ahead" : "Click anywhere to skip the intro")
                        .font(OB.mono(11, weight: .medium))
                        .tracking(0.4)
                        .foregroundStyle(OB.ink2.opacity(0.78))
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                }
                Spacer(minLength: 8)
                Button(action: onSkip) {
                    Text("Skip")
                }
                .buttonStyle(SplashSkipButtonStyle(focused: focused == .skip, forcePressed: pressed == .skip,
                                                   reduceMotion: reduceMotion,
                                                   onPressChange: { down in onPressChange(.skip, down) }))
                .obControl("Skip", hint: "Dismisses the splash without opening Rashy. Esc also skips.")
                OBKeycap(text: "Esc", small: true).accessibilityHidden(true)
            }
            .padding(.horizontal, layout.controlPadding)
            .padding(.top, layout.topPadding)
            Spacer(minLength: 0)
            Button(action: onContinue) {
                Text("Continue").frame(minWidth: layout.continueMinWidth)
            }
            .buttonStyle(SplashPrimaryButtonStyle(focused: focused == .continueButton,
                                                  forcePressed: pressed == .continueButton,
                                                  reduceMotion: reduceMotion,
                                                  onPressChange: { down in onPressChange(.continueButton, down) }))
            .obControl("Continue", hint: "Opens Rashy. Return also continues.")
            .opacity(0.82 + 0.18 * look.controls)
            .scaleEffect(0.985 + 0.015 * look.controls)
            .padding(.bottom, layout.bottomPadding)
        }
    }
}

/// The live splash window content: plays the sequence once, then rests on
/// the final layout until Continue, Skip or Esc.
struct LaunchSplashView: View {
    @ObservedObject var model: LaunchSplashModel
    @Environment(\.accessibilityReduceMotion) private var environmentReduce

    var body: some View {
        GeometryReader { geo in
            let reduce = model.reduceMotion || environmentReduce
            if reduce || model.isSettled {
                stage(look: model.timeline.finalLook(), reduce: reduce)
                    .frame(width: geo.size.width, height: geo.size.height)
            } else {
                TimelineView(.animation(minimumInterval: 1.0 / 60, paused: model.isSettled)) { context in
                    stage(look: model.look(at: context.date), reduce: false)
                        .frame(width: geo.size.width, height: geo.size.height)
                }
            }
        }
        .background(SplashPalette.space)
        .environment(\.colorScheme, .dark)
        .task {
            if model.reduceMotion {
                model.announceWhenVisible()
                return
            }
            let remaining = model.remaining(at: Date())
            if remaining > 0 {
                try? await Task.sleep(for: .seconds(remaining))
                if Task.isCancelled { return }
            }
            model.introDidFinish()
        }
    }

    private func stage(look: SplashLook, reduce: Bool) -> LaunchSplashStage {
        LaunchSplashStage(look: look, focused: model.focused, pressed: model.pressed, reduceMotion: reduce,
                          onContinue: { model.activate(.continueButton) },
                          onSkip: { model.skip() },
                          onPressChange: { control, down in
                              if down { model.pointerDown(control) } else { model.pointerCancelled() }
                          },
                          onBackgroundTap: { model.backgroundTap() })
    }
}
