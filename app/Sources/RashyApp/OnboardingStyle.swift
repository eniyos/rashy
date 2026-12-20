import AppKit
import RashyClient
import SwiftUI

/// Onboarding look: big type, few colours, every text pair at least WCAG AA
/// (4.5:1) in light and dark. The colours are hex pairs so the contrast test
/// can check the exact values drawn.
enum OB {
    struct Pair: Equatable { let light: UInt32, dark: UInt32 }

    // Text and surfaces — site palette: warm canvas, white cards, sage accent.
    static let inkHex = Pair(light: 0x242424, dark: 0xFFFFFF)
    static let ink2Hex = Pair(light: 0x6B6B6B, dark: 0xB8BCC4)
    static let surfaceHex = Pair(light: 0xF8F8F8, dark: 0x1F2229)
    static let cardHex = Pair(light: 0xFFFFFF, dark: 0x262B35)
    static let cardOnHex = Pair(light: 0xEAF3EE, dark: 0x233A30)
    /// Buttons and the selected border: deep sage so white text passes AA in both modes.
    static let actionHex = Pair(light: 0x3D6B58, dark: 0x4F806B)
    static let actionTextHex = Pair(light: 0xFFFFFF, dark: 0xFFFFFF)
    /// Accent text (links, "Selected"): on surface and card.
    static let accentTextHex = Pair(light: 0x2F604C, dark: 0x8CC3AE)
    /// Granted.
    static let okHex = Pair(light: 0x2F604C, dark: 0x7FC7A8)
    static let lineHex = Pair(light: 0xD2D2D2, dark: 0x3B414D)
    /// Hero text on the sky band.
    static let heroInkHex = Pair(light: 0x242424, dark: 0xFFFFFF)

    static func color(_ p: Pair) -> Color {
        Color(nsColor: NSColor(name: nil) { app in
            let dark = app.bestMatch(from: [.darkAqua, .vibrantDark, .accessibilityHighContrastDarkAqua]) != nil
            return NSColor(hex: dark ? p.dark : p.light)
        })
    }

    static let ink = color(inkHex)
    static let ink2 = color(ink2Hex)
    static let surface = color(surfaceHex)
    static let card = color(cardHex)
    static let cardOn = color(cardOnHex)
    static let action = color(actionHex)
    static let actionText = color(actionTextHex)
    static let accentText = color(accentTextHex)
    static let ok = color(okHex)
    static let line = color(lineHex)
    static let heroInk = color(heroInkHex)

    /// Site type: editorial serif display, system sans body, mono eyebrows.
    static func display(_ size: CGFloat, weight: Font.Weight = .regular) -> Font { .system(size: size, weight: weight, design: .serif) }
    static func mono(_ size: CGFloat = 11, weight: Font.Weight = .medium) -> Font { .system(size: size, weight: weight, design: .monospaced) }

    /// Small tracked uppercase mono label (site eyebrow).
    struct Eyebrow: View {
        let text: String
        init(_ text: String) { self.text = text }
        var body: some View {
            Text(text.uppercased()).font(OB.mono(10.5)).tracking(0.08).foregroundStyle(OB.ink2)
        }
    }

    /// Text drawn on a background; the contrast test walks this list.
    static let textPairs: [(name: String, text: Pair, on: Pair)] = [
        ("ink on surface", inkHex, surfaceHex), ("ink2 on surface", ink2Hex, surfaceHex),
        ("ink on card", inkHex, cardHex), ("ink2 on card", ink2Hex, cardHex),
        ("ink on selected card", inkHex, cardOnHex), ("ink2 on selected card", ink2Hex, cardOnHex),
        ("accent on surface", accentTextHex, surfaceHex), ("accent on card", accentTextHex, cardHex),
        ("accent on selected card", accentTextHex, cardOnHex),
        ("ok on card", okHex, cardHex), ("ok on surface", okHex, surfaceHex),
        ("button text", actionTextHex, actionHex),
    ]

    /// The sky band: day in light mode, dusk in dark mode. Hero text sits on
    /// its lightest (light) or darkest (dark) stop; both are checked.
    static let skyLight: [UInt32] = [0xB7D2C5, 0xD6E5DD, 0xF1F3EF, 0xEFE3D8]
    static let skyDark: [UInt32] = [0x172620, 0x22352D, 0x2D443B, 0x3F352D]

