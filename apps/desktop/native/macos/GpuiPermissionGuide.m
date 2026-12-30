// The floating permission bar beside System Settings: where the System Settings window is, showing
// or hiding the bar with it, and dragging the tool's file out of the bar into a Privacy list.
//
// CDXC:OsIntegration 2026-10-14 WHY:
// GPUI can neither read another app's window nor start a drag that leaves the app, so these two
// AppKit calls live here; the bar itself is a GPUI window (apps/desktop/src/app/window/permission_guide.rs)
// moved with Ghostex Capture's GhostexGpuiCaptureSetWindowFrame. Window bounds come from
// CGWindowListCopyWindowInfo, which needs no Screen Recording permission for bounds and owner.

#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#include <sys/sysctl.h>

// CDXC:RemoteScreen 2026-12-22 WHY: the guide names the Privacy & Security rows as this Mac's
// System Settings does: macOS 15 renamed Screen Recording, macOS 27 renamed Accessibility to
// Device Control and Data Access, macOS 27.3 to System & App Protection Override. The version is read the way gxserver reads it
// (`kern.osproductversion`, server/src/remote_screen/gate.rs), so both name the same rows.
// SEE-ALSO: packages/gx-protocol/src/remote_screen.rs (`macos_privacy_names`).
static long GhostexMacosVersion(long *minor) {
  char version[32] = {0};
  size_t size = sizeof(version) - 1;
  *minor = 0;
  if (sysctlbyname("kern.osproductversion", version, &size, NULL, 0) != 0) return 0;
  char *rest = version;
  long major = strtol(version, &rest, 10);
  if (*rest == '.') *minor = strtol(rest + 1, NULL, 10);
  return major;
}

static NSString *GhostexScreenRecordingRow(void) {
  long minor = 0;
  long major = GhostexMacosVersion(&minor);
  return major == 0 || major >= 15 ? @"Screen & System Audio Recording" : @"Screen Recording";
}

static NSString *GhostexInputRow(void) {
  long minor = 0;
  long major = GhostexMacosVersion(&minor);
  if (major > 27 || (major == 27 && minor >= 3)) return @"System & App Protection Override";
  return major == 27 ? @"Device Control and Data Access" : @"Accessibility";
}

/// The largest on-screen window of System Settings in GPUI's global space (points from the
/// top-left corner of the primary display, y down). False while it is not running, hidden,
/// minimized or on another Space.
bool GhostexGpuiSystemSettingsWindowFrame(double *x, double *y, double *width,
                                          double *height) {
  NSArray<NSRunningApplication *> *apps = [NSRunningApplication
      runningApplicationsWithBundleIdentifier:@"com.apple.systempreferences"];
  NSRunningApplication *settings = apps.firstObject;
  if (!settings || settings.isHidden) {
    return false;
  }
  pid_t pid = settings.processIdentifier;
  CFArrayRef windows = CGWindowListCopyWindowInfo(
      kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
      kCGNullWindowID);
  if (!windows) {
    return false;
  }
  CGRect best = CGRectNull;
  for (NSDictionary *info in (__bridge NSArray *)windows) {
    if ([info[(id)kCGWindowOwnerPID] intValue] != pid ||
        [info[(id)kCGWindowLayer] intValue] != 0) {
      continue;
    }
    CGRect bounds;
    if (!CGRectMakeWithDictionaryRepresentation(
            (__bridge CFDictionaryRef)info[(id)kCGWindowBounds], &bounds)) {
      continue;
    }
    if (CGRectIsNull(best) ||
        bounds.size.width * bounds.size.height > best.size.width * best.size.height) {
      best = bounds;
    }
  }
  CFRelease(windows);
  if (CGRectIsNull(best) || best.size.width < 200 || best.size.height < 200) {
    return false;
  }
  *x = best.origin.x;
  *y = best.origin.y;
  *width = best.size.width;
  *height = best.size.height;
  return true;
}

/// Shows the bar over other apps without activating Ghostex, or hides it.
void GhostexGpuiPermissionGuideSetVisible(void *native_view, bool visible) {
  NSView *view = (__bridge NSView *)native_view;
  NSWindow *window = view.window;
  if (!window) {
    return;
  }
  if (visible) {
    [window orderFrontRegardless];
  } else {
    [window orderOut:nil];
  }
}

