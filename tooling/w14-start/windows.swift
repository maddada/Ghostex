// windows   prints every window on the screen that isn't the desktop's own: owner, layer, size. A question from macOS shows up as SecurityAgent, UserNotificationCenter, CoreServicesUIAgent and the like
import CoreGraphics
let quiet: Set<String> = ["Window Server", "Dock", "Control Center", "Spotlight", "SystemUIServer", "Finder", "Wallpaper", "WindowManager"]
for w in (CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]]) ?? [] {
  let o = w["kCGWindowOwnerName"] as? String ?? "?"; if quiet.contains(o) { continue }
  let b = w["kCGWindowBounds"] as? [String: Any] ?? [:]; print(o, w["kCGWindowLayer"] ?? "", "\(b["Width"] ?? 0)x\(b["Height"] ?? 0)", separator: "|")
}
