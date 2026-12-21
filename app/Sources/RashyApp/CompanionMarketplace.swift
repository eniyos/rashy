import AppKit
import RashyClient
import SwiftUI

/// Settings > Companion: a marketplace for all five companions. The one in
/// use gets a featured, live-preview hero; every character has a card with
/// its three poses and an explicit action. Picking a card writes straight to
/// `AppState.companionCharacter`, so persistence and every drawing surface
/// follow the same path as the old General-row picker.
struct CompanionMarketplaceView: View {
    @ObservedObject var state: AppState
    var scrollToBottom = false

    var body: some View {
        GeometryReader { geo in
            ScrollViewReader { proxy in
                ScrollView(.vertical) {
                    VStack(alignment: .leading, spacing: 14) {
                        catalogHeader
                        CompanionHero(character: state.companionCharacter, wide: geo.size.width >= 470)
                        grid
                        Color.clear.frame(height: 1).id("marketplace-bottom")
                    }
                    .padding(.horizontal, 20)
                    .padding(.top, 6)
                    .padding(.bottom, 22)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .onAppear {
                    guard scrollToBottom else { return }
                    DispatchQueue.main.async {
                        proxy.scrollTo("marketplace-bottom", anchor: .bottom)
                    }
                }
            }
        }
        .background(P.surface)
    }

    private var catalogHeader: some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .bottom, spacing: 12) {
                headerTitle
                Spacer(minLength: 8)
                countChip
            }
            VStack(alignment: .leading, spacing: 8) {
                headerTitle
                countChip
            }
        }
        .accessibilityElement(children: .combine)
    }

    private var headerTitle: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text("MARKETPLACE").font(T.eyebrow).tracking(0.08).foregroundStyle(P.ink2)
            Text("Pick who rides along with your cursor.").font(T.body).foregroundStyle(P.ink)
        }
    }

    private var countChip: some View {
        Text("\(CursorCharacter.allCases.count) companions")
            .font(T.caption)
            .foregroundStyle(P.ink2)
            .padding(.horizontal, 8)
            .frame(height: 22)
            .background(Rectangle().fill(P.surfaceSunken))
            .overlay(Rectangle().strokeBorder(P.hairline, lineWidth: 1))
    }

    private var grid: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 206), spacing: 12, alignment: .top)], spacing: 12) {
            ForEach(CursorCharacter.allCases) { character in
                CompanionCard(
                    character: character,
                    inUse: state.companionCharacter == character,
                    use: { select(character) }
                )
            }
        }
    }

    private func select(_ character: CursorCharacter) {
        guard state.companionCharacter != character else { return }
        withAnimation(Theme.Motion.snappy) { state.companionCharacter = character }
        NSAccessibility.post(element: NSApp as Any, notification: .announcementRequested,
                             userInfo: [.announcement: "\(character.name) is now your companion",
                                        .priority: NSAccessibilityPriorityLevel.medium.rawValue])
    }
}

private struct CompanionHero: View {
    let character: CursorCharacter
    let wide: Bool

