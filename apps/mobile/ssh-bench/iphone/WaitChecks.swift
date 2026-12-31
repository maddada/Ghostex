import Darwin
import Foundation

/// Who waits when a computer stops answering, against a real sshd: a terminal that opens must not hold its connection,
/// and dials that hang must not hold the rest of the app. Arguments: port, private key file, user name, the sshd's pid, and
/// the port of a second sshd, which changes the keys after every 64 KB.
@main
enum WaitChecks {
    nonisolated(unsafe) static var failed = 0
    static let arguments = CommandLine.arguments

    struct Failed: Error, CustomStringConvertible {
        let description: String
    }

    static func main() {
        check("a terminal opens and its command runs") {
            let connection = try connected(timeout: 5)
            let text = try value { () async throws -> String in
                var text = ""
                for await data in try await connection.startShell(cols: 80, rows: 24, startupCommand: "echo hello").stream {
                    text += String(decoding: data, as: UTF8.self)
                }
                return text
            }
            try require(text.contains("hello"), "it said \"\(text)\"")
        }
        check("two terminals and a command at the same time") {
            let connection = try connected(timeout: 5)
            let all = try value { () async throws -> [String] in
                async let first = connection.startShell(cols: 80, rows: 24, startupCommand: "sleep 1")
                async let second = connection.startShell(cols: 80, rows: 24, startupCommand: "sleep 1")
                async let said = connection.execute("echo there").stdout
                return try await ["\(first.id)", "\(second.id)", said]
            }
            try require(all[0] != all[1] && all[2].contains("there"), "\(all)")
        }
        check("terminals open while the keys change again and again") {
            let connection = try connected(timeout: 5, port: Int(arguments[5])!)
            let much = Task.detached { try await connection.execute("head -c 3000000 /dev/zero | tr '\\0' x").stdout.utf8.count }
            for _ in 0..<5 {
                let opened = DispatchSemaphore(value: 0)
                Task.detached {
                    if (try? await connection.startShell(cols: 80, rows: 24, startupCommand: "sleep 1")) != nil { opened.signal() }
                }
                try atOnce("isConnected") { _ = await connection.isConnected }
                try require(opened.wait(timeout: .now() + 5) == .success, "a terminal did not open")
            }
            let got = try value { try await much.value }
            try require(got == 3_000_000, "\(got) bytes came")
        }
        check("a computer goes silent while a terminal opens: nobody else waits") {
            let connection = try connected(timeout: 5)
            signalSessions(SIGSTOP)
            Task.detached { _ = try? await connection.startShell(cols: 80, rows: 24) }
            Thread.sleep(forTimeInterval: 0.3)
            try atOnce("isConnected") { _ = await connection.isConnected }
            try atOnce("linkStats") { _ = connection.linkStats() }
            try atOnce("releaseForwards") { _ = await connection.releaseForwards(goesOn: true) }
        }
        check("that terminal fails by itself, and the connection counts as lost") {
            let connection = try connected(timeout: 2)
            signalSessions(SIGSTOP)
            var opened = false
            let ms = took { if (try? await connection.startShell(cols: 80, rows: 24)) != nil { opened = true } }
            try require(!opened && (1_500...4_000).contains(ms), "opened \(opened), after \(ms) ms")
            try require(try !value { await connection.isConnected }, "still connected")
        }
        check("a connection that is closed while a terminal opens ends it at once") {
            let connection = try connected(timeout: 5)
            signalSessions(SIGSTOP)
            let ended = DispatchSemaphore(value: 0)
            Task.detached {
                _ = try? await connection.startShell(cols: 80, rows: 24)
                ended.signal()
            }
            Thread.sleep(forTimeInterval: 0.3)
            // As the module does it.
            connection.interrupt()
            try atOnce("disconnect") { await connection.disconnect() }
            try require(ended.wait(timeout: .now() + 1) == .success, "the terminal still waits")
        }
        check("more dials hang in the handshake than there are cores: the rest goes on") {
            let silent = try SilentServer()
            let dials = (0..<ProcessInfo.processInfo.activeProcessorCount + 2).map { _ in connection(silent.port, timeout: 6) }
            for dial in dials { Task.detached { try? await dial.connect() } }
            Thread.sleep(forTimeInterval: 0.7)
            defer { for dial in dials { dial.cancelDial() } }
            try atOnce("a task of its own") {}
        }
        KnownHostsManager.shared.removeAll()
        print("\(failed) failed")
        exit(failed > 0 ? 1 : 0)
    }

