import AppKit
import RashyClient
import SwiftUI

private func splashColor(_ hex: UInt32, alpha: Double = 1) -> Color {
    Color(.sRGB, red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255,
          blue: Double(hex & 0xFF) / 255, opacity: alpha)
}

/// Deep neutral space for the splash backdrop: just stars over near-black.
enum SplashPalette {
    static let space = splashColor(0x08090B)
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

/// Full-bleed backdrop: deep neutral dark and the twinkling white starfield only.
struct SplashBackdropView: View {
    let look: SplashLook

    var body: some View {
        Canvas { context, size in draw(&context, size: size) }
            .accessibilityHidden(true)
    }

    private func draw(_ context: inout GraphicsContext, size: CGSize) {
        let rect = CGRect(origin: .zero, size: size)
        context.fill(Path(rect), with: .color(SplashPalette.space))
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

/// The splash's logo: the user-supplied Lufy pixel sprite from the cursor
/// pack (arms-up full-body pose, `ani1155`), drawn through the same
/// `CursorAssets` / `CursorSprite` originals the companion uses.
enum SplashLuffy {
    static let character: CursorCharacter = .luffy
    static let face: CursorFace = .thinking
    static let nativeSide: CGFloat = 32

    /// Frame 0 while the intro plays, then the companion's two-frame cycle on
    /// the settled lockup. Reduce Motion holds frame 0.
    static func frameIndex(at time: Double, reduceMotion: Bool, isFinal: Bool) -> Int {
        CursorSprite.frameIndex(for: face, at: time, reduceMotion: reduceMotion || !isFinal, character: character)
    }

    static func image(frame: Int) -> CGImage? {
        CursorAssets.cgImage(character: character, face: face, frame: frame)
    }
}

/// Luffy as the arrival mark: nearest-neighbour pixel art on whole 32 pt
/// multiples (so Retina stays crisp), scaling up in integer steps and
/// floating into the lockup slot over the starfield.
struct SplashLuffyMark: View {
    let reveal: Double
    let progress: Double
    let time: Double
    let reduceMotion: Bool
    let isFinal: Bool
    let scale: Int

    var body: some View {
        let safeScale = max(scale, 1)
        let finalSide = CGFloat(safeScale) * SplashLuffy.nativeSide
        let firstStep = max(1, safeScale / 2)
        let flight = min(max(progress, 0), 1)
        let step = firstStep + Int((Double(safeScale - firstStep) * flight).rounded())
        let side = CGFloat(min(max(step, firstStep), safeScale)) * SplashLuffy.nativeSide
        let appear = min(max(reveal, 0), 1)
        let frame = SplashLuffy.frameIndex(at: time, reduceMotion: reduceMotion, isFinal: isFinal)
        Group {
            if let image = SplashLuffy.image(frame: frame) {
                Image(decorative: image, scale: 1)
                    .interpolation(.none)
                    .resizable()
                    .frame(width: side, height: side)
            } else {
                Color.clear.frame(width: side, height: side)
            }
        }
        .frame(width: finalSide, height: finalSide)
        .opacity(appear)
        .accessibilityHidden(true)
    }
}

struct SplashLayout {
    let size: CGSize
    let compact: Bool
    let k: CGFloat
    let mark: CGSize
    let markScale: Int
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
        let targetScale = Int(((compact ? 4.5 : 6.0) * Double(k)).rounded())
        markScale = max(compact ? 4 : 5, targetScale)
        let side = CGFloat(32 * markScale)
        mark = CGSize(width: side, height: side)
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
    var spriteTime: Double? = nil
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
        let flight = CGFloat(look.logoProgress)
        let drift = 1 - flight
        let mark = SplashLuffyMark(reveal: look.logoReveal, progress: look.logoProgress,
                                   time: spriteTime ?? look.time, reduceMotion: reduceMotion,
                                   isFinal: look.isFinal, scale: layout.markScale)
            .frame(width: layout.mark.width, height: layout.mark.height)
            .offset(x: (layout.compact ? 18 : 42) * layout.k * drift, y: -30 * layout.k * drift)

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
            if reduce {
                stage(look: model.timeline.finalLook(), reduce: true, spriteTime: 0)
                    .frame(width: geo.size.width, height: geo.size.height)
            } else if model.isSettled {
                TimelineView(.animation(minimumInterval: 1.0 / 12, paused: false)) { context in
                    stage(look: model.timeline.finalLook(time: model.timeline.total), reduce: false,
                          spriteTime: max(0, context.date.timeIntervalSince(model.startedAt)))
                        .frame(width: geo.size.width, height: geo.size.height)
                }
            } else {
                TimelineView(.animation(minimumInterval: 1.0 / 60, paused: false)) { context in
                    stage(look: model.look(at: context.date), reduce: false,
                          spriteTime: max(0, context.date.timeIntervalSince(model.startedAt)))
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

    private func stage(look: SplashLook, reduce: Bool, spriteTime: Double? = nil) -> LaunchSplashStage {
        LaunchSplashStage(look: look, focused: model.focused, pressed: model.pressed, reduceMotion: reduce,
                          spriteTime: spriteTime,
                          onContinue: { model.activate(.continueButton) },
                          onSkip: { model.skip() },
                          onPressChange: { control, down in
                              if down { model.pointerDown(control) } else { model.pointerCancelled() }
                          },
                          onBackgroundTap: { model.backgroundTap() })
    }
}
