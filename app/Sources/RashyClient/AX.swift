import AppKit
import ApplicationServices
import RashyCore

/// Thin, fail-soft wrapper over the Accessibility API. Every call returns nil
/// or false instead of throwing, so the executor can fall back to events.
public struct AXNode: CustomStringConvertible {
    public let element: AXUIElement

    public init(_ element: AXUIElement) { self.element = element }

    public static func application(pid: pid_t) -> AXNode { AXNode(AXUIElementCreateApplication(pid)) }
    public static var systemWide: AXNode { AXNode(AXUIElementCreateSystemWide()) }

    public func attr(_ name: String) -> CFTypeRef? {
        var value: CFTypeRef?
        let err = AXUIElementCopyAttributeValue(element, name as CFString, &value)
        return err == .success ? value : nil
    }

    public func string(_ name: String) -> String? {
        guard let v = attr(name) else { return nil }
        if let s = v as? String { return s }
        if let n = v as? NSNumber { return n.stringValue }
        return nil
    }

    public var role: String { string(kAXRoleAttribute) ?? "" }
    public var subrole: String { string(kAXSubroleAttribute) ?? "" }
    public var title: String { string(kAXTitleAttribute) ?? "" }
    public var identifier: String { string(kAXIdentifierAttribute) ?? "" }
    public var label: String { string(kAXDescriptionAttribute) ?? "" }
    public var value: String? { string(kAXValueAttribute) }
    public var enabled: Bool { (attr(kAXEnabledAttribute) as? Bool) ?? true }
    public var pid: pid_t {
        var p: pid_t = 0
        AXUIElementGetPid(element, &p)
        return p
    }

    public var children: [AXNode] {
        guard let arr = attr(kAXChildrenAttribute) as? [AXUIElement] else { return [] }
        return arr.map(AXNode.init)
    }

    public var parent: AXNode? {
        guard let v = attr(kAXParentAttribute), CFGetTypeID(v) == AXUIElementGetTypeID() else { return nil }
        return AXNode(v as! AXUIElement)
    }

    public var focused: AXNode? {
        guard let v = attr(kAXFocusedUIElementAttribute), CFGetTypeID(v) == AXUIElementGetTypeID() else { return nil }
        return AXNode(v as! AXUIElement)
    }

    public var windows: [AXNode] {
        guard let arr = attr(kAXWindowsAttribute) as? [AXUIElement] else { return [] }
        return arr.map(AXNode.init)
    }

    func node(_ name: String) -> AXNode? {
        guard let v = attr(name), CFGetTypeID(v) == AXUIElementGetTypeID() else { return nil }
        return AXNode(v as! AXUIElement)
    }

    /// Every window we can reach. `AXWindows` can come back empty (for example
    /// while the app's windows sit on another Space), so also try the main and
    /// focused window, the focused element's window, and window children.
    public var allWindows: [AXNode] {
        var out = windows
        let extra = [node(kAXMainWindowAttribute), node(kAXFocusedWindowAttribute), focused?.node(kAXWindowAttribute),
                     focused.flatMap { $0.role == "AXWindow" ? $0 : nil }]
        for case let w? in extra where !out.contains(where: { CFEqual($0.element, w.element) }) { out.append(w) }
        for c in children where c.role == "AXWindow" && !out.contains(where: { CFEqual($0.element, c.element) }) { out.append(c) }
        return out
    }

    /// Frame in Quartz global points (top-left origin).
    public var frame: CGRect? {
        guard let p = attr(kAXPositionAttribute), let s = attr(kAXSizeAttribute) else { return nil }
        var point = CGPoint.zero
        var size = CGSize.zero
        guard CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID() else { return nil }
        AXValueGetValue(p as! AXValue, .cgPoint, &point)
        AXValueGetValue(s as! AXValue, .cgSize, &size)
        return CGRect(origin: point, size: size)
    }

    public var actions: [String] {
        var names: CFArray?
        guard AXUIElementCopyActionNames(element, &names) == .success, let arr = names as? [String] else { return [] }
        return arr
    }

    public func isSettable(_ name: String) -> Bool {
        var settable = DarwinBoolean(false)
        return AXUIElementIsAttributeSettable(element, name as CFString, &settable) == .success && settable.boolValue
    }

    @discardableResult
    public func perform(_ action: String) -> Bool {
        AXUIElementPerformAction(element, action as CFString) == .success
    }

    @discardableResult
    public func set(_ name: String, _ value: CFTypeRef) -> Bool {
        AXUIElementSetAttributeValue(element, name as CFString, value) == .success
    }

    /// Hit test. On an application element the app itself answers, so this
    /// works even when other windows cover the point.
    public func element(at point: CGPoint) -> AXNode? {
        var out: AXUIElement?
        guard AXUIElementCopyElementAtPosition(element, Float(point.x), Float(point.y), &out) == .success, let e = out else {
            return nil
        }
        return AXNode(e)
    }

