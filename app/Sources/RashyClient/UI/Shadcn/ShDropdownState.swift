import Foundation

public struct ShDropdownItem<ID: Hashable>: Identifiable, Equatable {
    public let id: ID
    public let title: String
    public let hint: String?
    public let isDisabled: Bool

    public init(_ id: ID, _ title: String, hint: String? = nil, isDisabled: Bool = false) {
        self.id = id
        self.title = title
        self.hint = hint
        self.isDisabled = isDisabled
    }
}

struct ShDropdownState<ID: Hashable> {
    static var rowHeight: CGFloat { 32 }
    static var maxListHeight: CGFloat { 216 }

    private(set) var isOpen = false
    private(set) var active: ID?
    private(set) var requestsScroll = false
    private var prefix = ""
    private var lastTyped: TimeInterval?

    func activeIndex(in items: [ShDropdownItem<ID>]) -> Int? {
        items.firstIndex { $0.id == active && !$0.isDisabled }
    }

    func highlightOffset(in items: [ShDropdownItem<ID>]) -> CGFloat {
        CGFloat(activeIndex(in: items) ?? 0) * Self.rowHeight
    }

    mutating func open(items: [ShDropdownItem<ID>], selection: ID?, fromEnd: Bool = false) {
        isOpen = true
        if !fromEnd, let selection, items.contains(where: { $0.id == selection && !$0.isDisabled }) {
            activate(selection, scroll: true)
        } else {
            edge(items: items, last: fromEnd)
        }
    }

    mutating func close() {
        self = Self()
    }

    mutating func move(items: [ShDropdownItem<ID>], forward: Bool) {
        guard isOpen else { return }
        let ids = items.filter { !$0.isDisabled }.map(\.id)
        guard !ids.isEmpty else { activate(nil, scroll: false); return }
        let index = active.flatMap { ids.firstIndex(of: $0) } ?? (forward ? -1 : 0)
        activate(ids[(index + (forward ? 1 : -1) + ids.count) % ids.count], scroll: true)
    }

    mutating func edge(items: [ShDropdownItem<ID>], last: Bool) {
        guard isOpen else { return }
        let item = last ? items.last { !$0.isDisabled } : items.first { !$0.isDisabled }
        activate(item?.id, scroll: true)
    }

    mutating func point(at item: ShDropdownItem<ID>) {
        guard isOpen, !item.isDisabled, active != item.id else { return }
        activate(item.id, scroll: false)
    }

    mutating func type(_ character: Character, at time: TimeInterval, items: [ShDropdownItem<ID>]) {
        guard isOpen, !items.isEmpty else { return }
        if let lastTyped, time - lastTyped >= 0.6 { prefix = "" }
        lastTyped = time
        prefix.append(contentsOf: character.lowercased())
        let start = (activeIndex(in: items) ?? -1) + (prefix.count == 1 ? 1 : 0)
        for offset in 0..<items.count {
            let item = items[(start + offset + items.count) % items.count]
            if !item.isDisabled, item.title.range(of: prefix, options: [.anchored, .caseInsensitive, .diacriticInsensitive]) != nil {
                activate(item.id, scroll: true)
                return
            }
        }
    }

    mutating func reconcile(items: [ShDropdownItem<ID>]) {
        if isOpen, activeIndex(in: items) == nil { edge(items: items, last: false) }
    }

    func candidate(in items: [ShDropdownItem<ID>], id: ID? = nil) -> ID? {
        guard isOpen else { return nil }
        return items.first { $0.id == (id ?? active) && !$0.isDisabled }?.id
    }

    private mutating func activate(_ id: ID?, scroll: Bool) {
        active = id
        requestsScroll = scroll
    }
}
