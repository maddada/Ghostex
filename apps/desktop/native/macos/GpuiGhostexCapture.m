// Ghostex Capture on macOS: keeps the floating button and its windows above other apps and in
// every Space, moves them, registers the system-wide hotkeys, and takes the screenshots.
//
// CDXC:GhostexCapture 2026-09-30 WHY:
// GPUI opens the windows (so the same views run on Windows and Linux) but has no call to move an
// open window, keep a pop-up visible while another app is active, or register a system-wide
// hotkey. Carbon's RegisterEventHotKey is used because it needs no Accessibility or Input
// Monitoring permission, unlike an NSEvent global monitor.

#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#import <CoreGraphics/CoreGraphics.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <objc/runtime.h>
#include <math.h>

extern void GhostexGpuiCaptureHotkeyPressed(uint32_t hotkey_id);
extern void GhostexGpuiHeyHotkeyPressed(void);

static const OSType GhostexGpuiCaptureHotkeySignature = 'GXCP';
static EventHandlerRef GhostexGpuiCaptureHotkeyHandler = NULL;
static EventHotKeyRef GhostexGpuiCaptureHotkeyRefs[8] = {NULL};

static NSWindow *GhostexGpuiCaptureWindowOfView(void *native_view) {
  if (!native_view) {
    return nil;
  }
  NSView *view = (__bridge NSView *)native_view;
  return view.window;
}

/// CDXC:GhostexCapture 2026-10-16 DECISION:
/// User: "pls remove the traffic lights on mac". GPUI opens a window without a title bar as a titled
/// window whose content fills it, so macOS still draws its close, minimize and zoom buttons over the
/// top-left of the content (the editor's first tools). Every Ghostex Capture window hides them; they
/// close with their own buttons and Escape. Changing a window's style mask brings them back, so
/// `GhostexGpuiCaptureMakeResizable` hides them again.
static void GhostexGpuiCaptureHideWindowButtons(NSWindow *window) {
  for (NSNumber *kind in @[ @(NSWindowCloseButton), @(NSWindowMiniaturizeButton),
                            @(NSWindowZoomButton) ]) {
    [window standardWindowButton:(NSWindowButton)kind.integerValue].hidden = YES;
  }
}

/// CDXC:GhostexCapture 2026-10-22 WHY:
/// A titled window is clipped by macOS to its own corner, rounder than the panel and editor GPUI
/// draws inside it, so the drawn 1px border vanished at every corner. Capture windows go
/// borderless so the drawn card's corner is the only one. The shared
/// `GhostexGpuiStripPopupWindowFrame` is not used: it drops the non-activating panel bit, and these
/// windows take the keyboard over other apps without activating Ghostex.
///
/// CDXC:GhostexCapture 2026-12-28 WHY:
/// A window whose frame was stripped before it came here had lost that bit, and macOS then left it
/// out of the desktop of another app in full screen, whatever its level and collection behaviour:
/// Hey Ghostex's pill and card were missing there. So a `panel` gets it back.
static void GhostexGpuiCaptureMakeBorderless(NSWindow *window, bool panel) {
  NSWindowStyleMask mask =
      NSWindowStyleMaskBorderless |
      (window.styleMask & (NSWindowStyleMaskNonactivatingPanel | NSWindowStyleMaskResizable));
  if (panel && [window isKindOfClass:[NSPanel class]]) {
    mask |= NSWindowStyleMaskNonactivatingPanel;
  }
  if (window.styleMask == mask) {
    return;
  }
  NSResponder *responder = window.firstResponder;
  BOOL wasKey = window.isKeyWindow;
  window.styleMask = mask;
  if (responder != nil && window.firstResponder != responder) {
    [window makeFirstResponder:responder];
  }
  if (wasKey && !window.isKeyWindow) {
    [window makeKeyWindow];
  }
}

/// Keeps a Ghostex Capture window visible over other apps, in every Space and over fullscreen
/// apps. `keyable` windows (the panel, the editor, the prompt box, the capture overlay) take the
/// keyboard without activating Ghostex; the button never does.
void GhostexGpuiCapturePrepareFloatingWindow(void *native_view, bool keyable) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  if (!window) {
    return;
  }
  window.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
                              NSWindowCollectionBehaviorStationary |
                              NSWindowCollectionBehaviorFullScreenAuxiliary |
                              NSWindowCollectionBehaviorIgnoresCycle;
  window.hidesOnDeactivate = NO;
  window.hasShadow = NO;
  GhostexGpuiCaptureMakeBorderless(window, !keyable);
  GhostexGpuiCaptureHideWindowButtons(window);
  if ([window isKindOfClass:[NSPanel class]]) {
    ((NSPanel *)window).becomesKeyOnlyIfNeeded = !keyable;
    ((NSPanel *)window).floatingPanel = YES;
  }
  if (keyable) {
    [window makeKeyAndOrderFront:nil];
  } else {
    [window orderFrontRegardless];
  }
}

static NSRect GhostexGpuiCaptureCocoaFrame(double x, double y, double width, double height) {
  CGFloat top = NSMaxY(NSScreen.screens.firstObject.frame);
  return NSMakeRect(x, top - y - height, width, height);
}

/// Moves a window to a frame given in GPUI's global space (points from the top-left corner of the
/// primary display, y down).
void GhostexGpuiCaptureSetWindowFrame(void *native_view, double x, double y,
                                      double width, double height) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  if (!window || !NSScreen.screens.firstObject) {
    return;
  }
  [window setFrame:GhostexGpuiCaptureCocoaFrame(x, y, width, height)
           display:YES
           animate:NO];
}

