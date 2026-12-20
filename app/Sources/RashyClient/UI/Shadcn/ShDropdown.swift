import SwiftUI

private typealias P = Theme.Palette
private typealias T = Theme.Typography

public struct ShDropdown<ID: Hashable>: View {
    private let label: String
    private let items: [ShDropdownItem<ID>]
    private let selection: ID?
    private let placeholder: String
    private let emptyLabel: String
    private let mono: Bool
    private let onSelect: (ID) -> Void

    @ViewState private var state = ShDropdownState<ID>()
    @ViewState private var presented = false
    @ViewState private var revealed = false
    @ViewState private var focusOnClose = false
    @ViewState private var triggerWidth: CGFloat = 0
    @ViewState private var hovered = false
    @FocusState private var triggerFocused: Bool
    @FocusState private var listFocused: Bool
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(_ label: String, items: [ShDropdownItem<ID>], selection: ID?, placeholder: String = "Select an option",
                emptyLabel: String = "Nothing to choose", mono: Bool = false, onSelect: @escaping (ID) -> Void) {
        self.label = label
        self.items = items
        self.selection = selection
        self.placeholder = placeholder
        self.emptyLabel = emptyLabel
        self.mono = mono
        self.onSelect = onSelect
    }

    public init(_ label: String, items: [ShDropdownItem<ID>], selection: Binding<ID>, placeholder: String = "Select an option",
                emptyLabel: String = "Nothing to choose", mono: Bool = false) {
        self.init(label, items: items, selection: selection.wrappedValue, placeholder: placeholder, emptyLabel: emptyLabel, mono: mono) {
            selection.wrappedValue = $0
        }
    }

