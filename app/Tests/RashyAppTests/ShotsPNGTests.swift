import AppKit
import Foundation
import Testing
@testable import RashyApp

/// `--shot NAME --out FILE` names where the PNG goes.
@Test func outOptionNamesTheShotFile() {
    #expect(Shots.outputPath(in: ["RashyApp", "--shot", "popover", "--out", "/tmp/popover.png"])
            == "/tmp/popover.png")
    #expect(Shots.outputPath(in: ["RashyApp", "--shot", "popover"]) == nil)
    #expect(Shots.outputPath(in: ["RashyApp", "--shot", "popover", "--out"]) == nil)
    #expect(Shots.outputPath(in: ["RashyApp", "--shot", "popover", "--out", ""]) == nil)
}

/// A view's own drawing, cached into a bitmap at 2x, becomes a non-empty PNG.
/// No screen capture API is involved, so this needs no TCC grant.
@MainActor @Test func offscreenShotWritesATwoExPNG() throws {
    _ = NSApplication.shared
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100),
                          styleMask: [.borderless], backing: .buffered, defer: false)
    window.contentView = SolidView(frame: NSRect(x: 0, y: 0, width: 200, height: 100))
    window.orderFrontRegardless()
    defer { window.orderOut(nil) }

    let url = FileManager.default.temporaryDirectory
        .appendingPathComponent("rashy-shot-\(UUID().uuidString).png")
    defer { try? FileManager.default.removeItem(at: url) }

    let size = try #require(Shots.writePNG(of: window, to: url.path))
    #expect(size.width == 400)
    #expect(size.height == 200)

    let data = try Data(contentsOf: url)
    #expect(!data.isEmpty)
    let rep = try #require(NSBitmapImageRep(data: data))
    #expect(rep.pixelsWide == 400)
    #expect(rep.pixelsHigh == 200)
    // The view drew: the middle pixel is not transparent.
    let middle = try #require(rep.colorAt(x: 200, y: 100)?.usingColorSpace(.deviceRGB))
    #expect(middle.alphaComponent > 0.9)
}

private final class SolidView: NSView {
    override var isOpaque: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        NSColor.systemOrange.setFill()
        dirtyRect.fill()
    }
}