@interface GhostexGpuiPermissionGuideDragSource : NSObject <NSDraggingSource>
@end

@implementation GhostexGpuiPermissionGuideDragSource
- (NSDragOperation)draggingSession:(NSDraggingSession *)session
    sourceOperationMaskForDraggingContext:(NSDraggingContext)context {
  return context == NSDraggingContextOutsideApplication
             ? (NSDragOperationCopy | NSDragOperationLink | NSDragOperationGeneric)
             : NSDragOperationNone;
}
@end

/// Starts dragging `path` (the file macOS lists in the Privacy pane) from the mouse-down that is
/// being handled, with the file's own icon under the pointer. False when no mouse event is current.
bool GhostexGpuiPermissionGuideBeginFileDrag(void *native_view, const char *path) {
  static GhostexGpuiPermissionGuideDragSource *source = nil;
  NSView *view = (__bridge NSView *)native_view;
  NSEvent *event = NSApp.currentEvent;
  if (!view || !path || !event ||
      (event.type != NSEventTypeLeftMouseDown && event.type != NSEventTypeLeftMouseDragged)) {
    return false;
  }
  if (!source) {
    source = [GhostexGpuiPermissionGuideDragSource new];
  }
  NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
  NSDraggingItem *item = [[NSDraggingItem alloc] initWithPasteboardWriter:url];
  NSImage *icon = [[NSWorkspace sharedWorkspace] iconForFile:url.path];
  icon.size = NSMakeSize(48, 48);
  NSPoint point = [view convertPoint:event.locationInWindow fromView:nil];
  [item setDraggingFrame:NSMakeRect(point.x - 24, point.y - 24, 48, 48) contents:icon];
  NSDraggingSession *session = [view beginDraggingSessionWithItems:@[ item ]
                                                             event:event
                                                            source:source];
  session.animatesToStartingPositionsOnCancelOrFail = YES;
  return session != nil;
}

/// The visible frame (without the menu bar and Dock) of the screen holding most of the given
/// rect, all in GPUI's global space. False when no screen holds any of it.
bool GhostexGpuiPermissionGuideScreenFrame(double x, double y, double width, double height,
                                           double *out_x, double *out_y, double *out_width,
                                           double *out_height) {
  NSScreen *primary = NSScreen.screens.firstObject;
  if (!primary) {
    return false;
  }
  CGFloat top = NSMaxY(primary.frame);
  NSRect target = NSMakeRect(x, top - y - height, width, height);
  NSScreen *best = nil;
  CGFloat best_area = 0;
  for (NSScreen *screen in NSScreen.screens) {
    NSRect overlap = NSIntersectionRect(screen.frame, target);
    CGFloat area = overlap.size.width * overlap.size.height;
    if (area > best_area) {
      best_area = area;
      best = screen;
    }
  }
  if (!best) {
    return false;
  }
  NSRect visible = best.visibleFrame;
  *out_x = visible.origin.x;
  *out_y = top - NSMaxY(visible);
  *out_width = visible.size.width;
  *out_height = visible.size.height;
  return true;
}

// CDXC:Onboarding 2026-12-12 DECISION: Keep the setup window where it is and the
// workspace behind Settings throughout the drag. Setup is an activating child of
// the workspace. A drag started there already raised both before mouseDragged:.
// This panel must be nonactivating from creation and never attached to either.
#import <QuartzCore/QuartzCore.h>

@interface GhostexSetupPanel : NSPanel
@end

@implementation GhostexSetupPanel
- (instancetype)init {
  self = [super initWithContentRect:NSMakeRect(0, 0, 1, 1)
                          styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
                            backing:NSBackingStoreBuffered defer:NO];
  if (self) {
    self.becomesKeyOnlyIfNeeded = YES;
    self.floatingPanel = YES;
    self.level = NSFloatingWindowLevel;
    self.hidesOnDeactivate = NO;
    self.releasedWhenClosed = NO;
    self.opaque = NO;
    self.backgroundColor = NSColor.clearColor;
    self.movable = NO;
    self.collectionBehavior = NSWindowCollectionBehaviorTransient |
                              NSWindowCollectionBehaviorFullScreenAuxiliary |
                              NSWindowCollectionBehaviorIgnoresCycle;
  }
  return self;
}
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