    static func sky(_ scheme: ColorScheme) -> LinearGradient {
        LinearGradient(colors: (scheme == .dark ? skyDark : skyLight).map { Color(nsColor: NSColor(hex: $0)) },
                       startPoint: .top, endPoint: .bottom)
    }

    // MARK: - WCAG

    static func luminance(_ hex: UInt32) -> Double {
        func ch(_ v: UInt32) -> Double {
            let c = Double(v) / 255
            return c <= 0.03928 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * ch((hex >> 16) & 0xFF) + 0.7152 * ch((hex >> 8) & 0xFF) + 0.0722 * ch(hex & 0xFF)
    }

    static func contrast(_ a: UInt32, _ b: UInt32) -> Double {
        let la = luminance(a), lb = luminance(b)
        return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)
    }
}

extension NSColor {
    convenience init(hex: UInt32) {
        self.init(srgbRed: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
                  blue: CGFloat(hex & 0xFF) / 255, alpha: 1)
    }
}

// MARK: - VoiceOver

/// What the onboarding views gave VoiceOver while rendering. Tests turn it on,
/// render each screen and check that every control has a label and a hint.
@MainActor
enum OBAccessibilityLog {
    struct Entry: Equatable { let label: String; let hint: String?; let control: Bool }
    static var recording = false
    static var entries: [Entry] = []
}

extension View {
    /// A control: label and hint for VoiceOver (and the onboarding accessibility test).
    @MainActor
    func obControl(_ label: String, hint: String, value: String? = nil) -> some View {
        if OBAccessibilityLog.recording { OBAccessibilityLog.entries.append(.init(label: label, hint: hint, control: true)) }
        return accessibilityLabel(label).accessibilityHint(hint).accessibilityValue(value ?? "")
    }

    /// Something VoiceOver reads that is not a control (a heading, a status).
    @MainActor
    func obLabel(_ label: String) -> some View {
        if OBAccessibilityLog.recording { OBAccessibilityLog.entries.append(.init(label: label, hint: nil, control: false)) }
        return accessibilityLabel(label)
    }
}

// MARK: - Buttons

struct OBPrimaryButton: ButtonStyle {
    @Environment(\.isEnabled) var enabled
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 14, weight: .semibold)).tracking(0.04)
            .foregroundStyle(OB.actionText)
            .padding(.horizontal, 22)
            .frame(minHeight: 40)
            .background(Rectangle().fill(OB.action))
            .opacity(enabled ? (configuration.isPressed ? 0.9 : 1) : 0.45)
            .contentShape(Rectangle())
    }
}

struct OBSecondaryButton: ButtonStyle {
    @Environment(\.isEnabled) var enabled
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 14, weight: .semibold)).tracking(0.04)
            .foregroundStyle(OB.ink)
            .padding(.horizontal, 18)
            .frame(minHeight: 38)
            .background(Rectangle().fill(OB.card))
            .overlay(Rectangle().stroke(OB.line, lineWidth: 1))
            .opacity(enabled ? (configuration.isPressed ? 0.75 : 1) : 0.45)
            .contentShape(Rectangle())
    }
}

/// Quiet text button (Back, Skip, links). Underlined when it is a link.
struct OBTextButton: ButtonStyle {
    var accent = false
    @Environment(\.isEnabled) var enabled
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 14, weight: .medium)).tracking(0.02)
            .foregroundStyle(accent ? OB.accentText : OB.ink2)
            .padding(.vertical, 6).padding(.horizontal, 4)
            .opacity(enabled ? (configuration.isPressed ? 0.6 : 1) : 0.45)
            .contentShape(Rectangle())
    }
}

