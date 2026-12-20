import AppKit
import SwiftUI

private typealias P = Theme.Palette
private typealias T = Theme.Typography
private typealias S = Theme.Space

public struct ShMenu<Content: View, Label: View>: View {
    let content: Content
    let label: Label

    public init(@ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label) {
        self.content = content()
        self.label = label()
    }

    public var body: some View {
        Menu { content } label: { label }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
    }
}

public struct ShTabs<ID: Hashable>: View {
    @Binding var selection: ID
    let choices: [ShChoice<ID>]

    public init(selection: Binding<ID>, choices: [ShChoice<ID>]) {
        _selection = selection
        self.choices = choices
    }

    public var body: some View {
        HStack(spacing: S.s4) {
            ForEach(choices) { choice in
                Button(choice.title) { selection = choice.id }
                    .buttonStyle(ShButtonStyle(selection == choice.id ? .outline : .ghost, compact: true))
                    .accessibilityAddTraits(selection == choice.id ? .isSelected : [])
            }
        }
        .padding(S.s4)
        .background(P.surfaceSunken)
        .onMoveCommand { direction in
            guard direction == .left || direction == .right else { return }
            var state = ShChoiceState(selected: selection)
            state.move(by: direction == .left ? -1 : 1, in: choices.map(\.id))
            if let selected = state.selected { selection = selected }
        }
    }
}

public struct ShCollapsible<Content: View>: View {
    let title: String
    @Binding var isExpanded: Bool
    let content: Content

    public init(_ title: String, isExpanded: Binding<Bool>, @ViewBuilder content: () -> Content) {
        self.title = title
        _isExpanded = isExpanded
        self.content = content()
    }

    public var body: some View {
        DisclosureGroup(isExpanded: $isExpanded) { content.padding(.top, S.s8) } label: { ShLabel(title) }
            .tint(P.landed)
    }
}

public struct ShAccordion<ID: Hashable, Content: View>: View {
    let items: [ShChoice<ID>]
    let content: (ID) -> Content
    @Binding var state: ShAccordionState<ID>

    public init(_ items: [ShChoice<ID>], state: Binding<ShAccordionState<ID>>, @ViewBuilder content: @escaping (ID) -> Content) {
        self.items = items
        _state = state
        self.content = content
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: S.s8) {
            ForEach(items) { item in
                ShCollapsible(item.title, isExpanded: Binding(get: { state.expanded == item.id }, set: {
                    state.set(item.id, expanded: $0)
                })) { content(item.id) }
                if item.id != items.last?.id { ShSeparator() }
            }
        }
    }
}

public struct ShSelect<ID: Hashable>: View {
    let label: String
    let choices: [ShChoice<ID>]
    let selection: ID?
    let placeholder: String?
    let searchable: Bool
    let onSelect: (ID) -> Void
    @ViewState private var presented = false

    public init(_ label: String, choices: [ShChoice<ID>], selection: ID?, placeholder: String? = nil,
                searchable: Bool = false, onSelect: @escaping (ID) -> Void) {
        self.label = label
        self.choices = choices
        self.selection = selection
        self.placeholder = placeholder
        self.searchable = searchable
        self.onSelect = onSelect
    }

    public var body: some View {
        let value = choices.first { $0.id == selection }?.title ?? placeholder ?? label
        Button { presented.toggle() } label: {
            HStack(spacing: S.s8) {
                Text(value).lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
                Image(systemName: "chevron.up.chevron.down").accessibilityHidden(true)
            }
        }
        .buttonStyle(ShButtonStyle(.outline))
        .accessibilityLabel(label)
        .accessibilityValue(value)
        .popover(isPresented: $presented, arrowEdge: .bottom) {
            ShCommand(choices: choices, prompt: "Search \(label.lowercased())", searchable: searchable,
                      initialSelection: selection, onCancel: { presented = false }) { id in
                presented = false
                if selection != id { onSelect(id) }
            } footer: { EmptyView() }
            .frame(width: 290)
        }
    }
}

public struct ShCommand<ID: Hashable, Footer: View>: View {
    let choices: [ShChoice<ID>]
    let prompt: String
    let searchable: Bool
    let resultsHeight: CGFloat?
    let onCancel: () -> Void
    let onSelect: (ID) -> Void
    let footer: Footer
    @ViewState private var query = ""
    @ViewState private var selection: ShChoiceState<ID>

    public init(choices: [ShChoice<ID>], prompt: String = "Search commands", searchable: Bool = true, resultsHeight: CGFloat? = nil,
                initialSelection: ID? = nil, onCancel: @escaping () -> Void, onSelect: @escaping (ID) -> Void,
                @ViewBuilder footer: () -> Footer) {
        self.choices = choices
        self.prompt = prompt
        self.searchable = searchable
        self.resultsHeight = resultsHeight
        self.onCancel = onCancel
        self.onSelect = onSelect
        self.footer = footer()
        _selection = State(initialValue: ShChoiceState(selected: initialSelection))
    }

