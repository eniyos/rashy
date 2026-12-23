import AppKit
import SwiftUI

// SafeChat: a local, deterministic chat target for the Rashy end-to-end test.
// Pick a recipient, type a message, press Send: the message goes nowhere but
// the transcript log file (~/Library/Application Support/SafeChat/transcript.jsonl,
// or SAFECHAT_TRANSCRIPT / --transcript PATH). Closing the window quits.

struct SentMessage: Identifiable {
    let id = UUID()
    let recipient: String
    let message: String
}

final class ChatModel: ObservableObject {
    let recipients = ["Amma", "Appa", "Test Contact"]
    let transcriptURL: URL
    @Published var recipient: String?
    @Published var message = ""
    @Published var sent: [SentMessage] = []
    @Published var status = "Pick a recipient, type a message, then Send."

    init() {
        let env = ProcessInfo.processInfo.environment["SAFECHAT_TRANSCRIPT"]
        var path = env?.isEmpty == false ? env! : ""
        let args = CommandLine.arguments
        if let i = args.firstIndex(of: "--transcript"), i + 1 < args.count {
            path = args[i + 1]
        }
        if path.isEmpty {
            let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            transcriptURL = support.appendingPathComponent("SafeChat/transcript.jsonl")
        } else {
            transcriptURL = URL(fileURLWithPath: (path as NSString).expandingTildeInPath)
        }
    }

    func pick(_ name: String) {
        recipient = name
        status = "Recipient: \(name)"
    }

    func send() {
        let text = message.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let to = recipient else {
            status = "Pick a recipient first."
            return
        }
        guard !text.isEmpty else {
            status = "Type a message first."
            return
        }
        let now = Date()
        let entry: [String: Any] = [
            "time": ISO8601DateFormatter().string(from: now),
            "unix": now.timeIntervalSince1970,
            "recipient": to,
            "message": text,
        ]
        do {
            try FileManager.default.createDirectory(
                at: transcriptURL.deletingLastPathComponent(), withIntermediateDirectories: true)
            if !FileManager.default.fileExists(atPath: transcriptURL.path) {
                guard FileManager.default.createFile(atPath: transcriptURL.path, contents: Data()) else {
                    throw NSError(domain: NSPOSIXErrorDomain, code: Int(EACCES),
                                  userInfo: [NSLocalizedDescriptionKey: "Could not create \(transcriptURL.path)"])
                }
            }
            let data = try JSONSerialization.data(withJSONObject: entry, options: [.sortedKeys])
            var line = Data()
            line.append(data)
            line.append(Data("\n".utf8))
            let handle = try FileHandle(forWritingTo: transcriptURL)
            defer { try? handle.close() }
            try handle.seekToEnd()
            try handle.write(contentsOf: line)
            sent.append(SentMessage(recipient: to, message: text))
            message = ""
            status = "Sent to \(to)."
        } catch {
            status = "Could not write transcript: \(error.localizedDescription)"
        }
    }
}

struct ChatView: View {
    @ObservedObject var model: ChatModel

    private func recipientID(_ name: String) -> String {
        "recipient-" + name.lowercased().replacingOccurrences(of: " ", with: "-")
    }

    var body: some View {
        HStack(alignment: .top, spacing: 0) {
            VStack(alignment: .leading, spacing: 10) {
                Text("Recipients").font(.headline)
                ForEach(model.recipients, id: \.self) { name in
                    Button(action: { model.pick(name) }) {
                        HStack {
                            Text(name)
                            Spacer(minLength: 4)
                            if model.recipient == name {
                                Image(systemName: "checkmark")
                            }
                        }
                        .frame(width: 180)
                    }
                    .buttonStyle(.bordered)
                    .accessibilityIdentifier(recipientID(name))
                    .accessibilityLabel(Text(name))
                }
                Spacer(minLength: 0)
                Text("Local test target. Nothing is sent over the network.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
            .padding(20)
            .frame(width: 240, alignment: .topLeading)
            Divider()
            VStack(alignment: .leading, spacing: 12) {
                Text("SafeChat").font(.system(size: 24, weight: .semibold))
                Text("To: " + (model.recipient ?? "nobody yet"))
                    .font(.headline)
                    .accessibilityIdentifier("recipient-label")
                HStack(spacing: 8) {
                    TextField("Message", text: $model.message)
                        .textFieldStyle(.roundedBorder)
                        .accessibilityIdentifier("message-field")
                        .onSubmit { model.send() }
                    Button("Send") { model.send() }
                        .accessibilityIdentifier("send-button")
                }
                Text(model.status)
                    .font(.system(size: 13))
                    .foregroundStyle(.secondary)
                    .accessibilityIdentifier("status-label")
                Divider()
                Text("Sent this session")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                ScrollView {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(model.sent) { item in
                            Text("To \(item.recipient): \(item.message)")
                                .font(.system(size: 13, design: .monospaced))
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(24)
        }
        .frame(width: 900, height: 700, alignment: .topLeading)
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    let model = ChatModel()
    var window: NSWindow?

    func installMenu() {
        let main = NSMenu()
        let appItem = NSMenuItem()
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "Quit SafeChat", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu
        main.addItem(appItem)
        let editItem = NSMenuItem()
        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editItem.submenu = edit
        main.addItem(editItem)
        NSApp.mainMenu = main
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        installMenu()
        let w = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 900, height: 700),
            styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
        w.title = "SafeChat"
        w.contentView = NSHostingView(rootView: ChatView(model: model))
        w.isReleasedWhenClosed = false
        w.setContentSize(NSSize(width: 900, height: 700))
        w.center()
        w.makeKeyAndOrderFront(nil)
        window = w
        NSApp.activate(ignoringOtherApps: true)
        FileHandle.standardError.write(
            Data("SafeChat: window \(Int(w.frame.width))x\(Int(w.frame.height)) transcript=\(model.transcriptURL.path)\n".utf8))
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}

let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.regular)
app.run()
