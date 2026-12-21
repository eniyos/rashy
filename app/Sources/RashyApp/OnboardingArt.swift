import AppKit
import RashyClient
import RashyCore
import SwiftUI

// Decorative art for the onboarding sky band.
// All of it is hidden from VoiceOver; every fact it shows is also in text.

private let paper = P.white
private let paperInk = P.onAction
private let paperInk2 = P.paperCaption
private let paperLine = P.paperBorder
private let sage = P.canopy

/// White chip on the sky, with an optional selected ring and check.
private struct SkyChip: View {
    let text: String
    var icon: String?
    var on = false
    var body: some View {
        HStack(spacing: 6) {
            if let icon { Image(systemName: icon).font(.system(size: 12, weight: .semibold)) }
            Text(text).font(.system(size: 13, weight: .semibold))
            if on { Image(systemName: "checkmark.circle.fill").font(.system(size: 12, weight: .bold)).foregroundStyle(sage) }
        }
        .foregroundStyle(paperInk)
        .padding(.horizontal, 13).frame(height: 32)
        .background(Rectangle().fill(paper.opacity(on ? 1 : 0.9)))
        .overlay(Rectangle().stroke(on ? sage : paperLine, lineWidth: on ? 2 : 1))
        .fixedSize()
    }
}

/// A small app window on the sky.
private struct MiniWindow<Content: View>: View {
    var width: CGFloat
    var height: CGFloat
    @ViewBuilder var content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 5) {
                ForEach(P.windowDots, id: \.self) {
                    Circle().fill($0).frame(width: 8, height: 8)
                }
            }
            .padding(.leading, 10).padding(.top, 9)
            content.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .frame(width: width, height: height)
        .background(Rectangle().fill(paper))
        .overlay(Rectangle().stroke(paperLine, lineWidth: 1))
    }
}

private func lines(_ widths: [CGFloat]) -> some View {
    VStack(alignment: .leading, spacing: 7) {
        ForEach(widths.indices, id: \.self) { i in Rectangle().fill(paperLine).frame(width: widths[i], height: 4) }
    }
}

struct ShareArt: View {
    let recipient: String
    let endpoint: String?
    let privateApp: String?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.onboardingStatic) private var isStatic
    @ViewState private var flowing = false

    var body: some View {
        HStack(spacing: 20) {
            VStack(alignment: .leading, spacing: 8) {
                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 4) {
                        ForEach(0..<3) { _ in Circle().fill(OB.ink2.opacity(0.5)).frame(width: 4, height: 4) }
                    }
                    HStack(spacing: 6) {
                        Rectangle().fill(OB.ink2.opacity(0.18)).frame(width: 26, height: 20)
                        VStack(alignment: .leading, spacing: 4) {
                            ForEach([42, 58, 30], id: \.self) { width in
                                Rectangle().fill(OB.ink2.opacity(0.35)).frame(width: CGFloat(width), height: 2)
                            }
                        }
                    }
                }
                .padding(8).frame(width: 120, alignment: .leading)
                .background(OB.cardOn).overlay(Rectangle().strokeBorder(OB.line))
                Text(privateApp.map { "Only \($0)" } ?? "Your screen")
                    .font(.system(size: 13, weight: .medium)).foregroundStyle(OB.ink2)
            }
            .accessibilityHidden(true)
            HStack(spacing: 6) {
                ForEach(0..<5) { index in
                    Circle().fill(OB.ok).opacity(index == (flowing ? 4 : 0) ? 1 : 0.42).frame(width: 4, height: 4)
                }
                Image(systemName: "arrowtriangle.right.fill").font(.system(size: 10)).foregroundStyle(OB.ok)
            }
            .accessibilityHidden(true)
            .onAppear {
                if !reduceMotion && !isStatic { withAnimation(.easeOut(duration: 0.7)) { flowing = true } }
            }
            if let endpoint {
                Button {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(endpoint, forType: .string)
                    AccessibilityNotification.Announcement("Endpoint copied.").post()
                } label: { chip }
                .buttonStyle(OBFocusButton())
                .help(endpoint)
                .obControl("Copy endpoint for \(recipient)", hint: endpoint)
            } else { chip }
        }
        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
        .background(OB.card).overlay(Rectangle().strokeBorder(OB.line))
    }

    var chip: some View {
        Label(recipient, systemImage: endpoint == nil ? "point.3.connected.trianglepath.dotted" : "document.on.document")
            .font(OB.mono(13, weight: .semibold)).foregroundStyle(OB.ink)
            .padding(8).background(OB.cardOn).overlay(Rectangle().strokeBorder(OB.line))
    }
}

struct PermissionsArt: View {
    let granted: [Bool]
    var body: some View {
        HStack(spacing: 26) {
            tile("hand.tap.fill", "Act", granted[0])
            tile("rectangle.dashed.badge.record", "See", granted[1])
            tile("mic.fill", "Hear", granted[2])
        }
        .environment(\.colorScheme, .light)
    }