    public var body: some View {
        let filtered = ShChoice.matching(choices, query: query)
        let groups = filtered.reduce(into: [String]()) { if !$0.contains($1.group) { $0.append($1.group) } }
        let ids = groups.flatMap { group in filtered.filter { $0.group == group }.map(\.id) }
        let active = selection.active(in: ids)
        VStack(alignment: .leading, spacing: 0) {
            if searchable {
                HStack(spacing: S.s8) {
                    Image(systemName: "magnifyingglass").foregroundStyle(P.ink2).accessibilityHidden(true)
                    ShSearchField(prompt: prompt, text: $query, move: { selection.move(by: $0, in: ids) },
                                  accept: { if let active { onSelect(active) } }, cancel: onCancel)
                        .frame(height: 22)
                }
                .padding(S.s12)
                ShSeparator()
            }
            Group {
                if ids.isEmpty {
                    Text("No matches").font(T.body).foregroundStyle(P.ink2).padding(S.s16)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } else if resultsHeight == nil && filtered.count + groups.filter({ !$0.isEmpty }).count <= 8 {
                    results(filtered, groups: groups, active: active)
                } else {
                    ScrollViewReader { proxy in
                        ScrollView { results(filtered, groups: groups, active: active) }
                            .onChange(of: active, initial: true) { _, value in
                                if let value { proxy.scrollTo(value) }
                            }
                    }
                    .frame(height: resultsHeight ?? 295)
                }
            }
            .frame(height: resultsHeight, alignment: .top)
            footer
        }
        .font(T.body)
        .background(P.elevated)
        .overlay(alignment: .top) { ShSeparator().allowsHitTesting(false) }
        .onChange(of: query) { _, _ in selection.selected = nil }
        .onExitCommand(perform: onCancel)
        .onMoveCommand { direction in
            if direction == .up || direction == .down { selection.move(by: direction == .up ? -1 : 1, in: ids) }
        }
        .onKeyPress(.return) {
            guard let active else { return .ignored }
            onSelect(active)
            return .handled
        }
    }

    private func results(_ choices: [ShChoice<ID>], groups: [String], active: ID?) -> some View {
        VStack(alignment: .leading, spacing: S.s4) {
            ForEach(groups, id: \.self) { group in
                if !group.isEmpty {
                    Text(group).font(T.eyebrow).foregroundStyle(P.ink2).accessibilityAddTraits(.isHeader)
                        .padding(.horizontal, S.s8).padding(.top, S.s4)
                }
                ForEach(choices.filter { $0.group == group }) { choice in
                    Button { onSelect(choice.id) } label: {
                        HStack(spacing: S.s8) {
                            if let icon = choice.icon {
                                Image(systemName: icon).foregroundStyle(P.landed).frame(width: 16).accessibilityHidden(true)
                            }
                            Text(choice.title).foregroundStyle(P.ink).lineLimit(1)
                            Spacer(minLength: S.s4)
                            if let detail = choice.detail { Text(detail).font(T.caption).foregroundStyle(P.ink2).lineLimit(1) }
                        }
                        .padding(.horizontal, S.s8).frame(minHeight: 28)
                        .background(choice.id == active ? P.canopySoft : .clear)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(choice.id == active ? .isSelected : [])
                    .id(choice.id)
                }
            }
        }
        .padding(S.s8)
    }
}

private struct ShSearchField: NSViewRepresentable {
    let prompt: String
    @Binding var text: String
    let move: (Int) -> Void
    let accept: () -> Void
    let cancel: () -> Void

    func makeNSView(context: Context) -> SearchField {
        let field = SearchField()
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .default
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        field.delegate = context.coordinator
        return field
    }

    func updateNSView(_ field: SearchField, context: Context) {
        context.coordinator.parent = self
        field.textColor = P.appKitInk
        field.placeholderAttributedString = NSAttributedString(string: prompt, attributes: [.foregroundColor: P.appKitCaption])
        field.setAccessibilityLabel(prompt)
        if field.stringValue != text { field.stringValue = text }
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    final class SearchField: NSTextField {
        override func becomeFirstResponder() -> Bool {
            let accepted = super.becomeFirstResponder()
            if accepted, let editor = currentEditor() as? NSTextView {
                editor.insertionPointColor = P.appKitFocus
                editor.selectedTextAttributes = [.backgroundColor: P.appKitSelection, .foregroundColor: P.appKitSelectionInk]
            }
            return accepted
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            DispatchQueue.main.async { [weak self] in
                guard let self, let window = self.window else { return }
                window.makeFirstResponder(self)
            }
        }
    }

    final class Coordinator: NSObject, NSTextFieldDelegate {
        var parent: ShSearchField

        init(_ parent: ShSearchField) { self.parent = parent }

        func controlTextDidChange(_ obj: Notification) {
            if let field = obj.object as? NSTextField { parent.text = field.stringValue }
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            switch selector {
            case #selector(NSResponder.moveUp(_:)): parent.move(-1)
            case #selector(NSResponder.moveDown(_:)): parent.move(1)
            case #selector(NSResponder.insertNewline(_:)): parent.accept()
            case #selector(NSResponder.cancelOperation(_:)): parent.cancel()
            default: return false
            }
            return true
        }
    }
}
