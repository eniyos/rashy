import SwiftUI

private typealias P = Theme.Palette
private typealias T = Theme.Typography
private typealias S = Theme.Space

public struct ShButtonStyle: ButtonStyle {
    public enum Variant { case `default`, secondary, outline, ghost, destructive, link }

    let variant: Variant
    let compact: Bool

    public init(_ variant: Variant = .default, compact: Bool = false) {
        self.variant = variant
        self.compact = compact
    }

    public func makeBody(configuration: Configuration) -> some View {
        Face(configuration: configuration, variant: variant, compact: compact)
    }

    private struct Face: View {
        let configuration: Configuration
        let variant: Variant
        let compact: Bool
        @Environment(\.isEnabled) private var enabled
        @ViewState private var hovered = false

        var foreground: Color {
            switch variant {
            case .default: return P.onAction
            case .destructive: return P.onAlert
            case .link: return P.landed
            default: return P.ink
            }
        }

        var background: Color {
            switch variant {
            case .default: return P.canopy
            case .destructive: return P.hold
            case .secondary: return P.surfaceSunken
            case .outline: return P.elevated
            case .ghost: return hovered ? P.canopySoft : .clear
            case .link: return .clear
            }
        }

        var body: some View {
            configuration.label
                .font(compact ? T.label : T.headline)
                .foregroundStyle(foreground)
                .padding(.horizontal, compact ? S.s6 : S.s12)
                .frame(minHeight: compact ? 24 : 30)
                .background(background)
                .overlay {
                    if variant == .outline || variant == .secondary {
                        Rectangle().strokeBorder(P.hairline, lineWidth: 1).allowsHitTesting(false)
                    } else if variant == .default || variant == .destructive {
                        Rectangle().strokeBorder(variant == .default ? P.focus : P.ink2, lineWidth: 1).allowsHitTesting(false)
                    }
                }
                .overlay {
                    if enabled && (configuration.isPressed || hovered) && variant != .link {
                        Rectangle().fill(P.black.opacity(configuration.isPressed ? 0.12 : 0.06))
                            .allowsHitTesting(false)
                    }
                }
                .contentShape(Rectangle())
                .opacity(enabled ? 1 : 0.48)
                .onHover { hovered = $0 }
        }
    }
}

public struct ShBadge: View {
    public enum Variant { case `default`, secondary, outline, destructive }
    let title: String
    let variant: Variant

    public init(_ title: String, variant: Variant = .secondary) {
        self.title = title
        self.variant = variant
    }

    public var body: some View {
        Text(title).font(T.monoStrong)
            .foregroundStyle(P.ink)
            .padding(.horizontal, S.s6).padding(.vertical, S.s4)
            .background(variant == .default ? P.canopySoft : variant == .destructive ? P.hold.opacity(0.19) : P.surfaceSunken)
            .overlay(Rectangle().strokeBorder(variant == .outline ? P.hairlineStrong : P.hairline, lineWidth: 1))
    }
}

public struct ShCard<Content: View>: View {
    let content: Content

    public init(@ViewBuilder content: () -> Content) { self.content = content() }

    public var body: some View {
        VStack(alignment: .leading, spacing: S.s12) { content }
            .padding(S.s16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(P.elevated)
            .overlay(Rectangle().strokeBorder(P.hairline, lineWidth: 1).allowsHitTesting(false))
    }
}

public struct ShCardHeader: View {
    let title: String
    let description: String?

    public init(_ title: String, description: String? = nil) {
        self.title = title
        self.description = description
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: S.s4) {
            Text(title).font(T.title).foregroundStyle(P.ink).accessibilityAddTraits(.isHeader)
            if let description {
                Text(description).font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

public struct ShCardFooter<Content: View>: View {
    let content: Content

    public init(@ViewBuilder content: () -> Content) { self.content = content() }

    public var body: some View {
        HStack(spacing: S.s8) { content }.frame(maxWidth: .infinity, alignment: .trailing)
    }
}

public struct ShSeparator: View {
    @Environment(\.displayScale) private var scale

    public init() {}

    public var body: some View {
        Rectangle().fill(P.hairline).frame(height: 1 / max(1, scale)).accessibilityHidden(true)
    }
}

public struct ShEmpty: View {
    let title: String
    let description: String
    let icon: String

    public init(_ title: String, description: String, icon: String) {
        self.title = title
        self.description = description
        self.icon = icon
    }

    public var body: some View {
        VStack(spacing: S.s8) {
            Image(systemName: icon).font(T.title).foregroundStyle(P.landed).accessibilityHidden(true)
            Text(title).font(T.title).foregroundStyle(P.ink).accessibilityAddTraits(.isHeader)
            Text(description).font(T.callout).foregroundStyle(P.ink2)
                .multilineTextAlignment(.center)
        }
        .padding(S.s24)
    }
}

public struct ShSkeleton: View {
    public init() {}

    public var body: some View {
        Rectangle().fill(P.surfaceSunken).accessibilityHidden(true)
    }
}

public struct ShSpinner: View {
    let label: String
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(_ label: String) { self.label = label }

    public var body: some View {
        Group {
            if reduceMotion || Theme.Motion.reduce {
                Image(systemName: "hourglass").font(T.body).foregroundStyle(P.ink2)
            } else {
                ProgressView().controlSize(.small).tint(P.landed)
            }
        }
        .accessibilityLabel(label)
    }
}

public struct ShProgress: View {
    let label: String
    let progress: Double
    let height: CGFloat

    public init(_ label: String, value: Double, height: CGFloat = Theme.Space.s4) {
        self.label = label
        progress = value.isFinite ? min(1, max(0, value)) : 0
        self.height = height
    }

    public var body: some View {
        GeometryReader { proxy in
            Rectangle().fill(P.surfaceSunken)
                .overlay(alignment: .leading) {
                    Rectangle().fill(P.landed).frame(width: proxy.size.width * progress)
                }
        }
        .frame(height: height)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityValue(progress.formatted(.percent.precision(.fractionLength(0))))
    }
}

public extension View {
    func shTooltip(_ title: String) -> some View {
        help(title)
    }
}