    func tile(_ icon: String, _ word: String, _ on: Bool) -> some View {
        VStack(spacing: 8) {
            Image(systemName: icon).font(.system(size: 30, weight: .semibold)).foregroundStyle(paperInk)
                .frame(width: 78, height: 78)
                .background(RoundedRectangle(cornerRadius: 20).fill(paper))
                .overlay(alignment: .topTrailing) {
                    Image(systemName: on ? "checkmark.circle.fill" : "circle.dashed")
                        .font(.system(size: 20, weight: .bold))
                        .foregroundStyle(on ? P.onAction : paperInk2)
                        .background(Circle().fill(paper))
                        .offset(x: 7, y: -7)
                }
            Text(word).font(.system(size: 13, weight: .bold)).foregroundStyle(paperInk)
                .padding(.horizontal, 9).frame(height: 22).background(Rectangle().fill(paper.opacity(0.9)))
        }
    }
}

/// The practice directory with the companion doing the search (first try).
struct PracticeStage: View {
    let phase: GuidePhase
    var character: CursorCharacter = .luffy

    // Stage coordinates (720 x 168): the card's search field and button
    // (header 14 + 17, gap 10, field 28 high).
    static let card = CGRect(x: 150, y: 22, width: 380, height: 126)
    static let field = CGPoint(x: 150 + 16 + 150, y: 22 + 14 + 17 + 10 + 14)
    /// Near the button's right edge, so the Drop does not hide its label.
    static let search = CGPoint(x: 150 + 16 + 230 + 8 + 66, y: 22 + 14 + 17 + 10 + 20)
    static let rest = CGPoint(x: 574, y: 90)
    /// The thinking face rests below the "Search the directory for Jev" bubble.
    static let thinking = CGPoint(x: 591, y: 150)

    var query: String { phase.rawValue >= GuidePhase.typing.rawValue ? "Jev" : "" }
    var result: String { phase == .done ? "Results for Jev: Jev Lindqvist" : "No search yet" }

    var target: CGPoint {
        switch phase {
        case .idle: return Self.rest
        case .asked: return Self.thinking
        case .clickField, .typing: return Self.field
        case .pressSearch, .done: return Self.search
        }
    }

    var buddy: BuddyState {
        switch phase {
        case .idle: return .idle
        case .asked: return .thinking
        case .clickField, .typing, .pressSearch: return .working
        case .done: return .done
        }
    }

    var body: some View {
        ZStack(alignment: .topLeading) {
            Color.clear
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 5) {
                    ForEach(P.windowDots, id: \.self) {
                        Circle().fill($0).frame(width: 9, height: 9)
                    }
                    Text("Practice: Directory").font(.system(size: 13, weight: .semibold)).foregroundStyle(paperInk).padding(.leading, 8)
                }
                HStack(spacing: 8) {
                    HStack(spacing: 6) {
                        Image(systemName: "magnifyingglass").font(.system(size: 11)).foregroundStyle(paperInk2)
                        Text(query.isEmpty ? "Search people" : query).font(.system(size: 13))
                            .foregroundStyle(query.isEmpty ? paperInk2 : paperInk)
                        Spacer()
                    }
                    .padding(.horizontal, 9).frame(width: 230, height: 28)
                    .background(RoundedRectangle(cornerRadius: 7).fill(paper))
                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(phase == .clickField || phase == .typing ? sage : paperLine,
                                                                      lineWidth: phase == .clickField || phase == .typing ? 2 : 1))
                    Text("Search").font(.system(size: 13, weight: .semibold)).foregroundStyle(paperInk)
                        .frame(width: 76, height: 28)
                        .background(RoundedRectangle(cornerRadius: 7).fill(P.paperRecess))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(phase == .pressSearch ? sage : paperLine,
                                                                          lineWidth: phase == .pressSearch ? 2 : 1))
                }
                HStack(spacing: 6) {
                    if phase == .done {
                        Image(systemName: "checkmark.circle.fill").foregroundStyle(P.onAction)
                    }
                    Text(result).font(.system(size: 12, design: .monospaced)).foregroundStyle(paperInk2)
                }
            }
            .padding(.horizontal, 16).padding(.top, 14)
            .frame(width: Self.card.width, height: Self.card.height, alignment: .topLeading)
            .background(RoundedRectangle(cornerRadius: 12).fill(paper))
            .offset(x: Self.card.minX, y: Self.card.minY)

            if phase == .asked {
                Text("\u{201C}Search the directory for Jev\u{201D}")
                    .font(.system(size: 13, weight: .semibold)).foregroundStyle(paperInk)
                    .padding(.horizontal, 12).frame(height: 32)
                    .background(Rectangle().fill(paper))
                    .fixedSize()
                    .offset(x: 470, y: 64)
            }
            // The sprite's ANI hotspot sits on the target. 2× keeps every
            // source pixel a whole 2×2-point block (4×4 at 2× PNG).
            let hot = CursorSprite.hotspot(for: buddy, character: character)
            let s: CGFloat = 2
            let side = CursorSprite.canvas.width / 2
            BuddyView(state: buddy, character: character).scaleEffect(s)
                .frame(width: CursorSprite.canvas.width, height: CursorSprite.canvas.height)
                .offset(x: target.x + (side - hot.x) * s - side, y: target.y + (side - hot.y) * s - side)
            if phase.running && phase != .asked {
                Text(phase.caption).font(.system(size: 12, weight: .semibold)).foregroundStyle(P.onAction)
                    .padding(.horizontal, 10).frame(height: 26)
                    .background(Rectangle().fill(sage))
                    .fixedSize()
                    .offset(x: target.x + 30, y: target.y + 22)
            }
        }
        .frame(width: 720, height: OnboardingView.practiceHeight)
        .environment(\.colorScheme, .light)
    }
}