    /// Hit test with a fallback: when the app does not answer the hit test
    /// (seen right after launch), walk its windows for the smallest element
    /// whose frame holds the point.
    public func elementOrDeepest(at p: CGPoint) -> AXNode? {
        // Inactive apps can answer with an element that does not hold the point
        // (often their menu bar); ignore such hits.
        let hit = element(at: p).flatMap { h -> AXNode? in
            guard h.role != "AXApplication" else { return h }
            return (h.frame?.contains(p) ?? false) ? h : nil
        }
        // A hit on a leaf is final; a hit on a container (window, group) is
        // refined by walking down, because some apps answer coarse hit tests
        // when their window is not on the current Space.
        let containers: Set<String> = ["AXApplication", "AXWindow", "AXGroup", "AXScrollArea", "AXSplitGroup", "AXLayoutArea"]
        if let h = hit, !containers.contains(h.role) { return h }
        var best: (AXNode, CGFloat)?
        let roots = hit.map { $0.role == "AXApplication" ? allWindows : [$0] } ?? allWindows
        var stack = roots.filter { $0.frame?.contains(p) ?? false }
        var seen = 0
        while let n = stack.popLast(), seen < 3000 {
            seen += 1
            guard let f = n.frame, f.contains(p) else { continue }
            let area = f.width * f.height
            if best == nil || area <= best!.1 { best = (n, area) }
            stack.append(contentsOf: n.children)
        }
        return best?.0
    }

    /// Depth-first search, bounded so a huge tree cannot stall the executor.
    public func first(maxNodes: Int = 4000, where match: (AXNode) -> Bool) -> AXNode? {
        var stack = [self]
        var seen = 0
        while let n = stack.popLast(), seen < maxNodes {
            seen += 1
            if match(n) { return n }
            stack.append(contentsOf: n.children.reversed())
        }
        return nil
    }

    public static let textRoles: Set<String> = ["AXTextField", "AXTextArea", "AXSearchField", "AXComboBox"]
    public static let pressRoles: Set<String> = [
        "AXButton", "AXCheckBox", "AXRadioButton", "AXMenuItem", "AXMenuButton", "AXPopUpButton",
        "AXLink", "AXDisclosureTriangle", "AXMenuBarItem", "AXTab",
    ]

    public var isText: Bool { Self.textRoles.contains(role) }
    public var isPressable: Bool { Self.pressRoles.contains(role) || actions.contains(kAXPressAction) && role != "AXWindow" }

    /// A password field (NSSecureTextField reports role AXTextField with
    /// subrole AXSecureTextField). Its value is never read back or reported.
    public var isSecure: Bool { AXSearch.isSecure(role: role, subrole: subrole) }

    public var summary: [String: String] {
        var d = ["role": role]
        if !title.isEmpty { d["title"] = title }
        if !identifier.isEmpty { d["id"] = identifier }
        if !label.isEmpty { d["label"] = label }
        if !isSecure, let v = value, !v.isEmpty { d["value"] = String(v.prefix(200)) }
        return d
    }

    public var description: String {
        let name = [title, label, identifier].first(where: { !$0.isEmpty }) ?? ""
        return "\(role)\(name.isEmpty ? "" : " '\(name)'")\(value.map { " value='\($0.prefix(60))'" } ?? "")"
    }
}

/// Resolves a web page's focused control when the app reports only its page
/// (`AXWebArea`), as Chromium browsers and Electron apps do. Without this the
/// safety gate sees the page (not a text input) or nothing, and typing with
/// spaces into a search box is treated as unknown focus while the brain has
/// no idea which field is ready. Mirrors `SecureFieldMask.webFocus`: ask each
/// page and frame for its focused element, then for the element at the caret,
/// lift a caret inside a field up to its enclosing control (at most three
/// parents), and fail closed to nil when the page has no exposed children,
/// frames nest past four levels, or nothing control-like is focused. Pure
/// over closures so tests need no live Accessibility tree.
public enum WebFocusResolver {
    public static func resolve<N>(
        top: N,
        role: (N) -> String,
        focused: (N) -> N?,
        caret: (N) -> N?,
        parent: (N) -> N?,
        childCount: (N) -> Int?,
        same: (N, N) -> Bool,
        isControl: (N) -> Bool,
        isSecure: (N) -> Bool
    ) -> N? {
        func lift(_ e: N) -> N? {
            var cur = e
            for _ in 0..<3 {
                if isControl(cur) || isSecure(cur) { return cur }
                guard let p = parent(cur), role(p) != "AXWebArea" else { break }
                cur = p
            }
            return isControl(cur) || isSecure(cur) ? cur : nil
        }
        guard role(top) == "AXWebArea" else { return top }
        var area = top
        for _ in 0..<4 {
            guard let count = childCount(area), count > 0 else { return nil }
            var inner: N?
            if let f = focused(area), !same(f, area) {
                if role(f) != "AXWebArea" {
                    if let hit = lift(f) { return hit }
                } else {
                    inner = f
                }
            }
            if let c = caret(area), !same(c, area), role(c) != "AXWebArea" {
                if let hit = lift(c) { return hit }
            }
            guard let next = inner else { return nil }
            area = next
        }
        return nil
    }
}

