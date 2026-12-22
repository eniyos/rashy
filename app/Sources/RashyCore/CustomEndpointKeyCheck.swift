import Foundation

/// Connection and key checks for a custom OpenAI-compatible endpoint: one
/// `GET <base>/models` where the brain will send the key. No screenshot, no
/// prompt, nothing billed. A base URL the brain would refuse is never sent
/// to.
extension KeyCheck {
    /// The check request for a custom endpoint. Invalid base URLs (the
    /// brain would refuse them) save without sending anything.
    public static func customEndpointPlan(baseURL: String, key: String,
                                          allowCleartext: Bool = false) -> Plan {
        guard let endpoint = CustomEndpoint(baseURL: baseURL, model: "model")
            .normalized(allowCleartext: allowCleartext), let url = URL(string: endpoint.baseURL + "/models")
        else { return .saveUnchecked }
        var req = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 10)
        req.httpMethod = "GET"
        let token = key.trimmingCharacters(in: .whitespacesAndNewlines)
        if !token.isEmpty { req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        return .send(req, custom: true)
    }

    /// Probes the endpoint and returns the verdict with any model ids the
    /// server listed. 2xx valid, 401/403 refused, 402/429 limited, anything
    /// else not verified. `send` is the network (URLSession in the app, a
    /// stub in tests).
    public static func probeCustomEndpoint(baseURL: String, key: String, allowCleartext: Bool = false,
                                           send: (URLRequest) async -> (status: Int?, data: Data?))
        async -> (verdict: Verdict, models: [String]) {
        switch customEndpointPlan(baseURL: baseURL, key: key, allowCleartext: allowCleartext) {
        case .send(let req, let custom):
            let (status, data) = await send(req)
            let result = verdict(status: status, custom: custom)
            let models = result == .valid ? (data.flatMap { modelIDs(from: $0) } ?? []) : []
            return (result, models)
        case .saveUnchecked, .none:
            return (.notVerified, [])
        }
    }

    public static func checkCustomEndpoint(baseURL: String, key: String, allowCleartext: Bool = false,
                                           send: (URLRequest) async -> (status: Int?, data: Data?)) async -> Verdict {
        await probeCustomEndpoint(baseURL: baseURL, key: key, allowCleartext: allowCleartext, send: send).verdict
    }

    /// Model ids from an OpenAI-compatible `GET /models` answer
    /// (`{"data": [{"id": "..."}]}`); nil when there are none.
    public static func modelIDs(from data: Data) -> [String]? {
        guard let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let items = root["data"] as? [[String: Any]] else { return nil }
        var seen = Set<String>()
        var out: [String] = []
        for item in items {
            guard let raw = item["id"] as? String else { continue }
            let id = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if !id.isEmpty, seen.insert(id).inserted { out.append(id) }
        }
        return out.isEmpty ? nil : out
    }

    public static func message(_ verdict: Verdict, keySent: Bool) -> String {
        switch verdict {
        case .valid:
            return keySent ? "Endpoint reachable; the key was accepted." : "Endpoint reachable (no key sent)."
        case .limited:
            return "The endpoint accepted the key but says it is over its limit or out of credit."
        case .refused:
            return "The endpoint refused this key. Check the key and try again."
        case .unreachable:
            return "Could not reach the endpoint."
        case .notVerified:
            return keySent
                ? "Saved in the Keychain, not verified: the endpoint gave no usable answer."
                : "Could not verify the key (the server gave no usable answer)."
        }
    }
}