@interface GhostexSetupIcon : NSImageView
@property(nonatomic, weak) NSPanel *hint;
@property(nonatomic, strong) NSURL *bundle;
@property(nonatomic) BOOL tracking;
@end

@implementation GhostexSetupIcon
- (BOOL)acceptsFirstMouse:(NSEvent *)event { return YES; }
- (BOOL)needsPanelToBecomeKey { return NO; }
- (void)resetCursorRects {
  if (self.bundle) [self addCursorRect:self.bounds cursor:NSCursor.openHandCursor];
}
- (void)mouseDown:(NSEvent *)event {
  [self.hint orderOut:nil];
  self.tracking = YES;
}
- (void)mouseUp:(NSEvent *)event { self.tracking = NO; }
- (void)mouseDragged:(NSEvent *)event {
  if (!self.tracking) return;
  self.tracking = NO;
  NSURL *app = self.bundle;
  if ([app.pathExtension.lowercaseString isEqualToString:@"app"]) {
    GhostexGpuiPermissionGuideBeginFileDrag((__bridge void *)self, app.fileSystemRepresentation);
  }
}
@end

@interface GhostexSetupGuide : NSObject
@property(nonatomic, weak) NSWindow *owner;
@property(nonatomic, strong) GhostexSetupPanel *panel;
@property(nonatomic, strong) GhostexSetupPanel *hint;
@property(nonatomic, strong) GhostexSetupIcon *icon;
@property(nonatomic, strong) NSTimer *timer;
@property(nonatomic, strong) NSURL *screenBundle;
@property(nonatomic) BOOL stale;
@property(nonatomic) BOOL ready;
@property(nonatomic) BOOL recording;
@property(nonatomic) BOOL reduceMotion;
@property(nonatomic) BOOL demonstrated;
// GhostexScreen carries Apple's Persistent Content Capture entitlement (the helper reads its own
// signature, server/src/remote_screen/permissions.rs). Only then does macOS list it under Privacy &
// Security > Remote Desktop, which stops the monthly screen-recording question. Whether that row
// is on cannot be read without a prompt, so the "All set" card asks to check it once.
@property(nonatomic) BOOL remoteDesktop;
@property(nonatomic) NSRect target;
// Settings > System > Permissions' card (GhostexAllowCardShow): Rust writes its words, for whichever
// app the step is about. `cardStep` of `cardSteps` when Allow all walks through several.
@property(nonatomic, copy) NSString *cardTitle;
@property(nonatomic, copy) NSString *cardBody;
@property(nonatomic) BOOL cardDrag;
@property(nonatomic) NSInteger cardStep;
@property(nonatomic) NSInteger cardSteps;
@property(nonatomic) NSInteger cardAnswer;
@end

@implementation GhostexSetupGuide
- (void)dismiss {
  [self.timer invalidate];
  self.timer = nil;
  [self.hint orderOut:nil];
  [self.panel orderOut:nil];
  self.panel = nil;
  self.icon = nil;
  self.hint = nil;
}

- (void)addText:(NSString *)text rect:(NSRect)rect size:(CGFloat)size bold:(BOOL)bold {
  NSTextField *label = [NSTextField wrappingLabelWithString:text];
  label.frame = rect;
  label.alignment = NSTextAlignmentCenter;
  label.font = [NSFont systemFontOfSize:size weight:bold ? NSFontWeightSemibold : NSFontWeightRegular];
  label.textColor = bold ? NSColor.labelColor : NSColor.secondaryLabelColor;
  [self.panel.contentView addSubview:label];
}

- (void)backToSetup:(id)sender {
  [self dismiss];
  // The sole explicit focus request. Clicking or dragging the icon never enters here.
  if (self.owner.visible) {
    [NSApp activateIgnoringOtherApps:YES];
    [self.owner makeKeyAndOrderFront:nil];
  }
}

