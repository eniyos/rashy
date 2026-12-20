import AppKit
import Combine
import RashyClient
import RashyCore
import SwiftUI

enum PaletteAction: Hashable {
    case settings, history, updates, mode(InputMode), model(String)
}

struct AppCommandPalette: View {
    @ObservedObject var state: AppState
    var canCheckForUpdates: Bool
    let cancel: () -> Void
    let perform: (PaletteAction) -> Void

    static func choices(mode: InputMode, driveAllowed: Bool, models: [ShChoice<String>], currentModel: String,
                        canCheckForUpdates: Bool) -> [ShChoice<PaletteAction>] {
        var choices: [ShChoice<PaletteAction>] = [
            .init(.settings, "Open Settings", group: "Rashy", keywords: ["preferences", "provider", "API key"], icon: "gearshape"),
            .init(.history, "Open History", group: "Rashy", keywords: ["tasks", "log"], icon: "clock"),
        ]
        if canCheckForUpdates {
            choices.append(.init(.updates, "Check for Updates", group: "Rashy", keywords: ["version", "release"],
                                 icon: "arrow.clockwise"))
        }
        choices += InputMode.allCases.filter { $0 != .drive || driveAllowed }.map {
            .init(.mode($0), "Switch to \($0.title)", group: "Input mode", keywords: ["mode", $0.rawValue],
                  icon: "cursorarrow", detail: $0 == mode ? "Current" : nil)
        }
        choices += models.map {
            .init(.model($0.id), $0.title, group: "Models", keywords: $0.keywords + ["choose", "switch model"],
                  icon: "cpu", detail: $0.id == currentModel ? "Current" : nil)
        }
        return choices
    }

    var body: some View {
        ShCommand(choices: Self.choices(mode: state.mode, driveAllowed: state.driveConsent,
                                        models: state.settingsModelChoices(), currentModel: state.model,
                                        canCheckForUpdates: canCheckForUpdates), resultsHeight: 295,
                  onCancel: cancel, onSelect: perform) {
            ShSeparator()
            HStack(spacing: Theme.Space.s4) {
                Keycap(text: "↑")
                Keycap(text: "↓")
                Text("Navigate").padding(.trailing, Theme.Space.s8)
                Keycap(text: "↵")
                Text("Run")
                Spacer()
                Keycap(text: "Esc")
                Text("Close")
            }
            .font(T.caption).foregroundStyle(P.ink2).padding(Theme.Space.s8)
            .accessibilityHidden(true)
        }
        .frame(width: 440)
        .accessibilityLabel("Command palette")
    }
}

@MainActor final class AppToastHost {
    private let panel: NSPanel
    private weak var parent: NSWindow?
    private var observer: AnyCancellable?

    init(queue: ShToastQueue) {
        panel = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.hidesOnDeactivate = true
        panel.isReleasedWhenClosed = false
        panel.animationBehavior = .none
        panel.contentViewController = NSHostingController(rootView: ShToaster(queue: queue).frame(width: 284))
        observer = queue.$current.receive(on: DispatchQueue.main).sink { [weak self] toast in
            self?.display(toast)
        }
    }

    private func display(_ toast: ShToast?) {
        if let parent { parent.removeChildWindow(panel) }
        parent = nil
        guard let toast, let window = NSApp.keyWindow, window.isVisible, !window.isMiniaturized,
              let host = panel.contentViewController?.view else { panel.orderOut(nil); return }
        let frame = window.frame
        host.layoutSubtreeIfNeeded()
        let size = host.fittingSize
        let x = max(frame.minX, frame.maxX - size.width - Theme.Space.s12)
        panel.setFrame(NSRect(x: x, y: frame.minY + Theme.Space.s12, width: size.width, height: size.height), display: true)
        window.addChildWindow(panel, ordered: .above)
        parent = window
        panel.orderFront(nil)
        NSAccessibility.post(element: window, notification: .announcementRequested,
                             userInfo: [.announcement: toast.title, .priority: NSAccessibilityPriorityLevel.medium.rawValue])
    }
}

#if canImport(DeveloperToolsSupport)
struct ShadcnKit_Previews: PreviewProvider {
    static var previews: some View {
        ShCard {
            ShCardHeader("Models", description: "Choose which model plans your requests.")
            ShField("Endpoint", description: "The address of your local brain.") {
                ShInput("Endpoint", text: .constant("ws://localhost:8765"), mono: true)
            }
            ShProgress("Setup", value: 0.65)
            ShSeparator()
            ShCardFooter {
                ShBadge("Preview", variant: .default)
                Button("Save") {}.buttonStyle(ShButtonStyle())
            }
        }
        .frame(width: 350).padding(Theme.Space.s12).background(P.surface)
    }
}
#endif
