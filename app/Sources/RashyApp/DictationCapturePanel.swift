import AppKit
import RashyCore

/// The focused capture field an external dictation app pastes into. A thin
/// surface so AppState's flow is tested without opening a window.
protocol DictationCaptureSurface: AnyObject {
    var text: String { get }
    func show(status: String, onCancel: @escaping () -> Void)
    func update(status: String)
    func hide()
}

/// A small floating Rashy panel with a focused text field. It is key and
/// focused before the dictation provider starts and stays so until the paste
/// lands; Esc, the close button, or losing focus cancels the dictation so a
/// late paste can never land in another app.
final class DictationCapturePanel: NSObject, DictationCaptureSurface, NSWindowDelegate {
    private var panel: NSPanel?
    private var field: NSTextField?
    private var statusLabel: NSTextField?
    private var monitor: Any?
    private var onCancel: (() -> Void)?
    private var hiding = false
    private var active = false

    var text: String {
        if let editor = field?.currentEditor() as? NSTextView { return editor.string }
        return field?.stringValue ?? ""
    }

    func show(status: String, onCancel: @escaping () -> Void) {
        self.onCancel = onCancel
        hiding = false
        active = false
        let size = NSSize(width: 480, height: 100)
        let screen = NSScreen.main
        let visible = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let origin = CGPoint(x: (visible.midX - size.width / 2).rounded(),
                             y: (visible.maxY - size.height - 96).rounded())
        let p = NSPanel(contentRect: NSRect(origin: origin, size: size),
                        styleMask: [.titled, .closable], backing: .buffered, defer: false)
        p.title = DictationCopy.panelTitle
        p.level = .floating
        p.hidesOnDeactivate = false
        p.isReleasedWhenClosed = false
        p.isMovableByWindowBackground = true
        p.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        p.setAccessibilityLabel(DictationCopy.panelTitle)
        p.delegate = self

        let root = NSVisualEffectView(frame: NSRect(origin: .zero, size: size))
        root.material = .popover
        root.blendingMode = .behindWindow
        root.state = .active

        let title = NSTextField(labelWithString: DictationCopy.panelTitle)
        title.font = .systemFont(ofSize: 12, weight: .semibold)
        title.textColor = .labelColor
        title.translatesAutoresizingMaskIntoConstraints = false
        let statusLabel = NSTextField(labelWithString: status)
        statusLabel.font = .systemFont(ofSize: 11)
        statusLabel.textColor = .secondaryLabelColor
        statusLabel.translatesAutoresizingMaskIntoConstraints = false
        let field = NSTextField(frame: .zero)
        field.font = .systemFont(ofSize: 18)
        field.placeholderString = DictationCopy.fieldPrompt
        field.isEditable = true
        field.isSelectable = true
        field.isEnabled = true
        field.stringValue = ""
        field.setAccessibilityLabel(DictationCopy.fieldPrompt)
        field.translatesAutoresizingMaskIntoConstraints = false
        root.addSubview(title)
        root.addSubview(statusLabel)
        root.addSubview(field)
        NSLayoutConstraint.activate([
            title.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 16),
            title.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -16),
            title.topAnchor.constraint(equalTo: root.topAnchor, constant: 10),
            statusLabel.leadingAnchor.constraint(equalTo: title.leadingAnchor),
            statusLabel.trailingAnchor.constraint(equalTo: title.trailingAnchor),
            statusLabel.topAnchor.constraint(equalTo: title.bottomAnchor, constant: 2),
            field.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 16),
            field.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -16),
            field.topAnchor.constraint(equalTo: statusLabel.bottomAnchor, constant: 8),
            field.heightAnchor.constraint(equalToConstant: 32),
        ])
        p.contentView = root

        self.panel = p
        self.field = field
        self.statusLabel = statusLabel
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] e in
            guard let self, self.panel?.isKeyWindow == true else { return e }
            if e.keyCode == Shortcut.escapeKeyCode,
               Shortcut.modifiers(fromFlags: UInt64(e.modifierFlags.rawValue)).isEmpty {
                self.cancel()
                return nil
            }
            return e
        }

        NSApp.activate(ignoringOtherApps: true)
        p.makeKeyAndOrderFront(nil)
        p.makeFirstResponder(field)
        field.selectText(nil)
        active = true
    }

    func update(status: String) {
        statusLabel?.stringValue = status
    }

    func hide() {
        guard !hiding else { return }
        hiding = true
        active = false
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        panel?.orderOut(nil)
        panel?.close()
        panel = nil
        field = nil
        statusLabel = nil
        onCancel = nil
    }

    private func cancel() {
        guard !hiding else { return }
        if let onCancel {
            onCancel()
        } else {
            hide()
        }
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        if !hiding, active {
            cancel()
            return false
        }
        return true
    }

    func windowDidResignKey(_ notification: Notification) {
        if active, !hiding, (notification.object as? NSWindow) === panel {
            cancel()
        }
    }

    deinit {
        if let monitor { NSEvent.removeMonitor(monitor) }
    }
}
