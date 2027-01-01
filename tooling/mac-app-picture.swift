// Takes a picture of an app on macOS with the colours a person sees, also when its windows are Glass:
//
//   swift tooling/mac-app-picture.swift <pid> <out.png>
//
// A Glass window draws a blur of what is behind it. `screencapture -l <window>` leaves out what is
// behind, so Ghostex's nearly black dialogs come out mid-grey (2026-12-27, setup pictures the user
// took for a broken app). This photographs the screen instead: it puts a plain dark window right
// behind the app, checks that nothing covers the app, takes the region of the app's windows, saves
// it as sRGB and takes the dark window away. It never brings an app to the front or presses anything.
//
// It draws on the screen it runs on: only on a test display, or while the user is away.

import AppKit

func fail(_ text: String) -> Never {
    FileHandle.standardError.write((text + "\n").data(using: .utf8)!)
    exit(1)
}

let arguments = CommandLine.arguments
guard arguments.count == 3, let pid = Int(arguments[1]), arguments[2].hasSuffix(".png") else {
    fail("Usage: swift tooling/mac-app-picture.swift <pid> <out.png>")
}
let output = arguments[2]

struct Shown {
    let id: Int
    let pid: Int
    let owner: String
    let layer: Int
    let frame: CGRect
}

/// Every visible window, front to back, in screen points from the top left.
func shownWindows() -> [Shown] {
    let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
    let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] ?? []
    return list.compactMap { info in
        guard let id = info[kCGWindowNumber as String] as? Int,
            let owner = info[kCGWindowOwnerPID as String] as? Int,
            let bounds = info[kCGWindowBounds as String] as? NSDictionary,
            let frame = CGRect(dictionaryRepresentation: bounds),
            (info[kCGWindowAlpha as String] as? Double ?? 1) > 0.05,
            frame.width > 1, frame.height > 1
        else { return nil }
        return Shown(
            id: id, pid: owner, owner: info[kCGWindowOwnerName as String] as? String ?? "?",
            layer: info[kCGWindowLayer as String] as? Int ?? 0, frame: frame)
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)

let own = shownWindows().filter { $0.pid == pid && $0.layer == 0 }
guard let back = own.last else { fail("Process \(pid) shows no window on this screen.") }
let area = own.dropFirst().reduce(own[0].frame) { $0.union($1.frame) }

// The dark window covers every screen, directly behind the app's rearmost window.
let everything = NSScreen.screens.reduce(CGRect.null) { $0.union($1.frame) }
let backdrop = NSWindow(
    contentRect: everything, styleMask: .borderless, backing: .buffered, defer: false)
backdrop.backgroundColor = NSColor(srgbRed: 16 / 255, green: 20 / 255, blue: 26 / 255, alpha: 1)
backdrop.ignoresMouseEvents = true
backdrop.order(.below, relativeTo: back.id)
// The blur follows what is behind it a moment later.
RunLoop.current.run(until: Date(timeIntervalSinceNow: 1))

let now = shownWindows()
guard let behind = now.firstIndex(where: { $0.id == backdrop.windowNumber }) else {
    fail("The dark window did not open.")
}
let margin: CGFloat = 24
let region = area.insetBy(dx: -margin, dy: -margin)
let screens = NSScreen.screens.map(\.frame.size)
let covering = now[..<behind].filter {
    // The Dock always keeps an empty window over the whole screen.
    let emptyDock = $0.owner == "Dock" && screens.contains($0.frame.size)
    return $0.pid != pid && $0.owner != "Window Server" && !emptyDock
        && $0.frame.intersects(region)
}
if !covering.isEmpty {
    let names = covering.map {
        "\($0.owner) at x \(Int($0.frame.minX))-\(Int($0.frame.maxX)), "
            + "y \(Int($0.frame.minY))-\(Int($0.frame.maxY))"
    }
    fail(
        "No picture, this is on top of the app: \(names.joined(separator: "; ")). "
            + "Move or resize the app's window next to it, or wait until it is gone.")
}
guard now[..<behind].contains(where: { $0.id == back.id }) else {
    fail("No picture: the dark window is not behind the app.")
}

func run(_ tool: String, _ toolArguments: [String]) {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: tool)
    process.arguments = toolArguments
    process.standardOutput = FileHandle.nullDevice
    do { try process.run() } catch { fail("\(tool): \(error.localizedDescription)") }
    process.waitUntilExit()
    if process.terminationStatus != 0 { fail("\(tool) failed.") }
}

let rectangle = [region.minX, region.minY, region.width, region.height]
    .map { String(Int($0)) }.joined(separator: ",")
run("/usr/sbin/screencapture", ["-x", "-R", rectangle, output])
backdrop.orderOut(nil)
// The screen's own colour profile gets lost in a web page, which shifts every colour.
run("/usr/bin/sips", ["--matchTo", "/System/Library/ColorSync/Profiles/sRGB Profile.icc", output])
print(output)