// The example is a copy in a click-through window. It cannot be a drag target,
// and disappears on mouse-down, before AppKit starts a real file drag.
- (void)demonstrateTo:(NSPoint)end {
  if (self.demonstrated || self.reduceMotion || NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion) return;
  self.demonstrated = YES;
  NSRect source = [self.panel convertRectToScreen:self.icon.frame];
  NSPoint start = NSMakePoint(NSMidX(source), NSMidY(source));
  NSRect frame = NSInsetRect(NSUnionRect(source, NSMakeRect(end.x, end.y, 1, 1)), -32, -38);
  GhostexSetupPanel *hint = [[GhostexSetupPanel alloc] init];
  self.hint = hint;
  self.icon.hint = hint;
  hint.hasShadow = NO;
  hint.ignoresMouseEvents = YES;
  [hint setFrame:frame display:NO];
  hint.contentView.wantsLayer = YES;
  CALayer *copy = [CALayer layer];
  copy.bounds = CGRectMake(0, 0, 46, 46);
  copy.contents = (__bridge id)[self.icon.image CGImageForProposedRect:NULL context:nil hints:nil];
  copy.opacity = 0;
  [hint.contentView.layer addSublayer:copy];
  NSPoint a = NSMakePoint(start.x - frame.origin.x, start.y - frame.origin.y);
  NSPoint b = NSMakePoint(end.x - frame.origin.x, end.y - frame.origin.y);
  NSPoint mid = NSMakePoint((a.x + b.x) / 2, (a.y + b.y) / 2 + 30);
  CAKeyframeAnimation *move = [CAKeyframeAnimation animationWithKeyPath:@"position"];
  move.values = @[[NSValue valueWithPoint:a], [NSValue valueWithPoint:mid], [NSValue valueWithPoint:b]];
  move.calculationMode = kCAAnimationCubic;
  move.timingFunction = [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionEaseInEaseOut];
  CAKeyframeAnimation *fade = [CAKeyframeAnimation animationWithKeyPath:@"opacity"];
  fade.values = @[@0, @0.94, @0.94, @0];
  fade.keyTimes = @[@0, @0.12, @0.81, @1];
  CAAnimationGroup *motion = [CAAnimationGroup animation];
  move.duration = fade.duration = 1.5;
  motion.animations = @[move, fade];
  motion.duration = 1.9;
  motion.repeatCount = 2;
  [hint orderFrontRegardless];
  [copy addAnimation:motion forKey:@"drag"];
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 4 * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
    [hint orderOut:nil];
  });
}

- (void)answerCard:(NSButton *)button {
  self.cardAnswer = button.tag;
}

- (NSTextField *)cardLabel:(NSString *)text size:(CGFloat)size bold:(BOOL)bold {
  NSTextField *label = [NSTextField wrappingLabelWithString:text];
  label.alignment = NSTextAlignmentCenter;
  label.selectable = NO;
  label.font = [NSFont systemFontOfSize:size weight:bold ? NSFontWeightSemibold : NSFontWeightRegular];
  label.textColor = bold ? NSColor.labelColor : NSColor.secondaryLabelColor;
  return label;
}