/// The same with the motion macOS fills the screen with after a double click on a title bar, at once
/// with Reduce motion on. Returns the seconds it takes.
///
/// CDXC:SessionChat 2026-12-28 WHY:
/// AppKit has no public call for this motion to a frame of one's own. `setFrame:display:animate:` is
/// the older zoom's: it moves another way, and it keeps the main thread to itself until it is done,
/// so a Live page kept its old layout the whole time and snapped into the new one at the end. The
/// speed is measured from `_zoomFill:`, a critically damped spring (1.2 points off on 588).
double GhostexGpuiCaptureGlideWindowToFrame(void *native_view, double x, double y,
                                            double width, double height) {
  static const void *key = &key;
  static const double speed = 27.75, near = 0.9992, seconds = 0.35;
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  if (!window || !NSScreen.screens.firstObject) {
    return 0;
  }
  [(NSTimer *)objc_getAssociatedObject(window, key) invalidate];
  objc_setAssociatedObject(window, key, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  NSRect to = GhostexGpuiCaptureCocoaFrame(x, y, width, height), from = window.frame;
  if (NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion || !window.isVisible) {
    [window setFrame:to display:YES animate:NO];
    return 0;
  }
  __weak NSWindow *weakWindow = window;
  __block NSRect last = from;
  double began = NSProcessInfo.processInfo.systemUptime;
  NSTimer *timer = [NSTimer
      timerWithTimeInterval:1.0 / 120.0
                    repeats:YES
                      block:^(NSTimer *step) {
                        NSWindow *moving = weakWindow;
                        // The reader took hold of it.
                        if (!moving || !NSEqualRects(moving.frame, last)) {
                          [step invalidate];
                          return;
                        }
                        double turned = speed * (NSProcessInfo.processInfo.systemUptime - began);
                        double part = 1 - (1 + turned) * exp(-turned);
                        BOOL there = part >= near || !moving.isVisible;
                        NSRect now = to;
                        if (!there) {
                          now.origin.x = round(NSMinX(from) + (NSMinX(to) - NSMinX(from)) * part);
                          now.origin.y = round(NSMinY(from) + (NSMinY(to) - NSMinY(from)) * part);
                          now.size.width = round(NSWidth(from) + (NSWidth(to) - NSWidth(from)) * part);
                          now.size.height = round(NSHeight(from) + (NSHeight(to) - NSHeight(from)) * part);
                        }
                        if (there) {
                          [step invalidate];
                        }
                        [moving setFrame:now display:YES animate:NO];
                        last = moving.frame;
                      }];
  objc_setAssociatedObject(window, key, timer, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  [NSRunLoop.mainRunLoop addTimer:timer forMode:NSRunLoopCommonModes];
  return seconds;
}

/// Lays the area-selection overlay over a whole screen, menu bar, notch and Dock included, from a
/// frame in GPUI's global space.
///
/// CDXC:GhostexCapture 2026-10-23 WHY:
/// User: area selection "shows the whole screen shifted down". GPUI opens the overlay as a titled
/// panel, which macOS keeps below the menu bar when it is shown, and `floatingPanel` drops it to the
/// floating level, under the menu bar and the Dock. Once borderless it is placed again (macOS leaves
/// a borderless window's frame alone) at the screen-saver level screenshot tools use, so the frozen
/// picture lines up with the screen and a drag can start anywhere on it.
void GhostexGpuiCaptureCoverScreen(void *native_view, double x, double y, double width,
                                   double height) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  if (!window) {
    return;
  }
  window.level = NSScreenSaverWindowLevel;
  GhostexGpuiCaptureSetWindowFrame(native_view, x, y, width, height);
}

/// Gives a see-through window the mouse only while the pointer is over the part that takes clicks.
///
/// CDXC:HeyGhostex 2026-12-26 WHY:
/// macOS doesn't let clicks through where such a window is transparent: measured with
/// `windowNumberAtPoint:`, the Hey Ghostex card's window got them everywhere, also far above the
/// card. A timer looks where the pointer is instead of event monitors: those hear nothing while
/// another window of Ghostex holds the pointer still, and one look costs next to nothing. A drag
/// that began keeps the window it began in.
@interface GhostexGpuiCaptureClickArea : NSObject
@property(nonatomic, weak) NSWindow *window;
/// `NSRect`s, from the window's bottom-left corner.
@property(nonatomic, copy) NSArray<NSValue *> *areas;
@property(nonatomic, strong) NSTimer *timer;
@end

@implementation GhostexGpuiCaptureClickArea
- (void)look {
  NSWindow *window = self.window;
  if (window == nil || !window.isVisible) {
    [self.timer invalidate];
    self.timer = nil;
    return;
  }
  if (NSEvent.pressedMouseButtons != 0) {
    return;
  }
  BOOL ignores = YES;
  for (NSValue *area in self.areas) {
    NSRect here = NSOffsetRect(area.rectValue, NSMinX(window.frame), NSMinY(window.frame));
    if (NSMouseInRect(NSEvent.mouseLocation, here, NO)) {
      ignores = NO;
    }
  }
  if (window.ignoresMouseEvents != ignores) {
    window.ignoresMouseEvents = ignores;
  }
}
@end

/// The parts of the window that take clicks, each as x, y, width and height in points from its
/// top-left corner; without any it takes none.
void GhostexGpuiCaptureSetClickAreas(void *native_view, const double *areas, size_t count) {
  static const void *key = &key;
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  if (window == nil) {
    return;
  }
  GhostexGpuiCaptureClickArea *clicks = objc_getAssociatedObject(window, key);
  if (clicks == nil) {
    clicks = [[GhostexGpuiCaptureClickArea alloc] init];
    clicks.window = window;
    objc_setAssociatedObject(window, key, clicks, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  }
  NSMutableArray<NSValue *> *rects = [NSMutableArray arrayWithCapacity:count];
  for (size_t index = 0; index < count; index++) {
    const double *area = areas + index * 4;
    double y = NSHeight(window.frame) - area[1] - area[3];
    [rects addObject:[NSValue valueWithRect:NSMakeRect(area[0], y, area[2], area[3])]];
  }
  clicks.areas = rects;
  if (clicks.timer == nil) {
    __weak GhostexGpuiCaptureClickArea *weakClicks = clicks;
    clicks.timer = [NSTimer timerWithTimeInterval:1.0 / 60.0
                                          repeats:YES
                                            block:^(NSTimer *timer) {
                                              if (weakClicks == nil) {
                                                [timer invalidate];
                                              }
                                              [weakClicks look];
                                            }];
    [NSRunLoop.mainRunLoop addTimer:clicks.timer forMode:NSRunLoopCommonModes];
  }
  [clicks look];
}

/// Lets a borderless Ghostex Capture window be resized from its edges, no smaller than
/// `min_width` x `min_height` points. GPUI only adds the resizable style to windows with a title bar.
void GhostexGpuiCaptureMakeResizable(void *native_view, double min_width,
                                     double min_height) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  if (!window) {
    return;
  }
  window.styleMask |= NSWindowStyleMaskResizable;
  window.minSize = NSMakeSize(min_width, min_height);
  GhostexGpuiCaptureHideWindowButtons(window);
}

/// Where a window is and how big, in the space `GhostexGpuiCaptureSetWindowFrame` places it in
/// (top-left origin from the primary screen). GPUI's own bounds are measured from the window's
/// screen, so a frame read from them and set here moved a window that was on another screen, and
/// GPUI cannot read a window from inside that window's own event handlers at all.
bool GhostexGpuiCaptureWindowFrame(void *native_view, double *x, double *y,
                                   double *width, double *height) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  NSScreen *primary = NSScreen.screens.firstObject;
  if (!window || !primary) {
    return false;
  }
  NSRect frame = window.frame;
  *x = NSMinX(frame);
  *y = NSMaxY(primary.frame) - NSMaxY(frame);
  *width = NSWidth(frame);
  *height = NSHeight(frame);
  return true;
}

