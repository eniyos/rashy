import Foundation

/// Plain license and attribution text bundled in Rashy.app's Resources, shown
/// from Settings > About. The same files ship at the root of the DMG and in
/// the MSI and AppImage.
enum Licenses {
    static func text(bundle: Bundle = .main) -> String {
        ["LICENSE", "NOTICE"].compactMap { name in
            bundle.url(forResource: name, withExtension: nil).flatMap { try? String(contentsOf: $0, encoding: .utf8) }
        }.joined(separator: "\n\n")
    }
}