- (void)presentCardBeside:(NSRect)target visibleFrame:(NSRect)screen {
  const CGFloat width = 248, inner = width - 32;
  BOOL rightToLeft = NSApp.userInterfaceLayoutDirection == NSUserInterfaceLayoutDirectionRightToLeft;
  CGFloat left = NSMinX(target) - NSMinX(screen);
  CGFloat right = NSMaxX(screen) - NSMaxX(target);
  // With no room on either side it covers the sidebar, never the list.
  BOOL onLeft = MAX(left, right) < width + 24 ? !rightToLeft : left >= right;

  NSTextField *title = [self cardLabel:self.cardTitle size:16 bold:YES];
  NSTextField *body = [self cardLabel:self.cardBody size:13 bold:NO];
  NSRect unbounded = NSMakeRect(0, 0, inner, CGFLOAT_MAX);
  CGFloat titleHeight = ceil([title.cell cellSizeForBounds:unbounded].height);
  CGFloat bodyHeight = ceil([body.cell cellSizeForBounds:unbounded].height);
  BOOL several = self.cardSteps > 1;
  BOOL skip = several && self.cardStep < self.cardSteps && !self.ready;
  CGFloat stepsHeight = several ? 26 : 0;
  CGFloat height = 16 + stepsHeight + 64 + 10 + titleHeight + 4 + bodyHeight + 14 + (skip ? 36 : 0) + 32 + 12;

  CGFloat x = onLeft ? NSMinX(target) - width - 12 : NSMaxX(target) + 12;
  CGFloat y = NSMidY(target) - height / 2;
  NSRect frame = NSMakeRect(round(MAX(NSMinX(screen), MIN(x, NSMaxX(screen) - width))),
                            round(MAX(NSMinY(screen), MIN(y, NSMaxY(screen) - height))), width, height);
  if (self.panel.visible && NSEqualRects(self.panel.frame, frame) && NSEqualRects(self.target, target)) return;
  [self.hint orderOut:nil];
  self.target = target;
  if (!self.panel) self.panel = [[GhostexSetupPanel alloc] init];
  [self.panel setFrame:frame display:NO];
  NSView *card = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, width, height)];
  self.panel.contentView = card;
  card.wantsLayer = YES;
  card.layer.cornerRadius = 18;
  card.layer.backgroundColor = [NSColor.windowBackgroundColor colorWithAlphaComponent:1].CGColor;
  self.panel.hasShadow = YES;

  CGFloat top = height - 16;
  if (several) {
    NSString *words = [NSString stringWithFormat:@"%ld of %ld", (long)self.cardStep, (long)self.cardSteps];
    NSTextField *count = [self cardLabel:words size:11 bold:NO];
    count.frame = NSMakeRect(16, top - 15, inner, 15);
    [card addSubview:count];
    top -= stepsHeight;
  }

  GhostexSetupIcon *icon = [[GhostexSetupIcon alloc] initWithFrame:NSMakeRect(width / 2 - 32, top - 64, 64, 64)];
  icon.imageScaling = NSImageScaleProportionallyUpOrDown;
  if (self.ready) {
    icon.image = [NSImage imageWithSystemSymbolName:@"checkmark.circle.fill" accessibilityDescription:@"Done"];
    icon.contentTintColor = NSColor.systemGreenColor;
    [icon setAccessibilityLabel:@"Done"];
  } else {
    icon.image = [NSWorkspace.sharedWorkspace iconForFile:self.screenBundle.path];
    if (self.cardDrag) {
      icon.bundle = self.screenBundle;
      icon.toolTip = self.cardTitle;
      NSTextField *arrow = [self cardLabel:onLeft ? @"→" : @"←" size:28 bold:YES];
      arrow.frame = NSMakeRect(onLeft ? width / 2 + 36 : width / 2 - 84, top - 50, 48, 38);
      [card addSubview:arrow];
    }
    [icon setAccessibilityLabel:self.cardTitle];
  }
  self.icon = icon;
  [card addSubview:icon];
  top -= 64 + 10 + titleHeight;
  title.frame = NSMakeRect(16, top, inner, titleHeight);
  [card addSubview:title];
  top -= 4 + bodyHeight;
  body.frame = NSMakeRect(16, top, inner, bodyHeight);
  [card addSubview:body];

  if (skip) {
    NSButton *pass = [NSButton buttonWithTitle:@"Skip" target:self action:@selector(answerCard:)];
    pass.tag = 1;
    pass.frame = NSMakeRect(width / 2 - 80, 48, 160, 32);
    [card addSubview:pass];
  }
  NSButton *back = [NSButton buttonWithTitle:@"Back to Ghostex" target:self action:@selector(answerCard:)];
  back.tag = 2;
  back.frame = NSMakeRect(width / 2 - 80, 12, 160, 32);
  [card addSubview:back];
  [self.panel orderFrontRegardless];
  if (self.ready || !self.cardDrag) return;
  CGFloat listX = NSMinX(target) + target.size.width * (rightToLeft ? 0.34 : 0.66);
  [self demonstrateTo:NSMakePoint(MAX(NSMinX(screen) + 26, MIN(listX, NSMaxX(screen) - 26)),
                                  MAX(NSMinY(screen) + 26, MIN(NSMidY(target), NSMaxY(screen) - 26)))];
}