/// A selectable card: icon, title, one line, and who gets the data. The
/// selected card has a thick border and a "Selected" tag, not colour alone.
struct OBChoiceCard: View {
    let icon: String
    let title: String
    let line: String
    var footnote: String?
    let selected: Bool
    var enabled = true
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 5) {
                HStack(spacing: 10) {
                    Image(systemName: icon).font(.system(size: 14, weight: .medium))
                        .foregroundStyle(selected ? OB.actionText : OB.ink)
                        .frame(width: 30, height: 30)
                        .background(Rectangle().fill(selected ? OB.action : OB.card))
                        .overlay(Rectangle().stroke(selected ? OB.action : OB.line, lineWidth: 1))
                        .accessibilityHidden(true)
                    Text(title).font(OB.display(20)).foregroundStyle(OB.ink)
                    Spacer(minLength: 4)
                    if selected {
                        Label("Selected", systemImage: "checkmark.circle.fill")
                            .font(.system(.callout, weight: .semibold)).foregroundStyle(OB.accentText)
                            .labelStyle(.titleAndIcon)
                    }
                }
                Text(line).font(.callout).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
                if let footnote {
                    Text(footnote).font(.system(.callout, weight: .semibold)).foregroundStyle(OB.ink)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(12)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(Rectangle().fill(selected ? OB.cardOn : OB.card))
            .overlay(Rectangle().stroke(selected ? OB.action : OB.line, lineWidth: selected ? 2 : 1))
            .contentShape(Rectangle())
            .opacity(enabled ? 1 : 0.6)
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .obControl(title, hint: [line, footnote].compactMap { $0 }.joined(separator: ". "),
                   value: selected ? "Selected" : "Not selected")
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
    }
}

/// A two or three way choice drawn as pills (pure SwiftUI so it renders to PNG).
struct OBSegments<V: Hashable>: View {
    let label: String
    let options: [(value: V, title: String)]
    @Binding var selection: V
    var enabled = true

    var body: some View {
        HStack(spacing: 0) {
            ForEach(options.indices, id: \.self) { i in
                let o = options[i]
                let on = o.value == selection
                Button { selection = o.value } label: {
                    HStack(spacing: 5) {
                        if on { Image(systemName: "checkmark").font(.system(size: 9, weight: .bold)).accessibilityHidden(true) }
                        Text(o.title).font(.system(size: 12, weight: on ? .semibold : .regular)).tracking(0.02)
                    }
                    .foregroundStyle(on ? OB.actionText : OB.ink)
                    .padding(.horizontal, 12).frame(minHeight: 30)
                    .background(Rectangle().fill(on ? OB.action : OB.card))
                    .overlay(Rectangle().stroke(OB.line, lineWidth: 1))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .obControl("\(label): \(o.title)", hint: "Choose \(o.title) for \(label.lowercased())",
                           value: on ? "Selected" : "Not selected")
                .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
            }
        }
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.5)
    }
}

/// On/off switch with the word next to it, never colour alone.
struct OBSwitch: View {
    let title: String
    var detail: String?
    @Binding var isOn: Bool
    var hint: String

    var body: some View {
        Button { isOn.toggle() } label: {
            HStack(alignment: .center, spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.system(.body, weight: .semibold)).foregroundStyle(OB.ink)
                    if let detail {
                        Text(detail).font(.callout).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 8)
                Text(isOn ? "On" : "Off").font(OB.mono(11, weight: .semibold)).foregroundStyle(OB.ink2)
                ZStack(alignment: isOn ? .trailing : .leading) {
                    Rectangle().fill(isOn ? OB.action : OB.card).frame(width: 38, height: 22)
                        .overlay(Rectangle().stroke(isOn ? OB.action : OB.line, lineWidth: 1))
                    Rectangle().fill(isOn ? .white : OB.ink2).frame(width: 16, height: 16).padding(3)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .obControl(title, hint: hint, value: isOn ? "On" : "Off")
        .accessibilityAddTraits(.isButton)
    }
}

/// "On" with a check, or "Off" with an empty circle.
struct OBStatusTag: View {
    let on: Bool
    var onText = "On"
    var offText = "Off"
    var body: some View {
        HStack(spacing: 5) {
            Image(systemName: on ? "checkmark.circle.fill" : "circle").font(.system(size: 13, weight: .semibold))
            Text(on ? onText : offText).font(.system(.callout, weight: .semibold))
        }
        .foregroundStyle(on ? OB.ok : OB.ink2)
        .padding(.horizontal, 10).frame(minHeight: 26)
        .background(Rectangle().fill(OB.surface))
        .overlay(Rectangle().stroke(on ? OB.ok : OB.line, lineWidth: 1))
    }
}

struct OBKeycap: View {
    let text: String
    var small = false
    var body: some View {
        Text(text).font(OB.mono(small ? 11 : 13, weight: .medium)).foregroundStyle(OB.ink)
            .padding(.horizontal, small ? 7 : 12).frame(minWidth: small ? 32 : 44, minHeight: small ? 26 : 40)
            .background(Rectangle().fill(OB.card))
            .overlay(Rectangle().stroke(OB.line, lineWidth: 1))
    }
}
