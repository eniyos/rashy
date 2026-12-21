import AppKit
import RashyCore
import ImageIO
import SwiftUI
import UniformTypeIdentifiers

private typealias P = Theme.Palette

/// Offscreen pictures of the drawing layer, for tests and the screenshot
/// tool (`rashy-client draw-shots`). Nothing on screen is read: the background is a
/// picture of FixtureApp that FixtureApp rendered itself.
/// A plain macOS window frame around FixtureApp's offscreen picture.
struct FixtureWindow: View {
    let image: CGImage?
    let scale: CGFloat
    let dark: Bool
    var body: some View {
        VStack(spacing: 0) {
            ZStack {
                HStack(spacing: 8) {
                    ForEach(P.windowDots, id: \.self) { c in
                        Circle().fill(c).frame(width: 12, height: 12)
                    }
                    Spacer()
                }
                .padding(.leading, 12)
                Text("FixtureApp").font(.system(size: 13, weight: .semibold)).foregroundStyle(P.ink)
            }
            .frame(width: 420, height: 28)
            .background(P.surfaceSunken)
            if let image {
                Image(decorative: image, scale: scale).resizable().frame(width: 420, height: 340)
            } else {
                Rectangle().fill(P.elevated).frame(width: 420, height: 340)
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(P.black.opacity(0.18), lineWidth: 0.5))
        .shadow(color: P.black.opacity(0.28), radius: 18, y: 10)
    }
}

public enum DrawShots {
    @MainActor
    public static func render<V: View>(_ view: V, size: CGSize, scale: CGFloat = 2) -> CGImage? {
        let r = ImageRenderer(content: view.frame(width: size.width, height: size.height))
        r.scale = scale
        r.isOpaque = false
        return r.cgImage
    }

    public static func writePNG(_ image: CGImage, to url: URL) throws {
        guard let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil) else {
            throw CocoaError(.fileWriteUnknown)
        }
        CGImageDestinationAddImage(dest, image, nil)
        guard CGImageDestinationFinalize(dest) else { throw CocoaError(.fileWriteUnknown) }
    }

    public static func loadPNG(_ url: URL) -> CGImage? {
        guard let src = CGImageSourceCreateWithURL(url as CFURL, nil) else { return nil }
        return CGImageSourceCreateImageAtIndex(src, 0, nil)
    }

    /// One screenshot: a desktop, the FixtureApp window (its own offscreen
    /// render) at `windowOrigin`, the drawings at `time`, and optionally the
    /// companion gliding (`flight`: from, to, progress) or resting at a point.
    public struct Scene {
        public var items: [DrawItem]
        public var time: Double
        public var hover: String?
        public var flight: (from: CGPoint, to: CGPoint, progress: Double)?
        public var companion: CGPoint?
        /// Which face the companion shows at `companion`/`flight`.
        public var companionState: BuddyState
        /// Which companion character is drawn at `companion`/`flight`.
        public var companionCharacter: CursorCharacter
        public var dark = false
        public init(items: [DrawItem], time: Double = 3, hover: String? = nil, flight: (from: CGPoint, to: CGPoint, progress: Double)? = nil,
                    companion: CGPoint? = nil, companionState: BuddyState = .working,
                    companionCharacter: CursorCharacter = .luffy, dark: Bool = false) {
            self.items = items
            self.time = time
            self.hover = hover
            self.flight = flight
            self.companion = companion
            self.companionState = companionState
            self.companionCharacter = companionCharacter
            self.dark = dark
        }
    }

    @MainActor
    public static func scene(_ s: Scene, fixture: CGImage?, size: CGSize, windowOrigin: CGPoint, scale: CGFloat = 2) -> CGImage? {
        let bounds = CGRect(origin: .zero, size: size)
        var tip: CGPoint?
        var trail: [(CGPoint, CGFloat, Double)] = []
        if let f = s.flight {
            let fl = Flight.plan(from: f.from, to: f.to, at: 0)
            let t = f.progress * fl.duration
            tip = fl.pose(at: t).point
            trail = fl.trail(at: t)
        } else if let c = s.companion {
            tip = c
        }
        let view = ZStack(alignment: .topLeading) {
            LinearGradient(colors: [P.surfaceSunken, P.surface],
                           startPoint: .topLeading, endPoint: .bottomTrailing)
            FixtureWindow(image: fixture, scale: scale, dark: s.dark)
                .offset(x: windowOrigin.x, y: windowOrigin.y)
            DrawLayerContent(items: s.items, time: s.time, bounds: bounds, hover: s.hover,
                             pointer: CGPoint(x: size.width - 40, y: 40), reduceMotion: false)
            if let tip {
                Canvas { ctx, _ in
                    for (p, d, a) in trail {
                        ctx.fill(Path(ellipseIn: CGRect(x: p.x - d / 2, y: p.y - d / 2, width: d, height: d)),
                                 with: .color(Theme.Palette.ink.opacity(a)))
                    }
                }
                let center = CursorSprite.center(for: s.companionState, hotspotAt: tip, character: s.companionCharacter)
                BuddyView(state: s.companionState, time: s.time, character: s.companionCharacter)
                    .position(x: center.x, y: center.y)
            }
        }
        .environment(\.colorScheme, s.dark ? .dark : .light)
        return render(view.frame(width: bounds.width, height: bounds.height), size: size, scale: scale)
    }

    /// Drawings at `time` over `background` (points = background pixels / scale).
    @MainActor
    public static func composite(_ items: [DrawItem], over background: CGImage?, size: CGSize, time: Double, scale: CGFloat = 2,
                                 hover: String? = nil, dark: Bool = false, reduceMotion: Bool = false) -> CGImage? {
        let bounds = CGRect(origin: .zero, size: size)
        let view = ZStack(alignment: .topLeading) {
            if let background {
                Image(decorative: background, scale: scale).resizable().frame(width: size.width, height: size.height)
            } else {
                Rectangle().fill(P.surface)
            }
            DrawLayerContent(items: items, time: time, bounds: bounds, hover: hover, pointer: CGPoint(x: size.width - 40, y: 40),
                             reduceMotion: reduceMotion)
        }
        .environment(\.colorScheme, dark ? .dark : .light)
        return render(view, size: size, scale: scale)
    }
}
