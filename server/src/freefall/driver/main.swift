// Ghostex's Freefall driver: Freefall's own client stack (screen capture, actions, the on-screen
// companion and confirmations, the microphone) driven by the Ghostex desktop app.
//
// Freefall is by Walid Boulanouar and contributors, MIT license:
// https://github.com/walidboulanouar/freefall
//
// The desktop starts it with the brain's address and the session's settings, writes one JSON
// command per line on stdin, and reads one JSON event per line on stdout. It exits when stdin
// closes, so a closed or crashed Ghostex never leaves it running. FREEFALL_OWNER_TOKEN in its
// environment proves to the brain that this is the app that started it.
//
//   ghostex-freefall --brain URL --mode dry-run|background|drive [--drive-consent]
//                    [--target-app NAME] [--live-provider SPEC] [--start live|ask]
//
// Commands: {"cmd":"live","on":true}  {"cmd":"talk","down":true}  {"cmd":"text","text":"..."}
//           {"cmd":"mode","mode":"background"}  {"cmd":"mute","on":true}  {"cmd":"stop"}
//           {"cmd":"confirm","id":"...","approved":true}  {"cmd":"quit"}
// Events:   {"ev":"status",...} {"ev":"live",...} {"ev":"transcript",...} {"ev":"label",...}
//           {"ev":"say",...} {"ev":"task",...} {"ev":"cmd",...} {"ev":"error",...}
//           {"ev":"level",...} {"ev":"permissions",...} {"ev":"mode",...} {"ev":"listening",...}
//           {"ev":"confirm",...} {"ev":"confirm_done",...}
import AppKit
import AVFoundation
import Combine
import FreefallClient
import FreefallCore

func emit(_ fields: [String: Any]) {
    guard JSONSerialization.isValidJSONObject(fields),
          let data = try? JSONSerialization.data(withJSONObject: fields),
          let line = String(data: data, encoding: .utf8) else { return }
    FileHandle.standardOutput.write((line + "\n").data(using: .utf8)!)
}

struct Options {
    var brain = URL(string: Freefall.defaultBrainURL)!
    var mode: InputMode = .background
    var driveConsent = false
    var targetApp: String?
    var liveProvider: String?
    var startLive = true
    /// Read once and taken out of the environment, so nothing started from here inherits it.
    let ownerToken: String?

    init(_ argv: [String]) {
        ownerToken = ProcessInfo.processInfo.environment["FREEFALL_OWNER_TOKEN"].flatMap { $0.isEmpty ? nil : $0 }
        unsetenv("FREEFALL_OWNER_TOKEN")
        var i = 0
        while i < argv.count {
            let key = argv[i]
            let value = i + 1 < argv.count ? argv[i + 1] : ""
            switch key {
            case "--brain": if let u = URL(string: value) { brain = u }; i += 1
            case "--mode": mode = InputMode(rawValue: value) ?? .background; i += 1
            case "--drive-consent": driveConsent = true
            case "--target-app": targetApp = value.isEmpty ? nil : value; i += 1
            case "--live-provider": liveProvider = value.isEmpty ? nil : value; i += 1
            case "--start": startLive = value != "ask"; i += 1
            default: break
            }
            i += 1
        }
        if mode == .drive && !driveConsent { mode = .background }
    }
}

final class Driver {
    var options: Options
    let overlay = OverlayController()
    let mic = MicStreamer()
    var session: ClientSession?
    var connected = false
    /// Live is on: the microphone streams to the live model the whole time (unless muted).
    var live = false
    var muted = false
    /// Ask mode: the talk button is held.
    var listening = false
    var audioSeq: UInt32 = 0
    var lastLevel = Date.distantPast
    var pendingText: [String] = []
    /// Tracks the currently displayed overlay confirmation so desktop and phone stay in sync.
    var activeConfirmID: String?
    var confirmCancellable: AnyCancellable?

    init(_ options: Options) {
        self.options = options
        self.live = options.startLive
    }

