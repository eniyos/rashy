import CryptoKit
import Foundation

public struct CustomEndpoint: Equatable, Sendable {
    public static let providerName = "Custom endpoint"
    public static let keyEnv = "RASHY_CUSTOM_API_KEY"
    public static let baseURLEnv = "RASHY_CUSTOM_BASE_URL"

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
        if scheme == "http" && !allowCleartext && !Disclosure.isLoopback(host: host == "localhost." ? "localhost" : host) {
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

    public var keychainAccount: String {
        let digest = SHA256.hash(data: Data(baseURL.utf8)).map { String(format: "%02x", $0) }.joined()
        return Self.keyEnv + ":" + digest
    }
}
