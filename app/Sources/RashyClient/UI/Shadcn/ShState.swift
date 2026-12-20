import Foundation

public struct ShChoice<ID: Hashable>: Identifiable {
    public let id: ID
    public let title: String
    public let group: String
    public let keywords: [String]
    public let icon: String?
    public let detail: String?

    public init(_ id: ID, _ title: String, group: String = "", keywords: [String] = [], icon: String? = nil,
                detail: String? = nil) {
        self.id = id
        self.title = title
        self.group = group
        self.keywords = keywords
        self.icon = icon
        self.detail = detail
    }

    public static func matching(_ choices: [Self], query: String) -> [Self] {
        let terms = query.split(whereSeparator: \.isWhitespace)
        return choices.filter { choice in
            let haystack = ([choice.title, choice.group, choice.detail ?? ""] + choice.keywords).joined(separator: " ")
            return terms.allSatisfy { haystack.localizedStandardContains(String($0)) }
        }
    }
}

public struct ShChoiceState<ID: Hashable> {
    public var selected: ID?

    public init(selected: ID? = nil) { self.selected = selected }

    public func active(in ids: [ID]) -> ID? {
        if let selected, ids.contains(selected) { return selected }
        return ids.first
    }

    public mutating func move(by offset: Int, in ids: [ID]) {
        guard let active = active(in: ids), let index = ids.firstIndex(of: active) else { selected = nil; return }
        selected = ids[min(ids.count - 1, max(0, index + offset))]
    }
}

public struct ShAccordionState<ID: Hashable> {
    public private(set) var expanded: ID?

    public init(expanded: ID? = nil) { self.expanded = expanded }

    public mutating func set(_ id: ID, expanded: Bool) {
        if expanded { self.expanded = id }
        else if self.expanded == id { self.expanded = nil }
    }
}
