// eye   reads the screen (macOS's own text recognition) and presses what it finds; only for GitHub's throwaway Mac
//   see [3] | count "<text>" | wait "<text>" <s> [last] [exact] | tap "<text>" <s> [last] [exact] [dx=N] [dy=N] | click X Y | scroll X Y PIXELS | key CODE [cmd|ctrl|shift] | menu <pid> "<item>" | place <pid> X Y W H | mode W H | prompts | windows
import AppKit
import ApplicationServices
import Vision
let a = CommandLine.arguments
struct Line { let text: String; let box: CGRect }
let screen = CGDisplayBounds(CGMainDisplayID()).size
// zoom 3 reads six overlapping parts of the screen, slower and better with small text
var given: String? = nil
func look(_ zoom: Int = 2) -> [Line] {
  let file = given ?? NSTemporaryDirectory() + "eye-\(getpid()).png"
  let p = Process(); p.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture"); p.arguments = ["-x", file]
  if given == nil { try? p.run(); p.waitUntilExit() }
  guard let src = CGImageSourceCreateWithURL(URL(fileURLWithPath: file) as CFURL, nil), let small = CGImageSourceCreateImageAtIndex(src, 0, nil) else { return [] }
  let W = CGFloat(small.width), H = CGFloat(small.height)
  var parts: [CGRect] = []
  if zoom == 2 { parts.append(CGRect(x: 0, y: 0, width: W, height: H)) } else {
    let xs: [CGFloat] = [0, 0.3, 0.6], ys: [CGFloat] = [0, 0.45]
    for x in xs { for y in ys { parts.append(CGRect(x: W * x, y: H * y, width: W * 0.4, height: H * 0.55)) } }
  }
  var out: [Line] = []
  for part in parts {
    guard let piece = small.cropping(to: part) else { continue }
    // Enlarged: small interface text is read far better that way
    let w = piece.width * zoom, h = piece.height * zoom
    guard let c = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { continue }
    c.interpolationQuality = .high; c.draw(piece, in: CGRect(x: 0, y: 0, width: w, height: h))
    guard let big = c.makeImage() else { continue }
    let r = VNRecognizeTextRequest(); r.recognitionLevel = .accurate; r.usesLanguageCorrection = true; r.automaticallyDetectsLanguage = false; r.recognitionLanguages = ["en-US"]; r.minimumTextHeight = 0.004
    try? VNImageRequestHandler(cgImage: big, options: [:]).perform([r])
    let kx = screen.width / W, ky = screen.height / H
    for o in r.results ?? [] { if let t = o.topCandidates(1).first {
      let b: CGRect = o.boundingBox
      let x: CGFloat = part.minX + b.minX * part.width, y: CGFloat = part.minY + (1 - b.maxY) * part.height
      let m = CGRect(x: x * kx, y: y * ky, width: b.width * part.width * kx, height: b.height * part.height * ky)
      var twice = false
      for l in out where l.text == t.string { if abs(l.box.midX - m.midX) < 8 && abs(l.box.midY - m.midY) < 8 { twice = true } }
      if !twice { out.append(Line(text: t.string, box: m)) }
    } }
  }
  return out.sorted { $0.box.minY < $1.box.minY }
}
func plain(_ s: String) -> String { s.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: " .…+•-_*|")) }
// One wrong letter is forgiven in texts of six letters and more
func near(_ x: String, _ y: String) -> Bool {
  if x == y { return true }
  let p = Array(x), q = Array(y); if p.count < 6 || abs(p.count - q.count) > 1 { return false }
  var d = Array(0...q.count)
  for i in 1...p.count {
    var last = d[0]; d[0] = i
    for j in 1...q.count { let keep = d[j], swap = last + (p[i - 1] == q[j - 1] ? 0 : 1), step = min(d[j], d[j - 1]) + 1; d[j] = min(swap, step); last = keep }
  }
  return d[q.count] <= 1
}
func hits(_ want: String, exact: Bool, zoom: Int) -> [CGRect] {
  let all = look(zoom), w = plain(want), same = all.filter { near(w, plain($0.text)) }.map { $0.box }
  if !same.isEmpty || exact { return same }
  // Inside a longer line: where in it, by the share of its letters
  return all.compactMap { l in guard let r = l.text.range(of: want, options: .caseInsensitive) else { return nil }
    let n = CGFloat(max(1, l.text.count)), from = CGFloat(l.text.distance(from: l.text.startIndex, to: r.lowerBound)), len = CGFloat(want.count)
    return CGRect(x: l.box.minX + l.box.width * from / n, y: l.box.minY, width: l.box.width * len / n, height: l.box.height) }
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
case "count": print(max(hits(a[2], exact: true, zoom: 2).count, hits(a[2], exact: true, zoom: 3).count))
case "see": for l in look(a.count > 2 ? Int(a[2])! : 2) { print(Int(l.box.midX), Int(l.box.midY), l.text) }
case "wait", "tap":
  let end = Date().addingTimeInterval(Double(a[3])!), rest = Array(a.dropFirst(4))
  func num(_ k: String) -> CGFloat { for r in rest where r.hasPrefix(k + "=") { return CGFloat(Double(r.dropFirst(k.count + 1)) ?? 0) }; return 0 }
  func lower(_ p: CGRect, _ q: CGRect) -> Bool { p.minY < q.minY }
  var zoom = 2
  repeat {
    let all = hits(a[2], exact: rest.contains("exact"), zoom: zoom); zoom = 5 - zoom
    if let b = rest.contains("last") ? all.max(by: lower) : all.min(by: lower) {
      let p = CGPoint(x: b.midX + num("dx"), y: b.midY + num("dy"))
      if a[1] == "tap" { click(p) }
      print(Int(p.x), Int(p.y)); exit(0)
    }
    usleep(400000)
  } while Date() < end
  exit(1)
case "read": given = a[2]; var all = ""; for z in [2, 3] { for l in look(z) { all += l.text + "\n" } }; print(all)
case "asleep": print(CGDisplayIsAsleep(CGMainDisplayID()) != 0 ? "asleep" : "awake")
case "type":   // real keys, small letters and spaces only
  let codes: [Character: Int] = ["a":0,"s":1,"d":2,"f":3,"h":4,"g":5,"z":6,"x":7,"c":8,"v":9,"b":11,"q":12,"w":13,"e":14,"r":15,"y":16,"t":17,"o":31,"u":32,"i":34,"p":35,"l":37,"j":38,"k":40,"n":45,"m":46," ":49]
  for ch in a[2] { guard let k = codes[ch] else { continue }; for down in [true, false] { let e = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(k), keyDown: down); e?.flags = []; e?.post(tap: .cghidEventTap); usleep(25000) } }