    func start() {
        emit([
            "ev": "permissions",
            "screen": CGPreflightScreenCaptureAccess(),
            "accessibility": AXPermission.trusted,
            "microphone": MicStreamer.permission == .authorized,
        ])
        confirmCancellable = overlay.model.$confirm.sink { [weak self] confirm in
            guard let self else { return }
            if let c = confirm {
                if self.activeConfirmID != c.id {
                    self.activeConfirmID = c.id
                    emit(["ev": "confirm", "id": c.id, "summary": c.summary])
                }
            } else if let prev = self.activeConfirmID {
                // BuddyModel.answerConfirm clears `confirm` right before invoking `onConfirm`.
                // Wait one main-queue turn so `onConfirm` can emit the true approval result first;
                // if `activeConfirmID` is still set, the confirmation was cleared without an answer.
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.activeConfirmID == prev else { return }
                    self.activeConfirmID = nil
                    emit(["ev": "confirm_done", "id": prev, "approved": false])
                }
            }
        }
        overlay.show()
        connect()
        if live { openMic() }
        emit(["ev": "mode", "mode": options.mode.rawValue, "live": live])
    }

    func connect() {
        session?.close()
        connected = false
        overlay.model.confirm = nil
        var cfg = SessionConfig()
        cfg.brainURL = options.brain
        cfg.mode = options.mode
        cfg.driveConsent = options.driveConsent
        cfg.ownerToken = options.ownerToken
        cfg.targetApp = options.targetApp
        // Keep to one app: only that app is captured. Without this Freefall 0.3 streams the whole
        // screen even with a target app set.
        cfg.captureMode = options.targetApp == nil ? .screen : .app
        cfg.speakLive = true
        let s = ClientSession(config: cfg, overlay: overlay)
        s.microphoneOpen = { [weak self] in
            guard let self else { return false }
            return self.listening || (self.live && !self.muted)
        }
        s.events.connected = { [weak self, weak s] created in
            guard let self, let s, self.session === s else { return }
            self.connected = true
            emit(["ev": "status", "state": "connected", "provider": created.provider ?? ""])
            let queued = self.pendingText
            self.pendingText.removeAll()
            queued.forEach { s.sendText($0) }
            if self.live { s.startLive(provider: self.options.liveProvider) }
        }
        s.events.disconnected = { [weak self, weak s] why in
            guard let self, let s, self.session === s else { return }
            self.connected = false
            emit(["ev": "status", "state": "disconnected", "reason": why])
        }
        s.events.liveState = { l in
            var fields: [String: Any] = ["ev": "live", "on": l.on]
            if let p = l.provider { fields["provider"] = p }
            if let e = l.error { fields["error"] = e }
            emit(fields)
        }
        s.events.liveTranscript = { t in
            emit(["ev": "transcript", "role": t.role, "text": t.text, "final": t.final ?? false])
        }
        s.events.label = { l in
            var fields: [String: Any] = ["ev": "label", "label": l.label]
            if let d = l.detail { fields["detail"] = d }
            emit(fields)
        }
        s.events.say = { emit(["ev": "say", "text": $0]) }
        s.events.task = { t in emit(["ev": "task", "id": t.task_id, "state": t.state, "title": t.title]) }
        s.events.error = { e in emit(["ev": "error", "code": e.code, "message": e.message]) }
        s.events.commandDone = { c, out in
            var fields: [String: Any] = ["ev": "cmd", "line": c.line, "ok": out.ok, "via": out.via]
            if let e = out.error { fields["error"] = e }
            emit(fields)
        }
        emit(["ev": "status", "state": "connecting"])
        session = s
        s.start()
        let sendConfirm = overlay.model.onConfirm
        overlay.model.onConfirm = { [weak self] id, approved in
            sendConfirm?(id, approved)
            guard let self else { return }
            if self.activeConfirmID == id {
                self.activeConfirmID = nil
            }
            emit(["ev": "confirm_done", "id": id, "approved": approved])
        }
    }

    func micHandlers() {
        mic.onLevel = { [weak self] level in
            DispatchQueue.main.async {
                guard let self else { return }
                self.overlay.model.setMicLevel(level)
                if Date().timeIntervalSince(self.lastLevel) > 0.1 {
                    self.lastLevel = Date()
                    emit(["ev": "level", "level": level])
                }
            }
        }
        mic.onChunk = { [weak self] chunk in
            DispatchQueue.main.async {
                guard let self, self.live || self.listening else { return }
                self.audioSeq &+= 1
                self.session?.sendAudio(chunk, seq: self.audioSeq)
            }
        }
    }

    func openMic() {
        guard !muted else { return }
        micHandlers()
        do {
            try mic.start()
            overlay.model.set(state: .listening)
        } catch {
            emit(["ev": "error", "code": "microphone", "message": "The microphone isn't available."])
        }
    }

    func setLive(_ on: Bool) {
        if on == live { return }
        if on {
            if listening { talk(false) }
            live = true
            openMic()
            if connected { session?.startLive(provider: options.liveProvider) }
        } else {
            live = false
            mic.stop()
            overlay.model.setMicLevel(0)
            session?.stopLive()
            overlay.model.set(state: .idle)
        }
        emit(["ev": "mode", "mode": options.mode.rawValue, "live": live])
    }

    func talk(_ down: Bool) {
        guard !live else { return }
        if down {
            guard !listening else { return }
            session?.resumeInput()
            listening = true
            openMic()
        } else {
            guard listening else { return }
            mic.stop()
            listening = false
            session?.endAudio()
            overlay.model.set(state: .thinking)
        }
        emit(["ev": "listening", "on": listening])
    }

    func setMuted(_ on: Bool) {
        muted = on
        if !live { return }
        if on {
            mic.stop()
            overlay.model.setMicLevel(0)
        } else {
            openMic()
        }
        emit(["ev": "muted", "on": muted])
    }

    func setMode(_ raw: String) {
        guard var mode = InputMode(rawValue: raw) else { return }
        if mode == .drive && !options.driveConsent { mode = .background }
        guard mode != options.mode else { return }
        options.mode = mode
        connect()
        emit(["ev": "mode", "mode": mode.rawValue, "live": live])
    }

    func send(_ text: String) {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return }
        if connected { session?.sendText(t) } else { pendingText.append(t) }
    }

    func answerConfirm(id: String, approved: Bool) {
        guard let current = overlay.model.confirm else { return }
        guard id.isEmpty || current.id == id else { return }
        overlay.model.answerConfirm(approved)
        // Freefall ignores a yes in the pill's first half second: the question still waits, so the
        // panel and the phone, which closed their card, show it again.
        if approved, let waiting = overlay.model.confirm, waiting.id == current.id {
            emit(["ev": "confirm", "id": waiting.id, "summary": waiting.summary])
        }
    }

    func handle(_ line: String) {
        guard let data = line.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let cmd = obj["cmd"] as? String else { return }
        switch cmd {
        case "live": setLive(obj["on"] as? Bool ?? true)
        case "talk": talk(obj["down"] as? Bool ?? false)
        case "text": send(obj["text"] as? String ?? "")
        case "mode": setMode(obj["mode"] as? String ?? "")
        case "mute": setMuted(obj["on"] as? Bool ?? false)
        case "confirm":
            answerConfirm(
                id: obj["id"] as? String ?? "",
                approved: obj["approved"] as? Bool ?? false
            )
        case "stop": session?.userStop()
        case "quit": quit()
        default: break
        }
    }

    func quit() {
        mic.stop()
        session?.close()
        exit(0)
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let driver = Driver(Options(Array(CommandLine.arguments.dropFirst())))
driver.start()
Thread.detachNewThread {
    while let line = readLine() {
        DispatchQueue.main.async { driver.handle(line) }
    }
    DispatchQueue.main.async { driver.quit() }
}
app.run()