    // MARK: Parts

    static func check(_ name: String, _ body: () throws -> Void) {
        do {
            try body()
            print("ok      \(name)")
        } catch {
            failed += 1
            print("FAILED  \(name): \(error)")
        }
        signalSessions(SIGKILL)
    }

    static func require(_ holds: Bool, _ otherwise: String) throws {
        if !holds { throw Failed(description: otherwise) }
    }

    static func connection(_ port: Int, timeout: TimeInterval) -> SSHConnection {
        let key = (try? String(contentsOfFile: arguments[2], encoding: .utf8)) ?? ""
        var config = SSHConnectionConfig(
            machineId: "one", host: "127.0.0.1", port: port, username: arguments[3],
            credentials: SSHCredentials(privateKey: key)
        )
        config.connectionTimeout = timeout
        return SSHConnection(config: config)
    }

    static func connected(timeout: TimeInterval, port: Int = Int(arguments[1])!) throws -> SSHConnection {
        let made = connection(port, timeout: timeout)
        do { try value { try await made.connect() } } catch {
            print("NO CONNECTION  \(error)")
            exit(4)
        }
        return made
    }

    /// How long `work` takes, in ms. One that is still out after 8 s counts as 8 s.
    static func took(_ work: @escaping () async -> Void) -> Int {
        let start = Date()
        let done = DispatchSemaphore(value: 0)
        Task.detached {
            await work()
            done.signal()
        }
        _ = done.wait(timeout: .now() + 8)
        return Int(Date().timeIntervalSince(start) * 1_000)
    }

    static func atOnce(_ what: String, _ work: @escaping () async -> Void) throws {
        let ms = took(work)
        print("        \(what) took \(ms) ms")
        try require(ms < 250, "\(what) took \(ms) ms")
    }

    static func value<T>(_ work: @escaping () async throws -> T) throws -> T {
        var result: Result<T, Error> = .failure(Failed(description: "no answer after 15 s"))
        let done = DispatchSemaphore(value: 0)
        Task.detached {
            do { result = .success(try await work()) } catch { result = .failure(error) }
            done.signal()
        }
        guard done.wait(timeout: .now() + 15) == .success else { throw Failed(description: "no answer after 15 s") }
        return try result.get()
    }

    /// The sshd's processes for its connections, not the one that listens.
    static func signalSessions(_ signal: Int32) {
        var parents = [arguments[4]]
        while let parent = parents.popLast() {
            let pgrep = Process()
            let output = Pipe()
            pgrep.executableURL = URL(fileURLWithPath: "/usr/bin/pgrep")
            pgrep.arguments = ["-P", parent]
            pgrep.standardOutput = output
            guard (try? pgrep.run()) != nil else { return }
            let children = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
                .split(separator: "\n").map(String.init)
            pgrep.waitUntilExit()
            for child in children { kill(pid_t(child)!, signal) }
            parents += children
        }
    }
}

/// Takes connections and never says a word.
final class SilentServer {
    let port: Int
    private let listener: Int32

    init() throws {
        listener = socket(AF_INET, SOCK_STREAM, 0)
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        let bound = withUnsafeMutablePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(listener, $0, length) == 0 && listen(listener, 64) == 0 && getsockname(listener, $0, &length) == 0
            }
        }
        guard bound else { throw WaitChecks.Failed(description: "no silent server: \(errno)") }
        port = Int(UInt16(bigEndian: address.sin_port))
    }

    deinit { close(listener) }
}
