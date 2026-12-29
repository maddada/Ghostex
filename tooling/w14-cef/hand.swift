// hand <window owner pid> screen|modes|mode W H|frame|place X Y W H | move X Y | click X Y | key CODE [ctrl|cmd|shift ...]   points of the screen; only for GitHub's throwaway Mac
import CoreGraphics
import ApplicationServices
import Foundation
let a = CommandLine.arguments, pid = pid_t(a[1])!, n = { (i: Int) in CGFloat(Double(a[i])!) }
func frame() -> (CGRect, Int)? {
  var best: (CGRect, Int)?
  for w in (CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]]) ?? [] where (w["kCGWindowOwnerPID"] as? Int32) == pid {
    let r = CGRect(dictionaryRepresentation: w["kCGWindowBounds"] as! CFDictionary)!
    if r.width * r.height > (best.map { $0.0.width * $0.0.height } ?? 0) { best = (r, w["kCGWindowNumber"] as! Int) }
  }
  return best
}
let modes = (CGDisplayCopyAllDisplayModes(CGMainDisplayID(), nil) as? [CGDisplayMode]) ?? []
if a[2] == "modes" { print(Set(modes.map { "\($0.width)x\($0.height)" }).sorted().joined(separator: " ")); exit(0) }
if a[2] == "mode" { guard let m = modes.first(where: { $0.width == Int(a[3])! && $0.height == Int(a[4])! }) else { exit(3) }; var c: CGDisplayConfigRef?; CGBeginDisplayConfiguration(&c); CGConfigureDisplayWithDisplayMode(c, CGMainDisplayID(), m, nil); exit(CGCompleteDisplayConfiguration(c, .forSession) == .success ? 0 : 4) }
if a[2] == "screen" { print(Int(CGDisplayBounds(CGMainDisplayID()).width)); exit(0) }
guard let (f, id) = frame() else { print("no window"); exit(1) }
// The flags are set each time: without that a click after Ctrl+G still carries Ctrl, and on a Mac that is a right click
var held: CGEventFlags = []
func post(_ t: CGEventType, _ p: CGPoint) { let e = CGEvent(mouseEventSource: nil, mouseType: t, mouseCursorPosition: p, mouseButton: .left); e?.flags = held; e?.post(tap: .cghidEventTap); usleep(60000) }
switch a[2] {
case "frame": print(id, Int(f.minX), Int(f.minY), Int(f.width), Int(f.height), "trusted:", AXIsProcessTrusted())
case "place":
  let app = AXUIElementCreateApplication(pid); var v: CFTypeRef?; AXUIElementCopyAttributeValue(app, kAXWindowsAttribute as CFString, &v)
  for w in (v as? [AXUIElement]) ?? [] { var p = CGPoint(x: n(3), y: n(4)), s = CGSize(width: n(5), height: n(6)); AXUIElementSetAttributeValue(w, kAXPositionAttribute as CFString, AXValueCreate(.cgPoint, &p)!); AXUIElementSetAttributeValue(w, kAXSizeAttribute as CFString, AXValueCreate(.cgSize, &s)!) }
  AXUIElementSetAttributeValue(app, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
case "move": post(.mouseMoved, CGPoint(x: n(3) - 6, y: n(4) - 4)); post(.mouseMoved, CGPoint(x: n(3), y: n(4)))
case "click": let p = CGPoint(x: n(3), y: n(4)); post(.mouseMoved, p); post(.leftMouseDown, p); post(.leftMouseUp, p)
case "press": if a.count > 6 { held = .maskControl }; let q = CGPoint(x: n(3), y: n(4)); post(.mouseMoved, q); usleep(60000); post(.leftMouseDown, q); usleep(UInt32(n(5)) * 1000); post(.leftMouseUp, q)
case "key":
  var fl: CGEventFlags = []; for x in a.dropFirst(4) { fl.insert(x == "ctrl" ? .maskControl : x == "cmd" ? .maskCommand : .maskShift) }
  for down in [true, false] { let e = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(Int(a[3])!), keyDown: down); e?.flags = fl; e?.post(tap: .cghidEventTap); usleep(50000) }
default: exit(2)
}