    var body: some View {
        let style = CompanionStyle(character)
        Group {
            if wide {
                HStack(alignment: .center, spacing: 16) {
                    stage(style)
                    info(style)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            } else {
                VStack(alignment: .leading, spacing: 12) {
                    stage(style)
                    info(style)
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            LinearGradient(colors: [style.accent.opacity(0.16), style.accent.opacity(0.05), P.elevated],
                           startPoint: .topLeading, endPoint: .bottomTrailing)
        )
        .overlay(Rectangle().strokeBorder(style.accent.opacity(0.55), lineWidth: 1).allowsHitTesting(false))
        .overlay(alignment: .leading) {
            Rectangle().fill(style.accent).frame(width: 3).allowsHitTesting(false)
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(character.name), featured and in use. \(character.theme). \(character.blurb)")
    }

    private func stage(_ style: CompanionStyle) -> some View {
        ZStack {
            CompanionStageBackdrop(style: style)
            CompanionCyclingSprite(character: character, scale: 3)
        }
        .frame(width: 120, height: 106)
        .overlay(Rectangle().strokeBorder(style.accent.opacity(0.35), lineWidth: 1))
        .accessibilityHidden(true)
    }

    private func info(_ style: CompanionStyle) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Label("In use", systemImage: "checkmark.circle.fill")
                    .font(T.label)
                    .foregroundStyle(P.onAction)
                    .padding(.horizontal, 7)
                    .frame(height: 22)
                    .background(Rectangle().fill(P.canopy))
                    .overlay(Rectangle().strokeBorder(P.focus, lineWidth: 1))
                ForEach(character.tags, id: \.self) { tag in
                    CompanionTag(text: tag)
                }
            }
            Text(character.name)
                .font(.system(size: 24, weight: .regular, design: .serif))
                .foregroundStyle(P.ink)
            Text(character.theme.uppercased())
                .font(T.eyebrow)
                .tracking(0.06)
                .foregroundStyle(style.accent)
            Text(character.blurb)
                .font(T.callout)
                .foregroundStyle(P.ink2)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 5) {
                Image(systemName: "sparkles")
                    .font(.system(size: 9.5, weight: .semibold))
                    .foregroundStyle(style.accent)
                Text("Live preview · used everywhere the companion appears.")
                    .font(.system(size: 10.5))
                    .foregroundStyle(P.ink3)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

private struct CompanionCard: View {
    let character: CursorCharacter
    let inUse: Bool
    let use: () -> Void

    var body: some View {
        let style = CompanionStyle(character)
        VStack(alignment: .leading, spacing: 0) {
            ZStack {
                CompanionStageBackdrop(style: style)
                CompanionPoseStrip(character: character)
            }
            .frame(maxWidth: .infinity)
            .frame(height: 88)
            .accessibilityHidden(true)
            Rectangle().fill(P.hairline).frame(height: 1)
            VStack(alignment: .leading, spacing: 5) {
                HStack(alignment: .center, spacing: 5) {
                    Text(character.name)
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(P.ink)
                        .accessibilityAddTraits(.isHeader)
                    if inUse {
                        ZStack {
                            Circle().fill(P.canopy).frame(width: 15, height: 15)
                            Image(systemName: "checkmark")
                                .font(.system(size: 8, weight: .bold))
                                .foregroundStyle(P.onAction)
                        }
                        .accessibilityHidden(true)
                    }
                    Spacer(minLength: 4)
                    ForEach(character.tags, id: \.self) { tag in
                        CompanionTag(text: tag)
                    }
                }
                Text(character.theme.uppercased())
                    .font(T.eyebrow)
                    .tracking(0.05)
                    .foregroundStyle(style.accent)
                    .lineLimit(1)
                Text(character.blurb)
                    .font(T.callout)
                    .foregroundStyle(P.ink2)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(minHeight: 45, alignment: .topLeading)
                action(style)
            }
            .padding(11)
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(P.elevated)
        .overlay(Rectangle().strokeBorder(inUse ? P.canopy : P.hairline, lineWidth: inUse ? 2 : 1).allowsHitTesting(false))
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder private func action(_ style: CompanionStyle) -> some View {
        if inUse {
            Label("In use", systemImage: "checkmark.circle.fill")
                .font(T.label)
                .foregroundStyle(P.onAction)
                .frame(maxWidth: .infinity, minHeight: 26)
                .background(Rectangle().fill(P.canopy))
                .overlay(Rectangle().strokeBorder(P.focus, lineWidth: 1))
                .accessibilityLabel("\(character.name) is in use")
        } else {
            Button(action: use) {
                Text("Use \(character.name)")
                    .frame(maxWidth: .infinity, minHeight: 26)
            }
            .buttonStyle(CompanionUseButtonStyle(accent: style.accent))
            .help("Use \(character.name)")
            .accessibilityLabel("Use \(character.name)")
            .accessibilityHint("Makes \(character.name) your companion. \(character.blurb)")
        }
    }
}

private struct CompanionUseButtonStyle: ButtonStyle {
    let accent: Color

    func makeBody(configuration: Configuration) -> some View {
        Face(configuration: configuration, accent: accent)
    }

    private struct Face: View {
        let configuration: Configuration
        let accent: Color
        @ViewState private var hovered = false

        var body: some View {
            configuration.label
                .font(T.label)
                .foregroundStyle(P.ink)
                .padding(.horizontal, 8)
                .frame(maxWidth: .infinity, minHeight: 26)
                .background(hovered ? accent.opacity(0.16) : P.elevated)
                .overlay(Rectangle().strokeBorder(hovered ? accent.opacity(0.8) : P.hairlineStrong, lineWidth: 1)
                    .allowsHitTesting(false))
                .overlay {
                    if configuration.isPressed {
                        Rectangle().fill(P.black.opacity(0.10)).allowsHitTesting(false)
                    }
                }
                .contentShape(Rectangle())
                .onHover { hovered = $0 }
        }
    }
}

private struct CompanionTag: View {
    let text: String

    var body: some View {
        Text(text.uppercased())
            .font(.system(size: 9.5, weight: .semibold, design: .monospaced))
            .tracking(0.04)
            .foregroundStyle(P.ink2)
            .padding(.horizontal, 5)
            .frame(height: 18)
            .background(Rectangle().fill(P.surfaceSunken))
            .overlay(Rectangle().strokeBorder(P.hairline, lineWidth: 1))
    }
}

private struct CompanionStageBackdrop: View {
    let style: CompanionStyle

    var body: some View {
        ZStack {
            LinearGradient(colors: [style.accent.opacity(0.18), style.accent.opacity(0.05), P.surfaceSunken],
                           startPoint: .topLeading, endPoint: .bottomTrailing)
            Canvas { context, size in
                let step: CGFloat = 10
                var y: CGFloat = step / 2
                while y < size.height {
                    var x: CGFloat = step / 2
                    while x < size.width {
                        let dot = CGRect(x: x - 0.75, y: y - 0.75, width: 1.5, height: 1.5)
                        context.fill(Path(dot), with: .color(style.accent.opacity(0.16)))
                        x += step
                    }
                    y += step
                }
            }
            RadialGradient(colors: [style.accent.opacity(0.20), .clear],
                            center: .center, startRadius: 2, endRadius: 82)
        }
    }
}

/// Three frames side by side (resting, acting, thinking) so every card shows
/// the whole character. Falls back to 1× if a card is ever too narrow.
private struct CompanionPoseStrip: View {
    let character: CursorCharacter

    private struct Pose: Identifiable {
        let state: BuddyState
        let label: String
        var id: String { label }
    }

    private static let poses = [
        Pose(state: .idle, label: "Rest"),
        Pose(state: .working, label: "Act"),
        Pose(state: .listening, label: "Think"),
    ]

    var body: some View {
        ViewThatFits(in: .horizontal) {
            strip(scale: 2)
            strip(scale: 1)
        }
        .accessibilityHidden(true)
    }

    private func strip(scale: CGFloat) -> some View {
        HStack(alignment: .bottom, spacing: scale == 2 ? 6 : 4) {
            ForEach(Self.poses) { pose in
                VStack(spacing: 2) {
                    CursorSpriteView(state: pose.state, time: 0, reduceMotion: true, character: character)
                        .scaleEffect(scale, anchor: .center)
                        .frame(width: CursorSprite.canvas.width * scale, height: CursorSprite.canvas.height * scale)
                    Text(pose.label)
                        .font(.system(size: 9, weight: .medium))
                        .foregroundStyle(P.ink3)
                }
            }
        }
        .padding(.horizontal, 4)
    }
}

/// The hero's live preview cycles resting → acting → thinking, two frames
/// each. Reduce Motion holds the first frame still.
private struct CompanionCyclingSprite: View {
    let character: CursorCharacter
    var scale: CGFloat = 3
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ViewState private var start = Date()

    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 12, paused: reduceMotion)) { context in
            let pose = pose(at: reduceMotion ? 0 : max(0, context.date.timeIntervalSince(start)))
            CursorSpriteView(state: pose.state, time: pose.time, reduceMotion: reduceMotion, character: character)
                .scaleEffect(scale, anchor: .center)
                .frame(width: CursorSprite.canvas.width * scale, height: CursorSprite.canvas.height * scale)
        }
        .accessibilityHidden(true)
    }

    private func pose(at t: Double) -> (state: BuddyState, time: Double) {
        let period = 3.6
        let m = t.truncatingRemainder(dividingBy: period)
        if m < 1.6 { return (.idle, m) }
        if m < 2.6 { return (.working, m - 1.6) }
        return (.listening, m - 2.6)
    }
}

private struct CompanionStyle {
    let accent: Color

    init(_ character: CursorCharacter) {
        switch character {
        case .luffy: accent = companionColor(0x8A5A12, 0xE8B45A)
        case .pip: accent = companionColor(0x0B7A78, 0x66DCCF)
        case .mochi: accent = companionColor(0xB83A6B, 0xF79AB8)
        case .fenn: accent = companionColor(0xB4530F, 0xF7A055)
        case .nori: accent = companionColor(0x4B4FC7, 0x9BA6FF)
        }
    }
}

private func companionColor(_ light: UInt32, _ dark: UInt32) -> Color {
    Color(nsColor: NSColor(name: nil) { app in
        let isDark = app.bestMatch(from: [.darkAqua, .vibrantDark, .accessibilityHighContrastDarkAqua]) != nil
        let hex = isDark ? dark : light
        return NSColor(srgbRed: CGFloat((hex >> 16) & 0xFF) / 255,
                       green: CGFloat((hex >> 8) & 0xFF) / 255,
                       blue: CGFloat(hex & 0xFF) / 255,
                       alpha: 1)
    })
}