/// A session's own window (app/session_popup/) floats over other apps while its Pin is on, and
/// takes the normal level again when it is turned off. Unlike Ghostex Capture's windows it keeps
/// its titlebar, buttons and shadow, and stays on its own Space.
void GhostexGpuiSetWindowStaysOnTop(void *native_view, bool on_top) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  if (!window) {
    return;
  }
  window.level = on_top ? NSFloatingWindowLevel : NSNormalWindowLevel;
  window.hidesOnDeactivate = NO;
}

/// Gives a keyable Ghostex Capture window the keyboard again (after a capture hid and re-showed it).
void GhostexGpuiCaptureFocusWindow(void *native_view) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  [window makeKeyAndOrderFront:nil];
}

/// Takes a window off screen for a capture; true when it had the keyboard.
bool GhostexGpuiCaptureHideWindow(void *native_view) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  if (!window) {
    return false;
  }
  bool was_key = window.isKeyWindow;
  [window orderOut:nil];
  return was_key;
}

/// Brings back a window `GhostexGpuiCaptureHideWindow` hid, with the keyboard when `focus`.
void GhostexGpuiCaptureShowWindow(void *native_view, bool focus) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  if (focus) {
    [window makeKeyAndOrderFront:nil];
  } else {
    [window orderFrontRegardless];
  }
}

/// The window server's number for a window that is on the screen; 0 when it isn't.
uint32_t GhostexGpuiCaptureWindowNumber(void *native_view) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  return window.visible && window.windowNumber > 0 ? (uint32_t)window.windowNumber : 0;
}

/// The pid of the app the user is in; 0 when there is none.
int32_t GhostexGpuiCaptureFrontmostPid(void) {
  NSRunningApplication *app = NSWorkspace.sharedWorkspace.frontmostApplication;
  return app ? app.processIdentifier : 0;
}

/// The app the user is in and its front window's title, as "App — Title". macOS gives titles only
/// to an app that may record the screen; without that it is the app's name alone.
bool GhostexGpuiFrontWindowDescription(char *text, size_t capacity) {
  @autoreleasepool {
    NSRunningApplication *app = NSWorkspace.sharedWorkspace.frontmostApplication;
    if (!app || !text || capacity == 0) {
      return false;
    }
    NSString *description = app.localizedName ?: @"";
    NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID));
    for (NSDictionary *info in windows) {
      NSNumber *owner = info[(__bridge NSString *)kCGWindowOwnerPID];
      NSNumber *layer = info[(__bridge NSString *)kCGWindowLayer];
      NSString *title = info[(__bridge NSString *)kCGWindowName];
      if (owner.intValue == app.processIdentifier && layer.integerValue == 0 &&
          title.length > 0) {
        description = [NSString stringWithFormat:@"%@ \u2014 %@", description, title];
        break;
      }
    }
    strlcpy(text, description.UTF8String ?: "", capacity);
    return true;
  }
}

/// One window of an app on the screen, in the global space GPUI and Quartz share.
typedef struct {
  double x, y, width, height;
  int32_t pid;
  char name[512];
} GhostexGpuiAppWindow;

