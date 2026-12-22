import Foundation
import Testing
@testable import RashyCore

@Suite struct CustomEndpointKeyCheckTests {
    @Test func planRequestsModelsWhereTheBrainWillSendTheKey() throws {
        guard case .send(let req, let custom) = KeyCheck.customEndpointPlan(baseURL: "https://gw.example/v1/", key: " sk-test \n") else {
            Issue.record("expected a request")
            return
        }
        #expect(custom)
        #expect(req.httpMethod == "GET")
        #expect(req.url?.absoluteString == "https://gw.example/v1/models")
        #expect(req.httpBody == nil)
        #expect(req.timeoutInterval == 10)
        #expect(req.value(forHTTPHeaderField: "Authorization") == "Bearer sk-test")
        #expect(!(req.url?.absoluteString.contains("sk-test") ?? true))

        // No key: the request is still made, without an Authorization header.
        guard case .send(let anon, _) = KeyCheck.customEndpointPlan(baseURL: "http://127.0.0.1:8000/v1/", key: "  ") else {
            Issue.record("expected an anonymous request")
            return
        }
        #expect(anon.url?.absoluteString == "http://127.0.0.1:8000/v1/models")
        #expect(anon.value(forHTTPHeaderField: "Authorization") == nil)

        // Base URLs the brain would refuse are never sent to.
        for base in ["http://gw.example/v1", "https://user:pass@Gw.example/v1", "ftp://gw.example/v1", "",
                     "https://gw.example/v1?token=x"] {
            #expect(KeyCheck.customEndpointPlan(baseURL: base, key: "k") == .saveUnchecked, "\(base)")
        }
        guard case .send(let clear, _) = KeyCheck.customEndpointPlan(baseURL: "http://gw.example/v1", key: "k",
                                                                     allowCleartext: true) else {
            Issue.record("cleartext allowed on purpose")
            return
        }
        #expect(clear.url?.absoluteString == "http://gw.example/v1/models")
    }

    @Test func probeVerdictsAndModelSuggestions() async {
        let body = #"{"object":"list","data":[{"id":"mock-vision"},{"id":"org/model:8b"},{"id":"mock-vision"},{"id":""},{"x":1}]}"#.data(using: .utf8)!
        var requests: [URLRequest] = []
        func probe(base: String = "https://gw.example/v1", key: String = "k",
                   status: Int?, data: Data? = nil) async -> (verdict: KeyCheck.Verdict, models: [String]) {
            await KeyCheck.probeCustomEndpoint(baseURL: base, key: key) { req in
                requests.append(req)
                return (status, data)
            }
        }
        let ok = await probe(status: 200, data: body)
        #expect(ok.verdict == .valid)
        #expect(ok.models == ["mock-vision", "org/model:8b"])
        #expect(requests.last?.url?.absoluteString == "https://gw.example/v1/models")
        #expect(requests.last?.value(forHTTPHeaderField: "Authorization") == "Bearer k")

        let empty = await probe(status: 204)
        #expect(empty.verdict == .valid && empty.models.isEmpty)
        for status in [401, 403] {
            let r = await probe(status: status, data: body)
            #expect(r.verdict == .refused && r.models.isEmpty, "HTTP \(status)")
        }
        for status in [402, 429] {
            let r = await probe(status: status, data: body)
            #expect(r.verdict == .limited && r.models.isEmpty, "HTTP \(status)")
        }
        for status: Int? in [400, 404, 405, 500, nil] {
            let r = await probe(status: status, data: body)
            #expect(r.verdict == .notVerified && r.models.isEmpty, "HTTP \(String(describing: status))")
        }
        #expect(await KeyCheck.checkCustomEndpoint(baseURL: "https://gw.example/v1", key: "k") { _ in (200, nil) } == .valid)

        // Invalid base URLs never reach the network.
        let before = requests.count
        let invalid = await probe(base: "http://gw.example/v1", status: 200, data: body)
        #expect(invalid.verdict == .notVerified && invalid.models.isEmpty)
        #expect(await KeyCheck.checkCustomEndpoint(baseURL: "https://user:pass@gw.example/v1", key: "k") { _ in
            Issue.record("must not send")
            return (200, nil)
        } == .notVerified)
        #expect(requests.count == before)
    }

    @Test func modelIDsParsesTheOpenAICompatibleList() {
        #expect(KeyCheck.modelIDs(from: #"{"data":[{"id":"m2"},{"id":"m1"},{"id":"m2"},{"id":"  "},{"x":1}]}"#.data(using: .utf8)!)
            == ["m2", "m1"])
        #expect(KeyCheck.modelIDs(from: #"{"data":[{"id":" org/model:8b "}]}"#.data(using: .utf8)!) == ["org/model:8b"])
        #expect(KeyCheck.modelIDs(from: Data("not json".utf8)) == nil)
        #expect(KeyCheck.modelIDs(from: Data("{}".utf8)) == nil)
        #expect(KeyCheck.modelIDs(from: Data(#"{"data":[]}"#.utf8)) == nil)
        #expect(KeyCheck.modelIDs(from: Data(#"[{"id":"m"}]"#.utf8)) == nil)
    }

    @Test func messagesSayWhatTheEndpointAnswered() {
        #expect(KeyCheck.message(.valid, keySent: true) == "Endpoint reachable; the key was accepted.")
        #expect(KeyCheck.message(.valid, keySent: false) == "Endpoint reachable (no key sent).")
        #expect(KeyCheck.message(.limited, keySent: true)
            == "The endpoint accepted the key but says it is over its limit or out of credit.")
        #expect(KeyCheck.message(.refused, keySent: true) == "The endpoint refused this key. Check the key and try again.")
        #expect(KeyCheck.message(.unreachable, keySent: true) == "Could not reach the endpoint.")
        #expect(KeyCheck.message(.notVerified, keySent: true)
            == "Saved in the Keychain, not verified: the endpoint gave no usable answer.")
        #expect(KeyCheck.message(.notVerified, keySent: false)
            == "Could not verify the key (the server gave no usable answer).")
    }
}