extension AXNode {
    /// The focused control, resolving a web page's `AXWebArea` to its focused
    /// control (`WebFocusResolver`); nil when a page's focus cannot be
    /// resolved. Never reads a field's value.
    public func resolvedWebFocus() -> AXNode? {
        func timed(_ n: AXNode) -> AXNode {
            AXUIElementSetMessagingTimeout(n.element, 0.1)
            return n
        }
        func childCount(_ n: AXNode) -> Int? {
            (n.attr(kAXChildrenAttribute) as? [AXUIElement])?.count
        }
        func pageFocused(_ n: AXNode) -> AXNode? {
            guard let v = n.attr(kAXFocusedUIElementAttribute), CFGetTypeID(v) == AXUIElementGetTypeID() else { return nil }
            return timed(AXNode(v as! AXUIElement))
        }
        func caret(_ n: AXNode) -> AXNode? {
            var range: CFTypeRef?
            let err = AXUIElementCopyAttributeValue(n.element, "AXSelectedTextMarkerRange" as CFString, &range)
            guard err == .success, let range, CFGetTypeID(range) == AXTextMarkerRangeGetTypeID() else { return nil }
            let start = AXTextMarkerRangeCopyStartMarker(range as! AXTextMarkerRange)
            var el: CFTypeRef?
            let e2 = AXUIElementCopyParameterizedAttributeValue(n.element, "AXUIElementForTextMarker" as CFString, start, &el)
            guard e2 == .success, let el, CFGetTypeID(el) == AXUIElementGetTypeID() else { return nil }
            return timed(AXNode(el as! AXUIElement))
        }
        return WebFocusResolver.resolve(
            top: self,
            role: { $0.role },
            focused: pageFocused(_:),
            caret: caret(_:),
            parent: { $0.parent.map(timed) },
            childCount: childCount(_:),
            same: { CFEqual($0.element, $1.element) },
            isControl: { AXNode.textRoles.contains($0.role) || AXNode.pressRoles.contains($0.role) },
            isSecure: { ElementContext.isSecure(role: $0.role, subrole: $0.subrole) }
        )
    }
}

public enum AXPermission {
    public static var trusted: Bool { AXIsProcessTrusted() }

    /// Shows the system prompt only when `prompt` is true.
    public static func check(prompt: Bool) -> Bool {
        let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
        return AXIsProcessTrustedWithOptions([key: prompt] as CFDictionary)
    }
}

/// Finding running apps by name or bundle id.
public enum Apps {
    public static func find(_ nameOrBundle: String) -> NSRunningApplication? {
        let trimmed = nameOrBundle.trimmingCharacters(in: .whitespaces)
        if let pid = pid_t(trimmed), let app = NSRunningApplication(processIdentifier: pid) { return app }
        let q = trimmed.lowercased()
        let apps = NSWorkspace.shared.runningApplications
        if let browser = WebBrowser.allCases.first(where: {
            $0.rawValue.lowercased() == q || $0.displayName.lowercased() == q
        }), let hit = apps.first(where: { $0.bundleIdentifier?.lowercased() == browser.bundleIdentifier.lowercased() }) {
            return hit
        }
        if let aliasID = ApplicationNames.aliases[q],
           let hit = apps.first(where: { $0.bundleIdentifier?.lowercased() == aliasID.lowercased() }) {
            return hit
        }
        return apps.first { $0.bundleIdentifier?.lowercased() == q }
            ?? apps.first { $0.localizedName?.lowercased() == q }
            ?? apps.first { $0.executableURL?.lastPathComponent.lowercased() == q }
    }

    public static var frontmost: NSRunningApplication? { NSWorkspace.shared.frontmostApplication }

    /// The app that owns the topmost visible on-screen window under a global
    /// point. Floating windows count: a menu bar, Dock or popover belongs to
    /// its real owner, not to whatever app sits behind it.
    public static func pidAt(_ p: CGPoint, excluding: Set<pid_t> = []) -> pid_t? {
        guard let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else {
            return nil
        }
        for w in info {
            guard let pid = (w[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value, !excluding.contains(pid),
                let b = w[kCGWindowBounds as String] as? [String: CGFloat] else { continue }
            let alpha = (w[kCGWindowAlpha as String] as? NSNumber)?.doubleValue ?? 1
            if alpha <= 0 { continue }
            let r = CGRect(x: b["X"] ?? 0, y: b["Y"] ?? 0, width: b["Width"] ?? 0, height: b["Height"] ?? 0)
            if r.width > 0, r.height > 0, r.contains(p) { return pid }
        }
        return nil
    }
}