/// The windows of the apps on every screen, the front one first, each named "App — Title". Any
/// thread may call it.
uint32_t GhostexGpuiAppWindows(GhostexGpuiAppWindow *found, uint32_t capacity) {
  @autoreleasepool {
    uint32_t count = 0;
    NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID));
    for (NSDictionary *info in windows) {
      if (count >= capacity) {
        break;
      }
      // Windows, palettes, dialogs and open menus. The Dock, the menu bar and Hey Ghostex's own card
      // are on other levels.
      NSInteger layer = [info[(__bridge NSString *)kCGWindowLayer] integerValue];
      BOOL ofAnApp = layer == kCGNormalWindowLevel || layer == kCGFloatingWindowLevel ||
                     layer == kCGModalPanelWindowLevel || layer == kCGPopUpMenuWindowLevel;
      NSNumber *alpha = info[(__bridge NSString *)kCGWindowAlpha];
      NSDictionary *frame = info[(__bridge NSString *)kCGWindowBounds];
      CGRect bounds = CGRectZero;
      if (!ofAnApp || (alpha && alpha.doubleValue <= 0.0) || !frame ||
          !CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)frame, &bounds)) {
        continue;
      }
      NSString *name = info[(__bridge NSString *)kCGWindowOwnerName] ?: @"";
      NSString *title = info[(__bridge NSString *)kCGWindowName];
      if (title.length > 0) {
        name = [NSString stringWithFormat:@"%@ \u2014 %@", name, title];
      }
      GhostexGpuiAppWindow *window = &found[count++];
      window->x = bounds.origin.x;
      window->y = bounds.origin.y;
      window->width = bounds.size.width;
      window->height = bounds.size.height;
      window->pid = [info[(__bridge NSString *)kCGWindowOwnerPID] intValue];
      strlcpy(window->name, name.UTF8String ?: "", sizeof(window->name));
    }
    return count;
  }
}

bool GhostexGpuiCaptureScreenAccess(bool request) {
  if (@available(macOS 10.15, *)) {
    if (CGPreflightScreenCaptureAccess()) {
      return true;
    }
    return request ? CGRequestScreenCaptureAccess() : false;
  }
  return true;
}

/// CDXC:GhostexCapture 2026-11-28 WHY: The Rust capture workers expect synchronous results. Share one deadline across display discovery and image callbacks, and let the callbacks own their results so a late reply cannot touch the caller's path or output pointers.
static dispatch_time_t GhostexGpuiCaptureDeadline(void) {
  return dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC);
}

static SCShareableContent *GhostexGpuiCaptureContent(dispatch_time_t deadline) {
  dispatch_semaphore_t done = dispatch_semaphore_create(0);
  __block SCShareableContent *result = nil;
  [SCShareableContent getShareableContentExcludingDesktopWindows:NO
                                             onScreenWindowsOnly:YES
                                               completionHandler:^(SCShareableContent *content,
                                                                   NSError *error) {
    result = error ? nil : content;
    dispatch_semaphore_signal(done);
  }];
  return dispatch_semaphore_wait(done, deadline) == 0 ? result : nil;
}

static CGImageRef GhostexGpuiCaptureDisplayImage(SCContentFilter *filter, CGRect source,
                                                 CGFloat scale, dispatch_time_t deadline) {
  SCStreamConfiguration *config = [SCStreamConfiguration new];
  config.sourceRect = source;
  config.width = (size_t)ceil(source.size.width * scale);
  config.height = (size_t)ceil(source.size.height * scale);
  config.captureResolution = scale > 1.0 ? SCCaptureResolutionBest : SCCaptureResolutionNominal;
  config.showsCursor = NO;

  dispatch_semaphore_t done = dispatch_semaphore_create(0);
  __block id result = nil;
  [SCScreenshotManager captureImageWithFilter:filter
                                configuration:config
                            completionHandler:^(CGImageRef image, NSError *error) {
    result = error ? nil : (__bridge id)image;
    dispatch_semaphore_signal(done);
  }];
  if (dispatch_semaphore_wait(done, deadline) != 0 || !result) {
    return NULL;
  }
  return CGImageRetain((__bridge CGImageRef)result);
}

/// A display filter can crop at native pixel density on macOS 15.0. A rectangle crossing displays
/// uses the largest backing scale, with each display drawn at its original position in the crop.
/// What is under the window `without` shows in its place; 0 leaves no window out.
static CGImageRef GhostexGpuiCaptureScreenRect(CGRect rect, CGWindowID without) {
  if (CGRectIsEmpty(rect) || CGRectIsInfinite(rect)) {
    return NULL;
  }
  dispatch_time_t deadline = GhostexGpuiCaptureDeadline();
  SCShareableContent *content = GhostexGpuiCaptureContent(deadline);
  NSMutableArray<SCWindow *> *leftOut = [NSMutableArray array];
  for (SCWindow *window in without ? content.windows : @[]) {
    if (window.windowID == without) {
      [leftOut addObject:window];
    }
  }
  NSMutableArray<SCContentFilter *> *filters = [NSMutableArray array];
  NSMutableArray<NSValue *> *displayBounds = [NSMutableArray array];
  CGFloat scale = 1.0;
  for (SCDisplay *display in content.displays) {
    CGRect bounds = CGDisplayBounds(display.displayID);
    CGRect crop = CGRectIntersection(rect, bounds);
    if (CGRectIsEmpty(crop)) {
      continue;
    }
    SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:display excludingWindows:leftOut];
    if (CGRectEqualToRect(rect, crop)) {
      CGRect source = CGRectOffset(crop, -bounds.origin.x, -bounds.origin.y);
      return GhostexGpuiCaptureDisplayImage(filter, source, filter.pointPixelScale, deadline);
    }
    [filters addObject:filter];
    [displayBounds addObject:[NSValue valueWithRect:bounds]];
    scale = MAX(scale, filter.pointPixelScale);
  }
  if (filters.count == 0) {
    return NULL;
  }

  CGColorSpaceRef colorSpace = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
  CGContextRef output = CGBitmapContextCreate(NULL, (size_t)ceil(rect.size.width * scale),
                                             (size_t)ceil(rect.size.height * scale), 8, 0,
                                             colorSpace, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
  CGColorSpaceRelease(colorSpace);
  if (!output) {
    return NULL;
  }
  for (NSUInteger index = 0; index < filters.count; index++) {
    CGRect bounds = displayBounds[index].rectValue;
    CGRect crop = CGRectIntersection(rect, bounds);
    CGRect source = CGRectOffset(crop, -bounds.origin.x, -bounds.origin.y);
    SCContentFilter *filter = filters[index];
    CGImageRef image = GhostexGpuiCaptureDisplayImage(filter, source, filter.pointPixelScale,
                                                    deadline);
    if (!image) {
      CGContextRelease(output);
      return NULL;
    }
    // WindowServer's y axis points down. A bitmap context's y axis points up.
    CGRect target = CGRectMake((crop.origin.x - rect.origin.x) * scale,
                               (CGRectGetMaxY(rect) - CGRectGetMaxY(crop)) * scale,
                               crop.size.width * scale, crop.size.height * scale);
    CGContextDrawImage(output, target, image);
    CGImageRelease(image);
  }
  CGImageRef image = CGBitmapContextCreateImage(output);
  CGContextRelease(output);
  return image;
}

