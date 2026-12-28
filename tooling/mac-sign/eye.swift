// eye   reads the screen (macOS's own text recognition) and presses what it finds; only for GitHub's throwaway Mac
//   see | wait "<text>" <s> [last] [exact] | tap "<text>" <s> [last] [exact] [dx=N] [dy=N] | click X Y | scroll X Y PIXELS | key CODE [cmd|ctrl|shift] | menu <pid> "<item>" | place <pid> X Y W H | mode W H | prompts | windows
import AppKit
import ApplicationServices
import Vision
let a = CommandLine.arguments
struct Line { let text: String; let box: CGRect; let raw: VNRecognizedText }
let screen = CGDisplayBounds(CGMainDisplayID()).size
func toScreen(_ b: CGRect) -> CGRect { CGRect(x: b.minX * screen.width, y: (1 - b.maxY) * screen.height, width: b.width * screen.width, height: b.height * screen.height) }
func look() -> [Line] {
  let file = NSTemporaryDirectory() + "eye-\(getpid()).png"
  let p = Process(); p.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture"); p.arguments = ["-x", file]
  try? p.run(); p.waitUntilExit()
  guard let src = CGImageSourceCreateWithURL(URL(fileURLWithPath: file) as CFURL, nil), let small = CGImageSourceCreateImageAtIndex(src, 0, nil) else { return [] }
  // Twice the size: small interface text is read far better that way
  let w = small.width * 2, h = small.height * 2
  guard let c = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return [] }
  c.interpolationQuality = .high; c.draw(small, in: CGRect(x: 0, y: 0, width: w, height: h))
  guard let big = c.makeImage() else { return [] }
  let r = VNRecognizeTextRequest(); r.recognitionLevel = .accurate; r.usesLanguageCorrection = false; r.recognitionLanguages = ["en-US"]; r.minimumTextHeight = 0.004
  try? VNImageRequestHandler(cgImage: big, options: [:]).perform([r])
  var out: [Line] = []
  for o in r.results ?? [] { if let t = o.topCandidates(1).first { out.append(Line(text: t.string, box: toScreen(o.boundingBox), raw: t)) } }
  return out.sorted { $0.box.minY < $1.box.minY }
}
func plain(_ s: String) -> String { s.lowercased().replacingOccurrences(of: "…", with: "").replacingOccurrences(of: "...", with: "").trimmingCharacters(in: .whitespaces) }
func find(_ want: String, exact: Bool, last: Bool) -> CGRect? {
  let all = look(), w = plain(want)
  var hits = all.filter { plain($0.text) == w }.map { $0.box }
  if hits.isEmpty && !exact {
    for l in all { if let r = l.text.range(of: want, options: .caseInsensitive), let b = try? l.raw.boundingBox(for: r) { hits.append(toScreen(b.boundingBox)) } }
  }
  return last ? hits.last : hits.first
}
func click(_ p: CGPoint) {
  for t in [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp] { let e = CGEvent(mouseEventSource: nil, mouseType: t, mouseCursorPosition: p, mouseButton: .left); e?.flags = []; e?.post(tap: .cghidEventTap); usleep(90000) }
}
func attr(_ e: AXUIElement, _ n: String) -> CFTypeRef? { var v: CFTypeRef?; AXUIElementCopyAttributeValue(e, n as CFString, &v); return v }
func onScreen() -> [[String: Any]] { (CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]]) ?? [] }
func row(_ w: [String: Any]) -> String {
  let b = w["kCGWindowBounds"] as? [String: Any] ?? [:]
  return "\(w["kCGWindowNumber"] ?? 0) \(w["kCGWindowOwnerName"] ?? "?") pid \(w["kCGWindowOwnerPID"] ?? 0) layer \(w["kCGWindowLayer"] ?? 0) at \(b["X"] ?? 0),\(b["Y"] ?? 0) \(b["Width"] ?? 0)x\(b["Height"] ?? 0) '\(w["kCGWindowName"] ?? "")'"
}
switch a.count > 1 ? a[1] : "" {
case "see": for l in look() { print(Int(l.box.midX), Int(l.box.midY), l.text) }
case "wait", "tap":
  let end = Date().addingTimeInterval(Double(a[3])!), rest = Array(a.dropFirst(4))
  func num(_ k: String) -> CGFloat { for r in rest where r.hasPrefix(k + "=") { return CGFloat(Double(r.dropFirst(k.count + 1)) ?? 0) }; return 0 }
  repeat {
    if let b = find(a[2], exact: rest.contains("exact"), last: rest.contains("last")) {
      let p = CGPoint(x: b.midX + num("dx"), y: b.midY + num("dy"))
      if a[1] == "tap" { click(p) }
      print(Int(p.x), Int(p.y)); exit(0)
    }
    usleep(400000)
  } while Date() < end
  exit(1)
case "click": click(CGPoint(x: Double(a[2])!, y: Double(a[3])!))
case "key":
  var fl: CGEventFlags = []; for x in a.dropFirst(3) { fl.insert(x == "cmd" ? .maskCommand : x == "ctrl" ? .maskControl : .maskShift) }
  for down in [true, false] { let e = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(Int(a[2])!), keyDown: down); e?.flags = fl; e?.post(tap: .cghidEventTap); usleep(60000) }