    public var body: some View {
        let selected = items.first { $0.id == selection }
        let value = selected?.title ?? placeholder
        Button {
            if presented { dismiss(restoreFocus: true) } else { open() }
        } label: {
            HStack(spacing: 8) {
                ZStack(alignment: .leading) {
                    Group {
                        Text(placeholder)
                        ForEach(items) { Text($0.title) }
                    }
                    .hidden()
                    .accessibilityHidden(true)
                    Text(value).foregroundStyle(selected == nil ? P.ink2 : P.ink)
                }
                Image(systemName: "chevron.down")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(P.ink2)
                    .rotationEffect(.degrees(presented ? 180 : 0))
                    .animation(animation(Motion.slide), value: presented)
                    .accessibilityHidden(true)
            }
            .font(mono ? T.mono : T.bubble)
            .lineLimit(1)
            .padding(.horizontal, 12)
            .frame(minWidth: 96, maxWidth: 280, alignment: .leading)
            .frame(height: 36)
            .background(P.elevated)
            .overlay { Rectangle().strokeBorder(triggerFocused ? P.focus : (presented || hovered ? P.hairlineStrong : P.hairline)) }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focused($triggerFocused)
        .onHover { hovered = $0 }
        .opacity(isEnabled ? 1 : 0.55)
        .accessibilityLabel(label)
        .accessibilityValue(value)
        .accessibilityHint(presented ? "Options expanded" : "Shows options")
        .onKeyPress { press in
            if presented { return handle(press) }
            guard isEnabled, press.phase == .down,
                  [.upArrow, .downArrow, .return, .space].contains(press.key) else { return .ignored }
            open(fromEnd: press.key == .upArrow)
            return .handled
        }
        .background {
            GeometryReader { proxy in
                Color.clear.onAppear { triggerWidth = proxy.size.width }
                    .onChange(of: proxy.size.width) { _, width in triggerWidth = width }
            }
        }
        .popover(isPresented: $presented, attachmentAnchor: .rect(.bounds), arrowEdge: .top) { popover }
        .onChange(of: presented) { _, open in
            guard !open else { return }
            state.close()
            revealed = false
            if focusOnClose { triggerFocused = true }
            focusOnClose = false
        }
        .onChange(of: items) { _, items in state.reconcile(items: items) }
        .onChange(of: isEnabled) { _, enabled in if !enabled && presented { dismiss(restoreFocus: false) } }
    }

    private var popover: some View {
        let transition = revealed ? Motion.open : Motion.exit
        let fade = revealed ? Motion.enterFade : Motion.exit
        return list
            .padding(5)
            .background(P.elevated)
            .overlay { Rectangle().strokeBorder(P.hairline).allowsHitTesting(false) }
            .frame(width: max(224, triggerWidth))
            .scaleEffect(reduceMotion || revealed ? 1 : (state.isOpen ? 0.94 : 0.97), anchor: .topLeading)
            .offset(y: reduceMotion || revealed ? 0 : (state.isOpen ? -8 : -6))
            .animation(animation(transition), value: revealed)
            .opacity(reduceMotion || revealed ? 1 : 0)
            .animation(animation(fade), value: revealed)
            .presentationBackground(.clear)
            .task {
                await Task.yield()
                if presented && state.isOpen {
                    listFocused = true
                    revealed = true
                }
            }
    }

    private var list: some View {
        ScrollViewReader { proxy in
            ScrollView {
                ZStack(alignment: .top) {
                    Rectangle().fill(P.canopySoft)
                        .frame(height: ShDropdownState<ID>.rowHeight)
                        .offset(y: state.highlightOffset(in: items))
                        .animation(animation(Motion.slide), value: state.highlightOffset(in: items))
                        .opacity(state.activeIndex(in: items) == nil ? 0 : 1)
                        .animation(animation(Motion.cellFade), value: state.activeIndex(in: items) == nil)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                    VStack(spacing: 0) {
                        if items.isEmpty {
                            Text(emptyLabel).font(T.body).foregroundStyle(P.ink2)
                                .frame(maxWidth: .infinity, minHeight: ShDropdownState<ID>.rowHeight, alignment: .leading)
                                .padding(.horizontal, 10)
                        }
                        ForEach(items) { item in row(item).id(item.id) }
                    }
                }
            }
            .scrollBounceBehavior(.basedOnSize)
            .frame(height: min(ShDropdownState<ID>.maxListHeight, CGFloat(max(1, items.count)) * ShDropdownState<ID>.rowHeight))
            .onChange(of: state.active, initial: true) { _, active in
                if let active, state.requestsScroll { proxy.scrollTo(active) }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
        .focusable()
        .focusEffectDisabled()
        .focused($listFocused)
        .onKeyPress { press in handle(press) }
    }

    private func row(_ item: ShDropdownItem<ID>) -> some View {
        let picked = item.id == selection
        return Button { commit(item.id) } label: {
            HStack(spacing: 8) {
                Text(item.title).font(mono ? T.mono : T.body)
                    .foregroundStyle(item.isDisabled ? P.ink2 : P.ink)
                Spacer(minLength: 0)
                if let hint = item.hint {
                    Text(hint).font(T.eyebrow.monospacedDigit()).foregroundStyle(P.ink2)
                        .fixedSize(horizontal: true, vertical: false)
                }
                Image(systemName: "checkmark")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(P.landed)
                    .frame(width: 14)
                    .scaleEffect(reduceMotion || picked ? 1 : 0.7)
                    .opacity(picked ? 1 : 0)
                    .animation(animation(Motion.cell), value: picked)
                    .accessibilityHidden(true)
            }
            .lineLimit(1)
            .padding(.horizontal, 10)
            .frame(height: ShDropdownState<ID>.rowHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(item.isDisabled)
        .accessibilityAddTraits(picked ? .isSelected : [])
        .onContinuousHover { phase in
            if case .active = phase { state.point(at: item) }
        }
    }

    private func open(fromEnd: Bool = false) {
        triggerFocused = true
        state.open(items: items, selection: selection, fromEnd: fromEnd)
        presented = true
    }

    private func dismiss(restoreFocus: Bool) {
        guard state.isOpen else { return }
        focusOnClose = restoreFocus
        state.close()
        if reduceMotion || !revealed {
            presented = false
        } else {
            withAnimation(Motion.exit, completionCriteria: .logicallyComplete) {
                revealed = false
            } completion: {
                if !state.isOpen { presented = false }
            }
        }
    }

    private func commit(_ id: ID? = nil) {
        guard let candidate = state.candidate(in: items, id: id) else { return }
        dismiss(restoreFocus: true)
        if candidate != selection { onSelect(candidate) }
    }

    private func handle(_ press: KeyPress) -> KeyPress.Result {
        guard state.isOpen else { return .handled }
        switch press.key {
        case .downArrow: state.move(items: items, forward: true)
        case .upArrow: state.move(items: items, forward: false)
        case .home: state.edge(items: items, last: false)
        case .end: state.edge(items: items, last: true)
        case .return, .space: if press.phase == .down { commit() }
        case .escape, .tab: dismiss(restoreFocus: true)
        default:
            guard press.modifiers.intersection([.command, .control, .option]).isEmpty,
                  press.characters.count == 1, let character = press.characters.first,
                  !character.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains) else { return .ignored }
            state.type(character, at: ProcessInfo.processInfo.systemUptime, items: items)
        }
        return .handled
    }

    private func animation(_ animation: Animation) -> Animation? { reduceMotion ? nil : animation }

    private enum Motion {
        static var cell: Animation { .interpolatingSpring(mass: 0.45, stiffness: 520, damping: 34) }
        static var slide: Animation { .interpolatingSpring(mass: 0.5, stiffness: 700, damping: 46) }
        static var open: Animation { .interpolatingSpring(mass: 0.6, stiffness: 620, damping: 38) }
        static var enterFade: Animation { .timingCurve(0.23, 1, 0.32, 1, duration: 0.12) }
        static var cellFade: Animation { .timingCurve(0.23, 1, 0.32, 1, duration: 0.1) }
        static var exit: Animation { .timingCurve(0.4, 0, 1, 1, duration: 0.12) }
    }
}