static bool GhostexGpuiCaptureWritePng(CGImageRef image, const char *path) {
  if (!image || !path) {
    return false;
  }
  NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithCGImage:image];
  NSData *png = [rep representationUsingType:NSBitmapImageFileTypePNG
                                  properties:@{}];
  if (!png) {
    return false;
  }
  NSString *target = [NSString stringWithUTF8String:path];
  return [png writeToFile:target atomically:YES];
}

/// Writes everything on screen inside a rect in GPUI's global space (which is also CoreGraphics'
/// global display space) to a PNG at full resolution, without the window `without` (0: with all).
bool GhostexGpuiCaptureRectPng(double x, double y, double width, double height, uint32_t without,
                               const char *path) {
  @autoreleasepool {
    CGImageRef image = GhostexGpuiCaptureScreenRect(CGRectMake(x, y, width, height), without);
    bool written = GhostexGpuiCaptureWritePng(image, path);
    if (image) {
      CFRelease(image);
    }
    return written;
  }
}

/// Writes the screen inside the front window of the app with `pid` to a PNG and reports that
/// window's frame in GPUI's global space and the app's name.
///
/// CDXC:GhostexCapture 2026-09-30 DECISION:
/// User: Capture App should "put the rectangle around that window's dimensions and capture instead
/// of capturing using api", because the single-window image left out Ghostex's CEF panes (they
/// are separate child windows). The pixels on screen inside the window's frame are read instead,
/// the way Windows and X11 already do it.
bool GhostexGpuiCaptureAppWindowPng(int32_t pid, const char *path,
                                    char *app_name, size_t app_name_capacity,
                                    double *frame) {
  @autoreleasepool {
    // The WindowServer metadata list supplies front-to-back order and window alpha.
    NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID));
    for (NSDictionary *info in windows) {
      NSNumber *owner = info[(__bridge NSString *)kCGWindowOwnerPID];
      NSNumber *layer = info[(__bridge NSString *)kCGWindowLayer];
      NSNumber *alpha = info[(__bridge NSString *)kCGWindowAlpha];
      if (!owner || owner.intValue != pid || layer.integerValue != 0) {
        continue;
      }
      if (alpha && alpha.doubleValue <= 0.0) {
        continue;
      }
      CGRect bounds = CGRectZero;
      NSDictionary *boundsDictionary = info[(__bridge NSString *)kCGWindowBounds];
      if (!boundsDictionary ||
          !CGRectMakeWithDictionaryRepresentation(
              (__bridge CFDictionaryRef)boundsDictionary, &bounds) ||
          CGRectGetWidth(bounds) < 160.0 || CGRectGetHeight(bounds) < 120.0) {
        // An app's small helper windows (Ghostex's own pop-ups and hidden hosts among them) come
        // before its real window in the list; the capture wants the window the user sees.
        continue;
      }
      CGImageRef image = GhostexGpuiCaptureScreenRect(bounds, kCGNullWindowID);
      bool written = GhostexGpuiCaptureWritePng(image, path);
      if (image) {
        CFRelease(image);
      }
      if (!written) {
        return false;
      }
      if (frame) {
        frame[0] = bounds.origin.x;
        frame[1] = bounds.origin.y;
        frame[2] = bounds.size.width;
        frame[3] = bounds.size.height;
      }
      NSString *name = info[(__bridge NSString *)kCGWindowOwnerName] ?: @"";
      if (app_name && app_name_capacity > 0) {
        strlcpy(app_name, name.UTF8String ?: "", app_name_capacity);
      }
      return true;
    }
    return false;
  }
}

static OSStatus GhostexGpuiCaptureHotkeyEvent(EventHandlerCallRef next,
                                              EventRef event, void *data) {
  EventHotKeyID hotkey = {0, 0};
  if (GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL,
                        sizeof(hotkey), NULL, &hotkey) == noErr &&
      hotkey.signature == GhostexGpuiCaptureHotkeySignature) {
    GhostexGpuiCaptureHotkeyPressed(hotkey.id);
    return noErr;
  }
  return CallNextEventHandler(next, event);
}

void GhostexGpuiCaptureUnregisterHotkeys(void) {
  for (size_t index = 0; index < 8; index++) {
    if (GhostexGpuiCaptureHotkeyRefs[index]) {
      UnregisterEventHotKey(GhostexGpuiCaptureHotkeyRefs[index]);
      GhostexGpuiCaptureHotkeyRefs[index] = NULL;
    }
  }
}

