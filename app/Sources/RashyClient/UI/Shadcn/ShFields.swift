import SwiftUI

private typealias P = Theme.Palette
private typealias T = Theme.Typography
private typealias S = Theme.Space

public struct ShLabel: View {
    let title: String

    public init(_ title: String) { self.title = title }

    public var body: some View { Text(title).font(T.headline).foregroundStyle(P.ink) }
}

public struct ShField<Content: View>: View {
    let title: String
    let description: String?
    let error: String?
    let content: Content

    public init(_ title: String, description: String? = nil, error: String? = nil, @ViewBuilder content: () -> Content) {
        self.title = title
        self.description = description
        self.error = error
        self.content = content()
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: S.s6) {
            ShLabel(title).accessibilityAddTraits(.isHeader)
            content
            if let error {
                Label(error, systemImage: "exclamationmark.circle").font(T.callout).foregroundStyle(P.ink)
                    .accessibilityLabel("Error: \(error)")
            }
            if let description {
                Text(description).font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

public struct ShInputGroup<Trailing: View>: View {
    let label: String
    let prompt: String?
    @Binding var text: String
    let icon: String?
    let secure: Bool
    let mono: Bool
    let invalid: Bool
    let trailing: Trailing
    @FocusState private var focused: Bool
    @Environment(\.isEnabled) private var enabled

    public init(_ label: String, text: Binding<String>, prompt: String? = nil, icon: String? = nil,
                secure: Bool = false, mono: Bool = false, invalid: Bool = false, @ViewBuilder trailing: () -> Trailing) {
        self.label = label
        _text = text
        self.prompt = prompt
        self.icon = icon
        self.secure = secure
        self.mono = mono
        self.invalid = invalid
        self.trailing = trailing()
    }

    public var body: some View {
        HStack(spacing: S.s8) {
            if let icon {
                Image(systemName: icon).foregroundStyle(P.ink2).accessibilityHidden(true)
            }
            Group {
                if secure { SecureField(label, text: $text, prompt: prompt.map { Text($0).foregroundStyle(P.ink2) }) }
                else { TextField(label, text: $text, prompt: prompt.map { Text($0).foregroundStyle(P.ink2) }) }
            }
            .labelsHidden()
            .textFieldStyle(.plain)
            .focused($focused)
            .accessibilityLabel(label)
            trailing
        }
        .font(mono ? T.mono : T.body)
        .foregroundStyle(P.ink)
        .tint(P.focus)
        .padding(.horizontal, S.s8)
        .frame(minHeight: 32)
        .background(P.elevated)
        .overlay {
            Rectangle().strokeBorder(invalid ? P.cutaway : focused ? P.focus : P.hairline,
                                     lineWidth: focused ? 2 : 1).allowsHitTesting(false)
        }
        .opacity(enabled ? 1 : 0.55)
    }
}

public struct ShInput: View {
    let label: String
    @Binding var text: String
    let prompt: String?
    let mono: Bool
    let invalid: Bool

    public init(_ label: String, text: Binding<String>, prompt: String? = nil, mono: Bool = false, invalid: Bool = false) {
        self.label = label
        _text = text
        self.prompt = prompt
        self.mono = mono
        self.invalid = invalid
    }

    public var body: some View {
        ShInputGroup(label, text: $text, prompt: prompt, mono: mono, invalid: invalid) { EmptyView() }
    }
}

public struct ShTextArea: View {
    let label: String
    @Binding var text: String
    @FocusState private var focused: Bool

    public init(_ label: String, text: Binding<String>) {
        self.label = label
        _text = text
    }

    public var body: some View {
        TextEditor(text: $text)
            .font(T.body).foregroundStyle(P.ink).scrollContentBackground(.hidden).tint(P.focus)
            .padding(S.s4)
            .frame(minHeight: 72)
            .background(P.elevated)
            .focused($focused)
            .overlay(Rectangle().strokeBorder(focused ? P.focus : P.hairline, lineWidth: focused ? 2 : 1)
                .allowsHitTesting(false))
            .accessibilityLabel(label)
    }
}
