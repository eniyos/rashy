import Foundation

/// The macOS grant that lets Rashy post real mouse and keyboard events
/// (Drive). On macOS 26 and later a preflight alone can stay false forever:
/// the app has to ask once, after the user opts into Drive. Kept pure so the
/// request/preflight decision and the wording are testable without TCC.
public enum PostEventAccess {
    public static let settings = "System Settings > Privacy & Security"

    /// Ask only when the preflight says no. `request` is the system call; a
    /// grant already in place is never prompted again.
    public static func ensure(preflight: () -> Bool, request: () -> Bool) -> Bool {
        preflight() || request()
    }

    /// What System Settings calls the page on `version` (Accessibility, or
    /// System & App Protection Override on macOS 27.3 and later).
    public static func page(_ version: OperatingSystemVersion = ProcessInfo.processInfo.operatingSystemVersion) -> String {
        "\(settings) > \(ControlPermission.name(version))"
    }

    /// At most the overlay's 40 characters.
    public static func short(controlName: String = ControlPermission.name()) -> String {
        controlName == "Accessibility" ? "Allow Accessibility for Drive" : "Allow Drive in Protection Override"
    }

    /// Why Drive cannot act, the exact page to open, and the relaunch macOS
    /// needs before a new grant reaches this copy of the app.
    public static func refusal(version: OperatingSystemVersion = ProcessInfo.processInfo.operatingSystemVersion) -> String {
        let control = ControlPermission.name(version)
        var text = "Drive cannot move the real mouse and keyboard: macOS has not allowed Rashy to post events. "
            + "Open \(settings) > \(control), turn on Rashy (not your terminal), then quit and reopen Rashy. "
            + "If it is already on for Rashy, remove Rashy with - and add this copy with +."
        if let note = ControlPermission.note(version) { text += " " + note }
        return text
    }
}