/// Registers Cmd+Ctrl+Shift plus each key code; hotkey ids are the indexes into `key_codes`.
/// Returns how many registered (another app may own a combination already).
uint32_t GhostexGpuiCaptureRegisterHotkeys(const uint32_t *key_codes,
                                           uint32_t count) {
  GhostexGpuiCaptureUnregisterHotkeys();
  if (!GhostexGpuiCaptureHotkeyHandler) {
    EventTypeSpec spec = {kEventClassKeyboard, kEventHotKeyPressed};
    InstallApplicationEventHandler(&GhostexGpuiCaptureHotkeyEvent, 1, &spec,
                                   NULL, &GhostexGpuiCaptureHotkeyHandler);
  }
  uint32_t registered = 0;
  for (uint32_t index = 0; index < count && index < 8; index++) {
    EventHotKeyID hotkey = {GhostexGpuiCaptureHotkeySignature, index};
    if (RegisterEventHotKey(key_codes[index], cmdKey | controlKey | shiftKey,
                            hotkey, GetApplicationEventTarget(), 0,
                            &GhostexGpuiCaptureHotkeyRefs[index]) == noErr) {
      registered++;
    }
  }
  return registered;
}

/// Hey Ghostex's own key (src/app/hey_ghostex/shortcut.rs).
static const OSType GhostexGpuiHeyHotkeySignature = 'GXHG';
static EventHandlerRef GhostexGpuiHeyHotkeyHandler = NULL;
static EventHotKeyRef GhostexGpuiHeyHotkeyRef = NULL;

/// Passes on every other key, or the capture tool's would stop here.
static OSStatus GhostexGpuiHeyHotkeyEvent(EventHandlerCallRef next, EventRef event, void *data) {
  EventHotKeyID hotkey = {0, 0};
  if (GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL, sizeof(hotkey),
                        NULL, &hotkey) == noErr &&
      hotkey.signature == GhostexGpuiHeyHotkeySignature) {
    GhostexGpuiHeyHotkeyPressed();
    return noErr;
  }
  return CallNextEventHandler(next, event);
}

void GhostexGpuiHeyUnregisterHotkey(void) {
  if (GhostexGpuiHeyHotkeyRef) {
    UnregisterEventHotKey(GhostexGpuiHeyHotkeyRef);
    GhostexGpuiHeyHotkeyRef = NULL;
  }
}

bool GhostexGpuiHeyRegisterHotkey(uint32_t key_code, uint32_t modifiers) {
  GhostexGpuiHeyUnregisterHotkey();
  if (!GhostexGpuiHeyHotkeyHandler) {
    EventTypeSpec spec = {kEventClassKeyboard, kEventHotKeyPressed};
    InstallApplicationEventHandler(&GhostexGpuiHeyHotkeyEvent, 1, &spec, NULL,
                                   &GhostexGpuiHeyHotkeyHandler);
  }
  EventHotKeyID hotkey = {GhostexGpuiHeyHotkeySignature, 0};
  return RegisterEventHotKey(key_code, modifiers, hotkey, GetApplicationEventTarget(), 0,
                             &GhostexGpuiHeyHotkeyRef) == noErr;
}

/// Whether each display has its own Spaces (System Settings > Desktop & Dock > Displays have
/// separate Spaces). There a child window cannot sit on a display other than its parent's: macOS
/// puts it back in the parent's Space at the frame it was dropped at, mostly off that screen.
bool GhostexGpuiScreensHaveSeparateSpaces(void) {
  return NSScreen.screensHaveSeparateSpaces;
}

/// Whether the primary mouse button is held down anywhere, so a window drag is still going.
bool GhostexGpuiPrimaryMouseButtonDown(void) {
  return (NSEvent.pressedMouseButtons & 1) != 0;
}

/// Marks a window Ghostex put aside (`GhostexGpuiDetachChildWindow`), so the end of a drag that
/// was still going leaves it off its parent.
static char GhostexGpuiPutAsideKey;
/// The parent a window dragged off it goes back to (`GhostexGpuiDetachChildWindowWhileDragged`).
static char GhostexGpuiDragParentKey;

@interface GhostexGpuiDragParent : NSObject
@property(nonatomic, weak) NSWindow *window;
@end
@implementation GhostexGpuiDragParent
@end