- (void)presentBeside:(NSRect)target visibleFrame:(NSRect)screen {
  if (self.cardTitle) {
    [self presentCardBeside:target visibleFrame:screen];
    return;
  }
  CGFloat left = NSMinX(target) - NSMinX(screen);
  CGFloat right = NSMaxX(screen) - NSMaxX(target);
  BOOL onLeft = left >= right;
  BOOL remote = self.screenBundle != nil;
  BOOL compact = !remote && MAX(left, right) < 242;
  CGFloat width = compact ? 92 : 224;
  BOOL remoteDesktopRow = remote && self.ready && self.remoteDesktop;
  CGFloat height = remote ? (self.ready ? (remoteDesktopRow ? 300 : 218) : (self.stale ? 284 : 258))
                          : (compact ? 144 : 242);
  if (remote && MAX(left, right) < 242) onLeft = NSApp.userInterfaceLayoutDirection == NSUserInterfaceLayoutDirectionLeftToRight;
  // In full screen the only clear strip is the leading edge of the sidebar.
  if (compact && MAX(left, right) < 104) onLeft = self.owner.contentView.userInterfaceLayoutDirection == NSUserInterfaceLayoutDirectionLeftToRight;
  CGFloat x = onLeft ? NSMinX(target) - width - 12 : NSMaxX(target) + 12;
  CGFloat y = NSMidY(target) - height / 2;
  NSRect frame = NSMakeRect(round(MAX(NSMinX(screen), MIN(x, NSMaxX(screen) - width))),
                            round(MAX(NSMinY(screen), MIN(y, NSMaxY(screen) - height))), width, height);
  if (self.panel.visible && NSEqualRects(self.panel.frame, frame) && NSEqualRects(self.target, target)) return;
  [self.hint orderOut:nil];
  self.target = target;
  if (!self.panel) self.panel = [[GhostexSetupPanel alloc] init];
  [self.panel setFrame:frame display:NO];
  NSView *card = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, width, height)];
  self.panel.contentView = card;
  card.wantsLayer = YES;
  card.layer.cornerRadius = 18;
  card.layer.backgroundColor = [NSColor.windowBackgroundColor colorWithAlphaComponent:1].CGColor;
  self.panel.hasShadow = YES;
  GhostexSetupIcon *icon = [[GhostexSetupIcon alloc] initWithFrame:NSMakeRect(width / 2 - 32, height - 79, 64, 64)];
  icon.bundle = self.screenBundle ?: NSBundle.mainBundle.bundleURL;
  icon.image = [NSWorkspace.sharedWorkspace iconForFile:icon.bundle.path];
  icon.imageScaling = NSImageScaleProportionallyUpOrDown;
  icon.toolTip = remote ? @"Drag GhostexScreen into the list in System Settings" : @"Drag Ghostex into the list in System Settings";
  [icon setAccessibilityLabel:icon.toolTip];
  self.icon = icon;
  [card addSubview:icon];
  NSString *arrow = onLeft ? @"→" : @"←";
  if (remote) {
    NSString *title = self.ready ? @"All set" : (self.recording ? GhostexScreenRecordingRow() : GhostexInputRow());
    NSString *body = self.ready ? (remoteDesktopRow
                                       ? @"GhostexScreen can now share and control this Mac. One more row: turn on GhostexScreen under Privacy & Security > Remote Desktop, so macOS stops asking every month to allow screen recording."
                                       : @"GhostexScreen can now share and control this Mac.") :
        (self.stale ? @"This Mac may still list an older GhostexScreen, even with its switch on. Select the old entry, click −, then drag this icon into the list and turn it on."
                    : @"Drag GhostexScreen into the list and turn it on. Already on? Select the old entry, click −, then drag this icon back in.");
    if (self.ready) {
      icon.image = [NSImage imageWithSystemSymbolName:@"checkmark.circle.fill" accessibilityDescription:@"Ready"];
      icon.contentTintColor = NSColor.systemGreenColor;
      icon.bundle = nil;
      icon.toolTip = nil;
      [icon setAccessibilityLabel:@"Ready"];
    } else {
      [self addText:arrow rect:NSMakeRect(onLeft ? 148 : 28, height - 64, 48, 38) size:28 bold:YES];
    }
    [self addText:title rect:NSMakeRect(6, height - 108, width - 12, 22) size:16 bold:YES];
    [self addText:body rect:NSMakeRect(12, 54, width - 24, height - 164) size:13 bold:NO];
  } else if (compact) {
    [self addText:[NSString stringWithFormat:@"Drag %@", arrow] rect:NSMakeRect(0, 40, width, 24) size:14 bold:YES];
  } else {
    [self addText:arrow rect:NSMakeRect(onLeft ? 148 : 28, height - 64, 48, 38) size:28 bold:YES];
    [self addText:self.recording ? GhostexScreenRecordingRow() : @"Full Disk Access"
              rect:NSMakeRect(6, 132, width - 12, 22) size:16 bold:YES];
    [self addText:self.recording ? @"Switch Ghostex on. If missing, drag this icon into the list. Quit and reopen if asked."
                                 : @"Drag this icon into the list and switch Ghostex on. Choose Later if offered, then set up Screen Recording."
              rect:NSMakeRect(14, 50, width - 28, 78) size:13 bold:NO];
  }
  NSButton *back = [NSButton buttonWithTitle:remote ? (self.ready ? @"Done" : @"Close") : (compact ? @"Setup" : @"Back to setup")
                                     target:self action:@selector(backToSetup:)];
  back.frame = compact ? NSMakeRect(6, 7, 80, 30) : NSMakeRect(37, 12, 150, 32);
  [card addSubview:back];
  [self.panel orderFrontRegardless];
  if (self.ready) return;
  CGFloat listX = NSMinX(target) + target.size.width *
      (card.userInterfaceLayoutDirection == NSUserInterfaceLayoutDirectionRightToLeft ? 0.34 : 0.66);
  [self demonstrateTo:NSMakePoint(MAX(NSMinX(screen) + 26, MIN(listX, NSMaxX(screen) - 26)),
                                  MAX(NSMinY(screen) + 26, MIN(NSMidY(target), NSMaxY(screen) - 26)))];
}

