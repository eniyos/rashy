import AppKit
import SwiftUI

/// A self-contained backdrop for overlay demos and screenshots: an Altitude
/// sky with a small search card, so captures never include the user's own
/// windows. Used by `rashy-client overlay-demo` and the app's onboarding preview.
public struct DemoStageView: View {
    private typealias P = Theme.Palette
    @ObservedObject var card: DemoCard
    public init(card: DemoCard) { self.card = card }

    public var body: some View {
        ZStack {
            Theme.Gradient.altitude
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 6) {
                    Circle().fill(P.windowDots[0]).frame(width: 11, height: 11)
                    Circle().fill(P.windowDots[1]).frame(width: 11, height: 11)
                    Circle().fill(P.windowDots[2]).frame(width: 11, height: 11)
                    Spacer()
                }
                Text("Directory").font(Theme.Typography.title).foregroundStyle(P.ink)
                HStack(spacing: 8) {
                    HStack(spacing: 6) {
                        Image(systemName: "magnifyingglass").font(.system(size: 11)).foregroundStyle(P.ink2)
                        Text(card.query.isEmpty ? "Search" : card.query)
                            .font(Theme.Typography.body)
                            .foregroundStyle(card.query.isEmpty ? P.ink2 : P.ink)
                        Spacer()
                    }
                    .padding(.horizontal, 9)
                    .frame(width: 220, height: 30)
                    .background(Rectangle().fill(P.elevated))
                    .overlay(Rectangle().stroke(card.query.isEmpty ? P.hairline : P.focus, lineWidth: card.query.isEmpty ? 1 : 1.5))
                    Text("Search").font(.system(size: 13, weight: .semibold)).tracking(0.04).foregroundStyle(P.onAction)
                        .padding(.horizontal, 14).frame(height: 30)
                        .background(Rectangle().fill(P.canopy))
                }
                Text(card.result).font(Theme.Typography.mono).foregroundStyle(P.ink2)
                Spacer()
            }
            .padding(16)
            .frame(width: 360, height: 190)
            .background(Rectangle().fill(P.elevated))
            .overlay(Rectangle().stroke(P.hairline, lineWidth: 1))
            .environment(\.colorScheme, .light)
            .offset(x: -60, y: -20)
        }
    }
}

public final class DemoCard: ObservableObject {
    @Published public var query = ""
    @Published public var result = "No search yet"
    public init() {}
}

/// Every buddy state side by side, with its pill, like the design strip.
public struct BuddySheetView: View {
    public var character: CursorCharacter

    public init(character: CursorCharacter = .luffy) {
        self.character = character
    }
    let states: [(BuddyState, String, String)] = [
        (.idle, "Idle", "Resting face, pointer"),
        (.listening, "Listening", "Arms-up, voice rings"),
        (.thinking, "Thinking", "Arms-up, thinking"),
        (.working, "Working", "Acting face, flies"),
        (.paused, "Paused", "Resting face, still"),
        (.error, "Can't find Search", "Resting face, shake"),
        (.done, "Done", "Arms-up, landed"),
    ]

    public var body: some View {
        TimelineView(.animation) { ctx in
            let t = ctx.date.timeIntervalSinceReferenceDate
            HStack(spacing: 12) {
                ForEach(states, id: \.0) { s in
                    VStack(spacing: 0) {
                        ZStack {
                            Theme.Palette.surfaceSunken
                            VStack(spacing: 14) {
                                BuddyView(state: s.0, micLevel: 0.45 + 0.35 * sin(t * 5), time: t, breath: 0,
                                          character: character)
                                    .scaleEffect(1.5)
                                    .frame(width: 48, height: 48)
                                if s.0 != .idle {
                                    LabelPill(state: s.0, text: s.1, time: t, onStop: {})
                                } else {
                                    Color.clear.frame(height: 26)
                                }
                            }
                        }
                        .frame(height: 120)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(s.0 == .error ? "Error" : s.1).font(Theme.Typography.headline).foregroundStyle(Theme.Palette.ink)
                            Text(s.2).font(Theme.Typography.callout).foregroundStyle(Theme.Palette.ink2)
                        }
                        .frame(maxWidth: .infinity, minHeight: 40, maxHeight: 40, alignment: .topLeading)
                        .padding(10)
                    }
                    .frame(width: 150)
                    .background(Theme.Palette.surface)
                    .clipShape(Rectangle())
                    .overlay(Rectangle().stroke(Theme.Palette.hairline, lineWidth: 1))
                }
            }
            .padding(16)
            .background(Theme.Palette.surfaceSunken)
        }
    }
}