static void GhostexGpuiSetDragParent(NSWindow *window, NSWindow *parent) {
  GhostexGpuiDragParent *holder = nil;
  if (parent) {
    holder = [GhostexGpuiDragParent new];
    holder.window = parent;
  }
  objc_setAssociatedObject(window, &GhostexGpuiDragParentKey, holder,
                           OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}

/// The window carrying `window`: its parent, or the parent a drag took it off until the drag ends,
/// so what walks up to the main window (closing what a window carries, the sidebar reveal's key
/// window check) still reaches it mid-drag.
NSWindow *GhostexGpuiCarryingWindow(NSWindow *window) {
  if (window == nil) {
    return nil;
  }
  if (window.parentWindow) {
    return window.parentWindow;
  }
  GhostexGpuiDragParent *holder =
      objc_getAssociatedObject(window, &GhostexGpuiDragParentKey);
  return holder.window;
}

/// Whether `window` has to stay off `parent` to be shown where it is: with separate Spaces a child
/// window is shown only on its parent's display, so one on another display stays a window of its
/// own there (CDXC:SessionChat 2026-12-01 on `GhostexGpuiDetachChildWindowWhileDragged`).
static bool GhostexGpuiStaysOffParent(NSWindow *window, NSWindow *parent) {
  NSScreen *screen = window.screen;
  NSScreen *home = parent.screen;
  return NSScreen.screensHaveSeparateSpaces && screen != nil && home != nil && screen != home;
}

/// Takes a child window off its parent, so ordering the parent front never shows it again while it
/// is put aside (a hidden Ghostex page, app/visual_page_hidden.rs).
void GhostexGpuiDetachChildWindow(void *native_view) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  if (!window) {
    return;
  }
  objc_setAssociatedObject(window, &GhostexGpuiPutAsideKey, @YES,
                           OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  GhostexGpuiSetDragParent(window, nil);
  NSWindow *parent = window.parentWindow;
  if (parent) {
    [parent removeChildWindow:window];
  }
}

/// CDXC:AppModal 2026-11-25 WHY:
/// User: "even with pilot closed popups and questions lag, its a ghostex bug". A child window dragged by its own band (the page window, a dock row's question) trailed the pointer, while the main window and a popped-out session, the same window-server drag without a parent, glided. The window comes off its parent for the drag and goes back on at its new place once the button is up, at the parent's level and above it as before, so it moves with the main window again. `performDrag(with:)` returns at once and a mouse-up may never reach the app, so the button is polled. A window Ghostex put aside or attached again meanwhile (app/visual_page_hidden.rs) is left as it is; while the whole app is hidden the release waits for it to come back, since every window then reads as not visible. It goes back only onto a parent still on screen (not closed, not minimised), and until then `GhostexGpuiCarryingWindow` names that parent, so the window still counts as carried by it.
/// Only the page window's and the dock question's bands ask for this (`child_window_drag_region`); every other drag region keeps the drag it always had. A parent in full screen keeps its child for the drag too: the child is in the parent's full-screen Space only as its child, so taking it off there could move it out of that Space.
///
/// CDXC:SessionChat 2026-12-01 WHY:
/// Discord report (macOS): "when I drag the page's window over to that screen, it drags fine, when I release my mouse it snaps right back to being above Ghostex's main window on my main monitor." The reader wants to keep reading a page on another display while working on the main one. With "Displays have separate Spaces" on, a child window is only shown on its parent's display, so going back onto the main window at the drop put it in the main window's Space off that display, and the page window's settle (GitHub issue #560) then put it back over the main window. A window dropped on another display now stays there as a window of its own (`GhostexGpuiStaysOffParent`), still carried by the main window (`GhostexGpuiCarryingWindow`) so the next drag starts from it, and goes back onto the main window once it is dragged back to the main window's display.
void GhostexGpuiDetachChildWindowWhileDragged(void *native_view) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  // A window left on another display has no parent, only the one carrying it.
  NSWindow *parent = GhostexGpuiCarryingWindow(window);
  if (!window || !parent || (parent.styleMask & NSWindowStyleMaskFullScreen) != 0) {
    return;
  }
  objc_setAssociatedObject(window, &GhostexGpuiPutAsideKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  GhostexGpuiSetDragParent(window, parent);
  if (window.parentWindow == parent) {
    [parent removeChildWindow:window];
  }
  __weak NSWindow *weakWindow = window;
  __weak NSWindow *weakParent = parent;
  NSTimer *timer = [NSTimer
      timerWithTimeInterval:0.03
                    repeats:YES
                      block:^(NSTimer *poll) {
                        // A hidden app reports every window as not visible: wait for it to come
                        // back rather than read that as the window put aside.
                        if ((NSEvent.pressedMouseButtons & 1) != 0 || NSApp.isHidden) {
                          return;
                        }
                        [poll invalidate];
                        NSWindow *child = weakWindow;
                        NSWindow *owner = weakParent;
                        if (!child) {
                          return;
                        }
                        GhostexGpuiSetDragParent(child, nil);
                        bool putAside =
                            objc_getAssociatedObject(child, &GhostexGpuiPutAsideKey) != nil;
                        if (owner && owner.isVisible && !owner.isMiniaturized && child.isVisible &&
                            !putAside && child.parentWindow == nil) {
                          if (GhostexGpuiStaysOffParent(child, owner)) {
                            GhostexGpuiSetDragParent(child, owner);
                          } else {
                            [owner addChildWindow:child ordered:NSWindowAbove];
                          }
                        }
                      }];
  [NSRunLoop.mainRunLoop addTimer:timer forMode:NSRunLoopCommonModes];
}

/// Whether the window of `native_view` is a child window now: false for a page window left on a
/// display a child window cannot be shown on (CDXC:SessionChat 2026-12-01 above).
bool GhostexGpuiWindowHasParent(void *native_view) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  return window != nil && window.parentWindow != nil;
}

bool GhostexGpuiWindowMinimized(void *native_view) {
  return GhostexGpuiCaptureWindowOfView(native_view).isMiniaturized;
}

/// Puts a page window that stood on its own on another display back on the window carrying it, once
/// the app moved it to that window's display (centering it there). A child window stays as it is.
void GhostexGpuiRejoinCarryingWindow(void *native_view) {
  NSWindow *window = GhostexGpuiCaptureWindowOfView(native_view);
  NSWindow *owner = GhostexGpuiCarryingWindow(window);
  if (!window || !owner || window.parentWindow || !window.isVisible || !owner.isVisible ||
      owner.isMiniaturized || GhostexGpuiStaysOffParent(window, owner)) {
    return;
  }
  GhostexGpuiSetDragParent(window, nil);
  [owner addChildWindow:window ordered:NSWindowAbove];
}