- (void)update {
  double x, y, w, h, sx, sy, sw, sh;
  NSRunningApplication *app = NSWorkspace.sharedWorkspace.frontmostApplication;
  NSString *front = app.bundleIdentifier;
  // The recording prompt can briefly return focus before Settings opens.
  // Retire the helper only after it has actually appeared beside Settings.
  if (self.screenBundle && self.panel && (!app || ![NSRunningApplication
      runningApplicationsWithBundleIdentifier:@"com.apple.systempreferences"].count)) {
    [self dismiss];
    return;
  }
  if (!self.screenBundle && (!self.owner || (self.panel && app.processIdentifier == NSProcessInfo.processInfo.processIdentifier))) {
    [self dismiss];
    return;
  }
  if ((!self.screenBundle && (!self.owner.visible || self.owner.miniaturized)) ||
      ![front isEqualToString:@"com.apple.systempreferences"] ||
      !GhostexGpuiSystemSettingsWindowFrame(&x, &y, &w, &h) ||
      !GhostexGpuiPermissionGuideScreenFrame(x, y, w, h, &sx, &sy, &sw, &sh)) {
    if (self.panel.visible) {
      [self.hint orderOut:nil];
      [self.panel orderOut:nil];
    }
    return;
  }
  CGFloat top = NSMaxY(NSScreen.screens.firstObject.frame);
  [self presentBeside:NSMakeRect(x, top - y - h, w, h)
         visibleFrame:NSMakeRect(sx, top - sy - sh, sw, sh)];
}
@end

static void followSettings(GhostexSetupGuide *guide) {
  __weak GhostexSetupGuide *weakGuide = guide;
  guide.timer = [NSTimer scheduledTimerWithTimeInterval:0.25 repeats:YES block:^(NSTimer * __unused timer) {
    [weakGuide update];
  }];
}

void *GhostexSetupGuideCreate(void *native_view, bool recording, bool reduce_motion) {
  NSView *view = (__bridge NSView *)native_view;
  if (!view.window) return NULL;
  GhostexSetupGuide *guide = [GhostexSetupGuide new];
  guide.owner = view.window;
  guide.recording = recording;
  guide.reduceMotion = reduce_motion;
  followSettings(guide);
  return (__bridge_retained void *)guide;
}

