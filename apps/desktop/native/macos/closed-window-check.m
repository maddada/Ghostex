// A closed GPUI window must never be on screen again (CDXC:AppModal 2026-12-24 in
// GpuiAppToastWindowChrome.m). Runs that file against real AppKit windows: a card with a menu over
// it closes while something still holds the card's window, then the menu is shown again. Needs a
// Mac with a screen; opens two small windows for a second. From apps/desktop/native/macos:
//   clang -fobjc-arc -framework AppKit -framework QuartzCore closed-window-check.m \
//     GpuiAppToastWindowChrome.m -o /tmp/closed-window-check && /tmp/closed-window-check
#import <AppKit/AppKit.h>

void GhostexGpuiAttachAppModalWindowToMainWindow(void *modal, void *main);
void GhostexGpuiAttachComposerSuggestionsWindow(void *child, void *parent);
void GhostexGpuiSetFrostedChildWindowVisible(void *child, void *parent, bool visible);

// The rest of the app, as far as that file needs it.
void GhostexGpuiCEFFocusGpuiRootView(void *view) { (void)view; }
bool GhostexGpuiCEFFocusNativeView(void *view) { (void)view; return false; }
NSWindow *GhostexGpuiCarryingWindow(NSWindow *window) { return window.parentWindow; }

@interface GPUICheckWindow : NSWindow
@end
@implementation GPUICheckWindow
- (BOOL)canBecomeKeyWindow { return YES; }
@end
@interface GPUICheckPanel : NSPanel
@end
@implementation GPUICheckPanel
- (BOOL)canBecomeKeyWindow { return YES; }
@end

static int failures = 0;

static void check(const char *what, BOOL passed) {
  printf("%s  %s\n", passed ? "ok  " : "FAIL", what);
  failures += !passed;
}

static void spin(double seconds) {
  [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:seconds]];
}

static NSWindow *window(Class type, NSRect frame) {
  NSWindow *made = [[type alloc] initWithContentRect:frame
                                          styleMask:NSWindowStyleMaskBorderless
                                            backing:NSBackingStoreBuffered
                                              defer:NO];
  made.releasedWhenClosed = NO;
  return made;
}

static void *view(NSWindow *of) { return (__bridge void *)of.contentView; }

int main(void) {
  @autoreleasepool {
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
    [NSApp finishLaunching];
    NSWindow *app = window(GPUICheckWindow.class, NSMakeRect(200, 200, 500, 320));
    [app orderFront:nil];
    NSWindow * (^card)(void) = ^{
      NSWindow *made = window(GPUICheckWindow.class, NSMakeRect(260, 260, 380, 200));
      GhostexGpuiAttachAppModalWindowToMainWindow(view(made), view(app));
      [made orderWindow:NSWindowAbove relativeTo:app.windowNumber];
      return made;
    };
    NSWindow * (^menuOver)(NSWindow *) = ^(NSWindow *over) {
      NSWindow *made = window(GPUICheckPanel.class, NSMakeRect(420, 300, 120, 80));
      GhostexGpuiAttachComposerSuggestionsWindow(view(made), view(over));
      return made;
    };

    NSWindow *first = card();
    NSWindow *menu = menuOver(first);
    spin(0.1);
    check("an open card and its menu are on screen", first.isVisible && menu.isVisible);
    [first close];
    spin(0.1);
    check("a closing card takes its menu with it", !first.isVisible && !menu.isVisible);
    [menu makeKeyAndOrderFront:nil];
    // Looked at right away: a moment later the last check's safety net would have hidden a slip.
    check("a menu shown again leaves its closed card off screen", !first.isVisible);
    [menu close];

    NSWindow *second = card();
    NSWindow *tooltip = menuOver(app);
    spin(0.1);
    [second close];
    GhostexGpuiSetFrostedChildWindowVisible(view(tooltip), view(second), true);
    check("a tooltip meant for a closed card leaves it off screen", !second.isVisible);
    [tooltip close];

    NSWindow *third = card();
    spin(0.1);
    [third close];
    [third orderFront:nil];
    spin(0.3);
    check("a closed card that comes back goes away by itself", !third.isVisible);
    check("the app's window stays", app.isVisible);
    [app close];
  }
  return failures ? 1 : 0;
}
