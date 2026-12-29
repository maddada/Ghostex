// look displays | windows <pid> | idle | may-picture | handler <scheme>     only reads, asks for nothing
import AppKit
import CoreGraphics
let a = CommandLine.arguments
func f(_ r: CGRect) -> String { "\(Int(r.minX)) \(Int(r.minY)) \(Int(r.width)) \(Int(r.height))" }
switch a.count > 1 ? a[1] : "" {
case "displays":
  var ids = [CGDirectDisplayID](repeating: 0, count: 16), n: UInt32 = 0; CGGetActiveDisplayList(16, &ids, &n)
  for d in ids.prefix(Int(n)) { let u = CGDisplayCreateUUIDFromDisplayID(d).map { CFUUIDCreateString(nil, $0.takeRetainedValue()) as String } ?? "?"; print(CGDisplayVendorNumber(d) == 0x1514 ? "hidden" : "real", u.lowercased(), f(CGDisplayBounds(d)), d == CGMainDisplayID() ? "main" : "") }
case "windows":
  for w in (CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]]) ?? [] where (w["kCGWindowOwnerPID"] as? Int) == Int(a[2]) {
    let r = CGRect(dictionaryRepresentation: w["kCGWindowBounds"] as! CFDictionary)!; print(w["kCGWindowNumber"] ?? 0, "layer", w["kCGWindowLayer"] ?? 0, (w["kCGWindowIsOnscreen"] as? Bool) == true ? "shown" : "hidden", "at", f(r)) }
case "idle": print(Int(CGEventSource.secondsSinceLastEventType(.hidSystemState, eventType: CGEventType(rawValue: ~0)!)))
case "may-picture": print(CGPreflightScreenCaptureAccess() ? "yes" : "no")
case "handler": print(NSWorkspace.shared.urlForApplication(toOpen: URL(string: a[2] + "://x")!)?.path ?? "none")
default: exit(2)
}