/// Shows the page window `modalNativeView` (just opened, or a hidden page brought back) as the main
/// window's: its child window as every app modal is (`GhostexGpuiAttachAppModalWindowToMainWindow`),
/// unless it sits on a display a child window cannot be shown on, where it stays a window of its
/// own carried by the main window (CDXC:SessionChat 2026-12-01 above).
extern bool GhostexGpuiMayTakeKeyboard(void);
void GhostexGpuiAttachAppModalWindowToMainWindow(void *modalNativeView, void *mainNativeView);
void GhostexGpuiAttachPageWindowToMainWindow(void *modalNativeView, void *mainNativeView) {
  @autoreleasepool {
    NSWindow *window = GhostexGpuiCaptureWindowOfView(modalNativeView);
    NSWindow *mainWindow = GhostexGpuiCaptureWindowOfView(mainNativeView);
    if (window == nil || mainWindow == nil || window == mainWindow ||
        !GhostexGpuiStaysOffParent(window, mainWindow)) {
      GhostexGpuiAttachAppModalWindowToMainWindow(modalNativeView, mainNativeView);
      return;
    }
    if (window.parentWindow) {
      [window.parentWindow removeChildWindow:window];
    }
    objc_setAssociatedObject(window, &GhostexGpuiPutAsideKey, nil,
                             OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    GhostexGpuiSetDragParent(window, mainWindow);
    window.level = mainWindow.level;
    if (GhostexGpuiMayTakeKeyboard()) {
      [window makeKeyAndOrderFront:nil];
    } else {
      [window orderFront:nil];
    }
  }
}

/// The display that holds the point (`x`, `y`) in GPUI's global space (CoreGraphics' global
/// display space), or the main display when none does.
static CGDirectDisplayID GhostexGpuiDisplayAtPoint(double x, double y) {
  CGDirectDisplayID display = kCGNullDirectDisplay;
  uint32_t count = 0;
  if (CGGetDisplaysWithPoint(CGPointMake(x, y), 1, &display, &count) != kCGErrorSuccess ||
      count == 0) {
    return CGMainDisplayID();
  }
  return display;
}

/// Writes into `out` the path of the desktop picture macOS names for the display that holds the
/// point (`x`, `y`) (`desktopImageURLForScreen:`), and returns its length; 0 when there is none
/// or it does not fit. The name says which wallpaper is on that display even when the file itself
/// can't be read (another app's sandbox, a file since deleted).
size_t GhostexGpuiDesktopPicturePath(double x, double y, char *out, size_t capacity) {
  @autoreleasepool {
    if (!out || capacity == 0) {
      return 0;
    }
    CGDirectDisplayID display = GhostexGpuiDisplayAtPoint(x, y);
    for (NSScreen *screen in NSScreen.screens) {
      NSNumber *number = screen.deviceDescription[@"NSScreenNumber"];
      if (!number || number.unsignedIntValue != display) {
        continue;
      }
      NSURL *url = [NSWorkspace.sharedWorkspace desktopImageURLForScreen:screen];
      const char *path = url.path.fileSystemRepresentation;
      size_t length = path ? strlen(path) : 0;
      if (length == 0 || length >= capacity) {
        return 0;
      }
      memcpy(out, path, length + 1);
      return length;
    }
    return 0;
  }
}

/// CDXC:SessionChat 2026-11-20 WHY:
/// User: "why is this inline html using my old wallpaper? make it use my current one". A wallpaper
/// app such as iWallpaper names a picture inside its own sandbox as the desktop picture, which
/// macOS will not let another app open ("Operation not permitted"), and draws its wallpaper in a
/// window of its own at the desktop's level. What the desktop shows is then only on screen, so the
/// page window reads it there: every window at or below the desktop's level on the display that
/// holds (`x`, `y`) (the desktop picture and any wallpaper app's window over it, never the desktop
/// icons or an app's window), at the display's size in points. Only when Ghostex already may read
/// the screen: this never asks for Screen Recording.
///
/// Returns the picture as a JPEG in a buffer the caller frees with `GhostexGpuiFreeBytes`, and its
/// length in `length`; NULL when there is none.
uint8_t *GhostexGpuiDesktopCaptureJpeg(double x, double y, size_t *length) {
  @autoreleasepool {
    if (length) {
      *length = 0;
    }
    if (!CGPreflightScreenCaptureAccess()) {
      return NULL;
    }
    CGDirectDisplayID displayID = GhostexGpuiDisplayAtPoint(x, y);
    dispatch_time_t deadline = GhostexGpuiCaptureDeadline();
    SCShareableContent *content = GhostexGpuiCaptureContent(deadline);
    SCDisplay *desktopDisplay = nil;
    for (SCDisplay *display in content.displays) {
      if (display.displayID == displayID) {
        desktopDisplay = display;
        break;
      }
    }
    if (!desktopDisplay) {
      return NULL;
    }

    CGWindowLevel desktop = CGWindowLevelForKey(kCGDesktopWindowLevelKey);
    CGRect bounds = CGDisplayBounds(displayID);
    NSMutableArray<SCWindow *> *wallpaper = [NSMutableArray array];
    for (SCWindow *window in content.windows) {
      if (window.windowLayer <= desktop && CGRectIntersectsRect(window.frame, bounds)) {
        [wallpaper addObject:window];
      }
    }
    if (wallpaper.count == 0) {
      return NULL;
    }
    SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:desktopDisplay
                                                     includingWindows:wallpaper];
    CGRect source = CGRectMake(0, 0, bounds.size.width, bounds.size.height);
    CGImageRef image = GhostexGpuiCaptureDisplayImage(filter, source, 1.0, deadline);
    if (!image) {
      return NULL;
    }
    NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithCGImage:image];
    CFRelease(image);
    NSData *jpeg = [rep representationUsingType:NSBitmapImageFileTypeJPEG
                                     properties:@{NSImageCompressionFactor : @0.85}];
    if (jpeg.length == 0) {
      return NULL;
    }
    uint8_t *bytes = malloc(jpeg.length);
    if (!bytes) {
      return NULL;
    }
    memcpy(bytes, jpeg.bytes, jpeg.length);
    if (length) {
      *length = jpeg.length;
    }
    return bytes;
  }
}

void GhostexGpuiFreeBytes(uint8_t *bytes) {
  free(bytes);
}
