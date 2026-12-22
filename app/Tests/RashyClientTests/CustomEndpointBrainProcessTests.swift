import Darwin
import Foundation
import Testing
@testable import RashyClient
@testable import RashyCore

/// The Custom endpoint brain launch: `--app-provider openai-compatible:<model>`
/// with `RASHY_OPENAI_COMPATIBLE_BASE_URL`, `OPENAI_COMPATIBLE_API_KEY` and
/// `RASHY_PROVIDER` in the child environment, and a real HTTP key check
/// against a local mock OpenAI-compatible server.
@Suite(.serialized) struct CustomEndpointBrainProcessTests {
    static let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent().deletingLastPathComponent().path
    static let venvPython = root + "/.venv/bin/python"
    static var hasVenv: Bool { FileManager.default.isExecutableFile(atPath: venvPython) }
    static var python: String? {
        if hasVenv { return venvPython }
        return FileManager.default.isExecutableFile(atPath: "/usr/bin/python3") ? "/usr/bin/python3" : nil
    }
    static let spec = "openai-compatible:mock-vision"

    func scratchLog(_ name: String) -> URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("rashy-test-\(name)-\(UUID().uuidString).log")
    }

    func freePort() -> Int {
        for _ in 0..<20 {
            let p = Int.random(in: 20000...40000)
            if !BrainProcess.listening(host: "127.0.0.1", port: p) { return p }
        }
        return 28766
    }

    func repoBrain(_ name: String) -> BrainProcess {
        let b = BrainProcess()
        b.install = BrainLaunch.Install(python: Self.venvPython, root: Self.root)
        b.logURL = scratchLog(name)
        b.baseEnvironment = ProcessInfo.processInfo.environment.filter { !$0.key.hasSuffix("_API_KEY") }
        return b
    }

    func ensure(_ b: BrainProcess, url: String, spec: String, extra: [String: String],
                keys: @escaping () -> [String: String]) -> BrainProcess.Outcome {
        let lock = NSLock()
        var out: BrainProcess.Outcome?
        b.ensure(brainURL: url, providerSpec: spec, extraEnvironment: extra, keys: keys) { o in lock.withLock { out = o } }
        let deadline = Date().addingTimeInterval(30)
        while lock.withLock({ out }) == nil, Date() < deadline {
            if Thread.isMainThread { RunLoop.main.run(until: Date().addingTimeInterval(0.05)) } else { Thread.sleep(forTimeInterval: 0.02) }
        }
        return lock.withLock { out } ?? .failed("timeout")
    }

    func ensure(_ b: BrainProcess, port: Int, spec: String, extra: [String: String],
                keys: @escaping () -> [String: String]) -> BrainProcess.Outcome {
        ensure(b, url: "ws://127.0.0.1:\(port)/v1/session", spec: spec, extra: extra, keys: keys)
    }

    @Test func launchUsesTheOpenAICompatibleSpecAndEndpointEnvironment() throws {
        let app = "/src/rashy/app/build/Rashy.app"
        let cmd = try BrainLaunch.command(install: .init(python: "/x/.venv/bin/python", root: "/x"), bundlePath: app,
                                          uvCandidates: [], host: "127.0.0.1", port: 8765, providerSpec: Self.spec,
                                          exists: { ["/x/.venv/bin/python", "/x/pyproject.toml"].contains($0) })
        let flag = try #require(cmd.arguments.firstIndex(of: "--app-provider"))
        #expect(cmd.arguments[flag + 1] == Self.spec)

        let endpoint = try #require(CustomEndpoint(baseURL: "https://gpu.example/v1/", model: "mock-vision").normalized())
        let env = BrainLaunch.childEnvironment(
            base: ["PATH": "/usr/bin", CustomEndpoint.baseURLEnv: "http://stale.invalid/v1",
                   CustomEndpoint.providerEnv: "openai:stale", CustomEndpoint.keyEnv: "inherited"],
            keys: [CustomEndpoint.keyEnv: "test-key"], ownerToken: "tok",
            extraEnvironment: CustomEndpoint.extraEnvironment(endpoint: endpoint))
        #expect(env[CustomEndpoint.baseURLEnv] == "https://gpu.example/v1")
        #expect(env[CustomEndpoint.providerEnv] == Self.spec)
        #expect(env[CustomEndpoint.keyEnv] == "test-key")
        #expect(env["RASHY_APP_KEYS"] == CustomEndpoint.keyEnv)
        #expect(env["PATH"] == "/usr/bin")
    }

    @Test(.enabled(if: CustomEndpointBrainProcessTests.hasVenv))
    func endpointEnvironmentReachesTheBrainAndRestartsOnBaseURLChange() throws {
        let b = repoBrain("custom-endpoint")
        let port = freePort()
        let extra = ["RASHY_OPENAI_COMPATIBLE_BASE_URL": "http://127.0.0.1:8000/v1", "RASHY_PROVIDER": Self.spec]
        let keys: () -> [String: String] = { ["OPENAI_COMPATIBLE_API_KEY": "test-key"] }
        #expect(ensure(b, port: port, spec: Self.spec, extra: extra, keys: keys) == .started, "log: \(b.logTail())")
        let first = try #require(b.process?.processIdentifier)
        let log = b.logTail()
        #expect(log.contains("provider=openai-compatible:mock-vision"), "log: \(log)")
        #expect(!log.contains("model openai-compatible:mock-vision needs"), "log: \(log)")
        #expect(!log.contains("test-key"))
        #expect(b.process?.environment?["RASHY_OPENAI_COMPATIBLE_BASE_URL"] == "http://127.0.0.1:8000/v1")
        #expect(b.process?.environment?["RASHY_PROVIDER"] == Self.spec)
        #expect(b.process?.environment?["OPENAI_COMPATIBLE_API_KEY"] == "test-key")
        #expect(b.process?.environment?["RASHY_APP_KEYS"] == "OPENAI_COMPATIBLE_API_KEY")

        // Same settings: same brain.
        #expect(ensure(b, port: port, spec: Self.spec, extra: extra, keys: keys) == .started)
        #expect(b.process?.processIdentifier == first)

        // A new base URL restarts the brain with the new endpoint.
        let moved = ["RASHY_OPENAI_COMPATIBLE_BASE_URL": "http://127.0.0.1:8001/v1", "RASHY_PROVIDER": Self.spec]
        #expect(ensure(b, port: port, spec: Self.spec, extra: moved, keys: keys) == .started, "log: \(b.logTail())")
        #expect(b.process?.processIdentifier != first)
        #expect(b.process?.environment?["RASHY_OPENAI_COMPATIBLE_BASE_URL"] == "http://127.0.0.1:8001/v1")
        b.stop()
    }

    static func send(_ request: URLRequest) async -> (status: Int?, data: Data?) {
        let session = URLSession(configuration: .ephemeral)
        defer { session.finishTasksAndInvalidate() }
        guard let (data, response) = try? await session.data(for: request),
              let http = response as? HTTPURLResponse else { return (nil, nil) }
        return (http.statusCode, data)
    }

    @Test(.enabled(if: CustomEndpointBrainProcessTests.python != nil))
    func keyCheckAgainstALocalMockOpenAICompatibleServer() async throws {
        let python = try #require(Self.python)
        let port = freePort()
        let script = """
        import json, sys
        from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_GET(self):
                if self.path != "/v1/models":
                    self.send_response(404)
                    self.end_headers()
                    return
                if self.headers.get("authorization") != "Bearer good-key":
                    self.send_response(401)
                    self.send_header("content-type", "application/json")
                    self.send_header("content-length", "21")
                    self.end_headers()
                    self.wfile.write(b'{"error":{"message":')
                    return
                body = json.dumps({"object": "list", "data": [{"id": "mock-vision"}]}).encode()
                self.send_response(200)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Handler).serve_forever()
        """
        let file = FileManager.default.temporaryDirectory
            .appendingPathComponent("rashy-mock-openai-\(UUID().uuidString).py")
        try script.write(to: file, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: file) }
        let process = Process()
        process.executableURL = URL(fileURLWithPath: python)
        process.arguments = [file.path, String(port)]
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()
        defer {
            if process.isRunning { process.terminate() }
            process.waitUntilExit()
        }
        let deadline = Date().addingTimeInterval(5)
        while !BrainProcess.listening(host: "127.0.0.1", port: port), Date() < deadline {
            Thread.sleep(forTimeInterval: 0.05)
        }
        #expect(BrainProcess.listening(host: "127.0.0.1", port: port))
        let base = "http://127.0.0.1:\(port)/v1"
        let ok = await KeyCheck.probeCustomEndpoint(baseURL: base, key: "good-key", send: Self.send)
        #expect(ok.verdict == .valid)
        #expect(ok.models == ["mock-vision"])
        let refused = await KeyCheck.probeCustomEndpoint(baseURL: base, key: "wrong-key", send: Self.send)
        #expect(refused.verdict == .refused && refused.models.isEmpty)
        let anonymous = await KeyCheck.probeCustomEndpoint(baseURL: base, key: "", send: Self.send)
        #expect(anonymous.verdict == .refused)
        // A wrong path answers 404: not verified, not a refusal.
        let wrongPath = await KeyCheck.probeCustomEndpoint(baseURL: base + "/other", key: "good-key", send: Self.send)
        #expect(wrongPath.verdict == .notVerified)
    }
}
