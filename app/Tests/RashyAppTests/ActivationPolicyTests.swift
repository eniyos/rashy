import AppKit
import Foundation
import Testing
@testable import RashyApp

/// Rashy is a regular app: it shows in the Dock and Cmd+Tab alongside its
/// menu-bar status item. LSUIElement would hide it from both.
@Test func normalLaunchUsesRegularActivationPolicy() {
    #expect(AppDelegate.activationPolicy == .regular)
}

@Test func infoPlistDoesNotMakeRashyAnAgentApp() throws {
    let plist = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()  // RashyAppTests
        .deletingLastPathComponent()  // Tests
        .deletingLastPathComponent()  // app
        .appendingPathComponent("Resources/Rashy-Info.plist")
    let data = try Data(contentsOf: plist)
    let info = try #require(
        try PropertyListSerialization.propertyList(from: data, options: [], format: nil) as? [String: Any])
    #expect(info["LSUIElement"] as? Bool != true,
            "LSUIElement would make Rashy a menu-bar-only agent with no Dock icon")
    #expect(info["CFBundleIconFile"] as? String == "AppIcon")
}