// CDXC:RemoteScreen 2026-12-20 DECISION: use onboarding's floating drag window,
// but the standalone signed GhostexScreen.app owns both grants.
static GhostexSetupGuide *screenGuide;

bool GhostexScreenGuideOpen(void) {
  return screenGuide.timer.valid;
}

void GhostexScreenGuideClose(void) {
  [screenGuide dismiss];
  screenGuide = nil;
}

void GhostexScreenGuideShow(const char *bundle, bool recording, bool stale, bool ready, bool remote_desktop) {
  if (!GhostexScreenGuideOpen()) {
    screenGuide = [GhostexSetupGuide new];
    followSettings(screenGuide);
  }
  screenGuide.cardTitle = nil;
  screenGuide.target = NSZeroRect;
  screenGuide.demonstrated = NO;
  screenGuide.screenBundle = [NSURL fileURLWithFileSystemRepresentation:bundle isDirectory:YES relativeToURL:nil];
  screenGuide.recording = recording;
  screenGuide.stale = stale;
  screenGuide.ready = ready;
  screenGuide.remoteDesktop = remote_desktop;
  [screenGuide update];
}

/// Settings > System > Permissions' card, in the same window as Remote screen's guide, so there is
/// never more than one beside System Settings. `drag`: the icon can be dragged into the list (the
/// lists that only have switches take nothing). Showing the same step again only moves its words.
void GhostexAllowCardShow(const char *bundle, const char *title, const char *body, bool drag,
                          bool ready, int32_t step, int32_t steps) {
  if (!GhostexScreenGuideOpen()) {
    screenGuide = [GhostexSetupGuide new];
    followSettings(screenGuide);
  }
  NSString *newTitle = [NSString stringWithUTF8String:title];
  if (![newTitle isEqualToString:screenGuide.cardTitle]) screenGuide.demonstrated = NO;
  screenGuide.cardTitle = newTitle;
  screenGuide.cardBody = [NSString stringWithUTF8String:body];
  screenGuide.cardDrag = drag;
  screenGuide.cardStep = step;
  screenGuide.cardSteps = steps;
  screenGuide.cardAnswer = 0;
  screenGuide.ready = ready;
  screenGuide.screenBundle = [NSURL fileURLWithPath:[NSFileManager.defaultManager
      stringWithFileSystemRepresentation:bundle length:strlen(bundle)]];
  screenGuide.target = NSZeroRect;
  [screenGuide update];
}

/// Whether System Settings is open at all.
bool GhostexAllowCardSettingsRuns(void) {
  return [NSRunningApplication
             runningApplicationsWithBundleIdentifier:@"com.apple.systempreferences"].count > 0;
}

/// What was pressed on the card: 0 nothing yet, 1 Skip, 2 Back to Ghostex, 3 the card is gone
/// (System Settings was quit).
int32_t GhostexAllowCardAnswer(void) {
  return GhostexScreenGuideOpen() ? (int32_t)screenGuide.cardAnswer : 3;
}

/// Whether System Settings shows a question over its window ("Ghostex may not be able to record
/// the contents of your screen until it is quit"): a second, smaller window of its own on top of
/// the first. Opening another pane while it is up does nothing.
bool GhostexAllowCardSettingsAsks(void) {
  double x, y, w, h;
  if (!GhostexGpuiSystemSettingsWindowFrame(&x, &y, &w, &h)) return false;
  pid_t pid = [NSRunningApplication
      runningApplicationsWithBundleIdentifier:@"com.apple.systempreferences"].firstObject.processIdentifier;
  NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(
      kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
  CGRect settings = CGRectMake(x, y, w, h);
  for (NSDictionary *info in windows) {
    CGRect bounds;
    if ([info[(id)kCGWindowOwnerPID] intValue] != pid ||
        !CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)info[(id)kCGWindowBounds], &bounds) ||
        CGRectEqualToRect(bounds, settings)) {
      continue;
    }
    if (bounds.size.width >= 200 && bounds.size.height >= 90 && CGRectIntersectsRect(bounds, settings)) {
      return true;
    }
  }
  return false;
}

void GhostexSetupGuideDismiss(void *handle) {
  GhostexSetupGuide *guide = (__bridge_transfer GhostexSetupGuide *)handle;
  [guide dismiss];
}