case "scroll":
  let p = CGPoint(x: Double(a[2])!, y: Double(a[3])!)
  CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)?.post(tap: .cghidEventTap); usleep(90000)
  CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: Int32(a[4])!, wheel2: 0, wheel3: 0)?.post(tap: .cghidEventTap)
case "menu":
  let app = AXUIElementCreateApplication(pid_t(a[2])!); AXUIElementSetAttributeValue(app, kAXFrontmostAttribute as CFString, kCFBooleanTrue); usleep(300000)
  guard let bar = attr(app, kAXMenuBarAttribute as String) else { print("no menu bar"); exit(1) }
  func walk(_ e: AXUIElement, _ depth: Int) -> AXUIElement? {
    if let t = attr(e, kAXTitleAttribute as String) as? String, depth > 1, plain(t).hasPrefix(plain(a[3])) { return e }
    if depth > 4 { return nil }
    for c in (attr(e, kAXChildrenAttribute as String) as? [AXUIElement]) ?? [] { if let f = walk(c, depth + 1) { return f } }
    return nil
  }
  guard let item = walk(bar as! AXUIElement, 0) else { print("no such menu item"); exit(1) }
  exit(AXUIElementPerformAction(item, kAXPressAction as CFString) == .success ? 0 : 1)
case "place":
  let app = AXUIElementCreateApplication(pid_t(a[2])!)
  for w in (attr(app, kAXWindowsAttribute as String) as? [AXUIElement]) ?? [] {
    var p = CGPoint(x: Double(a[3])!, y: Double(a[4])!), s = CGSize(width: Double(a[5])!, height: Double(a[6])!)
    AXUIElementSetAttributeValue(w, kAXPositionAttribute as CFString, AXValueCreate(.cgPoint, &p)!); AXUIElementSetAttributeValue(w, kAXSizeAttribute as CFString, AXValueCreate(.cgSize, &s)!)
  }
  AXUIElementSetAttributeValue(app, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
case "mode":
  guard let m = ((CGDisplayCopyAllDisplayModes(CGMainDisplayID(), nil) as? [CGDisplayMode]) ?? []).first(where: { $0.width == Int(a[2])! && $0.height == Int(a[3])! }) else { exit(3) }
  var c: CGDisplayConfigRef?; CGBeginDisplayConfiguration(&c); CGConfigureDisplayWithDisplayMode(c, CGMainDisplayID(), m, nil); exit(CGCompleteDisplayConfiguration(c, .forSession) == .success ? 0 : 4)
case "prompts":
  // Who draws macOS's own questions: keychain and password (SecurityAgent), Touch ID (coreauthd), "damaged"/"downloaded from" (CoreServicesUIAgent), permissions (UserNotificationCenter, tccd's helpers)
  let who = ["SecurityAgent", "coreauthd", "CoreServicesUIAgent", "UserNotificationCenter", "universalAccessAuthWarn", "LocalAuthenticationRemoteService", "authorizationhost"]
  for w in onScreen() where who.contains(w["kCGWindowOwnerName"] as? String ?? "") { print(row(w)) }
case "windows": for w in onScreen() where (w["kCGWindowLayer"] as? Int ?? 0) < 25 { print(row(w)) }
default: print("trusted", AXIsProcessTrusted(), "screen", Int(screen.width), Int(screen.height))
}