case "shown": print(onScreen().contains { ($0["kCGWindowOwnerPID"] as? Int ?? 0) == Int(a[2])! && ($0["kCGWindowLayer"] as? Int ?? 1) == 0 && (($0["kCGWindowBounds"] as? [String: Any])?["Width"] as? Double ?? 0) > 600 } ? "yes" : "no")
case "minimised":
  for w in (attr(AXUIElementCreateApplication(pid_t(a[2])!), kAXWindowsAttribute as String) as? [AXUIElement]) ?? [] { if a.count > 3 { AXUIElementSetAttributeValue(w, kAXMinimizedAttribute as CFString, a[3] == "1" ? kCFBooleanTrue : kCFBooleanFalse) }; print(attr(w, kAXMinimizedAttribute as String) as? Bool ?? false, attr(w, kAXTitleAttribute as String) as? String ?? "") }
case "move": for d in [30.0, 10.0, 0.0] { CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: CGPoint(x: Double(a[2])! + d, y: Double(a[3])!), mouseButton: .left)?.post(tap: .cghidEventTap); usleep(60000) }
case "rclick": let q = CGPoint(x: Double(a[2])!, y: Double(a[3])!)
  for t in [CGEventType.mouseMoved, .rightMouseDown, .rightMouseUp] { CGEvent(mouseEventSource: nil, mouseType: t, mouseCursorPosition: q, mouseButton: .right)?.post(tap: .cghidEventTap); usleep(90000) }
case "click": click(CGPoint(x: Double(a[2])!, y: Double(a[3])!))
case "key":
  var fl: CGEventFlags = []; for x in a.dropFirst(3) { fl.insert(x == "cmd" ? .maskCommand : x == "ctrl" ? .maskControl : x == "alt" ? .maskAlternate : .maskShift) }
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
case "tree":   // the app's own names for what is on the screen, for finding out why something wasn't found
  var left = 3000
  func show(_ e: AXUIElement, _ depth: Int) {
    left -= 1; if left < 0 || depth > 40 { return }
    var p = CGPoint.zero, s = CGSize.zero; if let v = attr(e, kAXPositionAttribute as String) { AXValueGetValue(v as! AXValue, .cgPoint, &p) }; if let v = attr(e, kAXSizeAttribute as String) { AXValueGetValue(v as! AXValue, .cgSize, &s) }
    let words = [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute].compactMap { attr(e, $0 as String) as? String }.filter { !$0.isEmpty }.joined(separator: " / ")
    print(String(repeating: " ", count: depth) + "\(attr(e, kAXRoleAttribute as String) as? String ?? "?") \(Int(p.x + s.width / 2)),\(Int(p.y + s.height / 2)) \(words.prefix(80))")
    for c in (attr(e, kAXChildrenAttribute as String) as? [AXUIElement]) ?? [] { show(c, depth + 1) }
  }
  for w in (attr(AXUIElementCreateApplication(pid_t(a[2])!), kAXWindowsAttribute as String) as? [AXUIElement]) ?? [] { show(w, 0) }
case "windows": for w in onScreen() where (w["kCGWindowLayer"] as? Int ?? 0) < 25 { print(row(w)) }
default: print("trusted", AXIsProcessTrusted(), "screen", Int(screen.width), Int(screen.height))
}
