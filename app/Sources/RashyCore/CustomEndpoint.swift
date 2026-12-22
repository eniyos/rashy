import CryptoKit
import Foundation

/// A custom OpenAI-compatible server the app can use as its planner. The app
/// launches the brain on the built-in `openai-compatible` vendor with this
/// endpoint's base URL and optional key in the child environment.
public struct CustomEndpoint: Equatable, Sendable {
    public static let providerName = "Custom endpoint"
    public static let vendor = "openai-compatible"
    public static let keychainAccountPrefix = "RASHY_CUSTOM_API_KEY:"
    public static let keyEnv = "OPENAI_COMPATIBLE_API_KEY"
    public static let baseURLEnv = "RASHY_OPENAI_COMPATIBLE_BASE_URL"
    public static let providerEnv = "RASHY_PROVIDER"

    public static let unreadableKeyWarning =
        "Saved in the Keychain, but this build can’t read it (keys are tied to the app’s signature). Paste it again to replace."
    public static let unreadableKeyNote =
        "The API key saved for this endpoint can’t be read by this build. Paste it again in Settings > Models → Custom endpoint."

    public let baseURL: String
    public let model: String

    public init(baseURL: String = "", model: String = "") {
        self.baseURL = baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
        self.model = model.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    public func urlError(allowCleartext: Bool = false) -> String? {
        guard !baseURL.isEmpty else { return "Enter a base URL." }
        guard !baseURL.contains(where: { $0.isWhitespace || $0.isNewline }),
              baseURL.rangeOfCharacter(from: .controlCharacters) == nil,
              !baseURL.contains("\\"),
              let parts = URLComponents(string: baseURL), let scheme = parts.scheme?.lowercased(),
              ["http", "https"].contains(scheme), let host = parts.host, !host.isEmpty,
              parts.url != nil, parts.port.map({ (1...65535).contains($0) }) ?? true else {
            return "Enter a valid http:// or https:// base URL."
        }
        guard parts.user == nil, parts.password == nil, parts.query == nil, parts.fragment == nil else {
            return "Remove credentials, query parameters, and fragments from the base URL."
        }
        let name = host.hasSuffix(".") ? String(host.dropLast()) : host
        if scheme == "http" && !allowCleartext && !Disclosure.isLoopback(host: name) {
            return "Use HTTPS for an endpoint outside this Mac."
        }
        return nil
    }

    public var modelError: String? {
        if model.isEmpty { return "Enter the model ID your server expects." }
        if model.rangeOfCharacter(from: .controlCharacters) != nil { return "Enter a model ID on one line." }
        return nil
    }

    public func normalized(allowCleartext: Bool = false) -> Self? {
        guard urlError(allowCleartext: allowCleartext) == nil, modelError == nil else { return nil }
        var url = baseURL
        while url.hasSuffix("/") { url.removeLast() }
        return Self(baseURL: url, model: model)
    }

    /// The Keychain account for this endpoint's API key: scoped to the base
    /// URL (trailing slashes ignored), not the model.
    public var keychainAccount: String {
        Self.keychainAccount(for: baseURL)
    }

    public static func keychainAccount(for baseURL: String) -> String {
        var url = baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
        while url.hasSuffix("/") { url.removeLast() }
        let digest = SHA256.hash(data: Data(url.utf8)).map { String(format: "%02x", $0) }.joined()
        return keychainAccountPrefix + digest
    }

    /// Whether a key item exists and whether this build can read its value.
    /// `has` checks only the item's attributes, while the brain needs the
    /// value; an ad-hoc rebuild can be refused the value of an older item.
    public enum KeyState: Equatable, Sendable {
        case missing, readable, unreadable
    }

    public static func keyState(account: String, saved: (String) -> Bool,
                                read: ([String]) -> [String: String]) -> KeyState {
        guard saved(account) else { return .missing }
        let value = read([account])[account] ?? ""
        return value.isEmpty ? .unreadable : .readable
    }

    /// Who receives data for this endpoint, named like the disclosure: nil
    /// when the URL is unknown or on this Mac, a placeholder when the URL
    /// cannot be parsed, else the endpoint address itself.
    public static func recipient(baseURL: String?) -> String? {
        guard let raw = baseURL?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else { return nil }
        guard let endpoint = CustomEndpoint(baseURL: raw, model: "model").normalized(allowCleartext: true),
              let host = URLComponents(string: endpoint.baseURL)?.host else {
            return "the brain’s custom endpoint"
        }
        let name = host.hasSuffix(".") ? String(host.dropLast()) : host
        return Disclosure.isLoopback(host: name) ? nil : "the custom endpoint at \(endpoint.baseURL)"
    }

    /// The brain's key table: the other accounts as they are, the endpoint's
    /// saved key renamed to the env var the `openai-compatible` vendor reads.
    public static func brainKeyEntries(accounts: [String], endpoint: CustomEndpoint?,
                                       read: ([String]) -> [String: String]) -> [String: String] {
        guard let endpoint else { return read(accounts) }
        var asked = accounts
        if !asked.contains(endpoint.keychainAccount) { asked.append(endpoint.keychainAccount) }
        var keys = read(asked)
        if let value = keys.removeValue(forKey: endpoint.keychainAccount), !value.isEmpty {
            keys[keyEnv] = value
        }
        return keys
    }

    /// The child environment the app adds for this endpoint: its base URL
    /// and the provider spec, so the app's model wins over a same-vendor
    /// provider in the user's config file.
    public static func extraEnvironment(endpoint: CustomEndpoint) -> [String: String] {
        [baseURLEnv: endpoint.baseURL, providerEnv: "\(vendor):\(endpoint.model)"]
    }
}
