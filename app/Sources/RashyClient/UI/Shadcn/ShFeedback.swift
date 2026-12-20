import AppKit
import SwiftUI

private typealias P = Theme.Palette
private typealias T = Theme.Typography
private typealias S = Theme.Space

public struct ShToast: Identifiable {
    public struct Action {
        let title: String
        let perform: () -> Void

        public init(_ title: String, perform: @escaping () -> Void) {
            self.title = title
            self.perform = perform
        }
    }

    public let id = UUID()
    public let title: String
    public let icon: String
    let action: Action?
    let duration: Duration

    public init(_ title: String, icon: String = "checkmark.circle", duration: Duration = .seconds(4), action: Action? = nil) {
        self.title = title
        self.icon = icon
        self.action = action
        self.duration = duration
    }
}

@MainActor public final class ShToastQueue: ObservableObject {
    typealias ExpiryScheduler = (Duration, @escaping @MainActor () -> Void) -> () -> Void

    @Published public private(set) var current: ShToast?
    private var waiting: [ShToast] = []
    private let scheduleExpiry: ExpiryScheduler
    private var cancelExpiry: (() -> Void)?

    public convenience init() {
        self.init { duration, expire in
            let timer = Task { @MainActor in
                do { try await Task.sleep(for: duration) } catch { return }
                expire()
            }
            return { timer.cancel() }
        }
    }

    init(scheduleExpiry: @escaping ExpiryScheduler) {
        self.scheduleExpiry = scheduleExpiry
    }

    public func show(_ toast: ShToast) {
        if current == nil { present(toast) }
        else if waiting.count < 5 { waiting.append(toast) }
    }

    public func dismiss(_ id: UUID) {
        guard current?.id == id else {
            waiting.removeAll { $0.id == id }
            return
        }
        cancelExpiry?()
        cancelExpiry = nil
        if let next = waiting.first {
            waiting.removeFirst()
            present(next)
        } else { current = nil }
    }

    public func performAction(_ id: UUID) {
        guard let toast = current, toast.id == id, let action = toast.action else { return }
        dismiss(id)
        action.perform()
    }

    private func present(_ toast: ShToast) {
        current = toast
        cancelExpiry = scheduleExpiry(toast.duration) { [weak self] in
            self?.dismiss(toast.id)
        }
    }
}

public struct ShToaster: View {
    @ObservedObject var queue: ShToastQueue

    public init(queue: ShToastQueue) { self.queue = queue }

    public var body: some View {
        if let toast = queue.current {
            HStack(spacing: S.s8) {
                Image(systemName: toast.icon).foregroundStyle(P.landed).accessibilityHidden(true)
                Text(toast.title).font(T.body).foregroundStyle(P.ink)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let action = toast.action {
                    Button(action.title) { queue.performAction(toast.id) }
                        .buttonStyle(ShButtonStyle(.outline, compact: true))
                }
                Button { queue.dismiss(toast.id) } label: { Image(systemName: "xmark").accessibilityHidden(true) }
                    .buttonStyle(ShButtonStyle(.ghost, compact: true))
                    .accessibilityLabel("Dismiss notification")
            }
            .padding(.horizontal, S.s12).padding(.vertical, S.s8)
            .background(P.elevated)
            .overlay(Rectangle().strokeBorder(P.hairlineStrong, lineWidth: 1).allowsHitTesting(false))
        }
    }
}

public struct ShDialog<Content: View, Actions: View>: View {
    let title: String
    let description: String?
    let content: Content
    let actions: Actions

    public init(_ title: String, description: String? = nil, @ViewBuilder content: () -> Content,
                @ViewBuilder actions: () -> Actions) {
        self.title = title
        self.description = description
        self.content = content()
        self.actions = actions()
    }

    public var body: some View {
        ShCard {
            ShCardHeader(title, description: description)
            content
            ShCardFooter { actions }
        }
        .frame(width: 360)
        .padding(S.s12)
        .background(P.surface)
    }
}

public extension View {
    func shSheet<Content: View>(_ title: String, isPresented: Binding<Bool>, @ViewBuilder content: @escaping () -> Content) -> some View {
        sheet(isPresented: isPresented) {
            ShDialog(title) { content() } actions: {
                Button("Close", role: .cancel) { isPresented.wrappedValue = false }
                    .buttonStyle(ShButtonStyle(.ghost)).keyboardShortcut(.cancelAction)
            }
        }
    }

    func shAlertDialog(_ title: String, description: String, isPresented: Binding<Bool>, actionTitle: String,
                       confirm: @escaping () -> Void) -> some View {
        sheet(isPresented: isPresented) {
            ShDialog(title, description: description) { EmptyView() } actions: {
                Button("Cancel", role: .cancel) { isPresented.wrappedValue = false }
                    .buttonStyle(ShButtonStyle(.ghost)).keyboardShortcut(.cancelAction)
                Button(actionTitle, role: .destructive) {
                    confirm()
                    isPresented.wrappedValue = false
                }
                .buttonStyle(ShButtonStyle(.destructive))
            }
        }
    }
}
