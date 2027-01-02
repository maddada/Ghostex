#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/message.h>
#import <objc/runtime.h>
#import <stdbool.h>
#import <stdint.h>

void GhostexGpuiCEFRefreshSidebarPointerInside(void);
void GhostexGpuiShowChildWindowAboveParent(NSWindow *child, NSWindow *parent);
bool GhostexGpuiMayTakeKeyboard(void);
// The parent, or the one a drag took the window off (GpuiGhostexCapture.m).
NSWindow *GhostexGpuiCarryingWindow(NSWindow *window);

// CDXC:Sidebar 2026-09-09 DECISION:
// User: the collapsed sessions sidebar should slide in fluidly from the left edge on hover and use the same animation in reverse when the pointer leaves.
// User: narrow the reveal region from 30px to 10px at the sidebar edge to avoid triggering it too easily.
// User: while the companion is hidden, the top half reveals Sessions and the bottom half reveals the companion floating, with the same animation and dismissal; neither hover docks a pane. (Superseded 2026-09-20: the companion is gone and one panel carries the sidebar and the sessions column together; see the decision on GhostexGpuiNativeSidebarRevealRequest below.)
// User: Reveal Active Session opens the floating sidebar without changing its saved collapsed state; if it is not hovered within five seconds, animate it closed.
// The existing CEF view moves into a native child panel. Pointer observation does not intercept or reroute page input.

@interface GhostexGpuiSidebarRevealPanel : NSPanel
@end

@implementation GhostexGpuiSidebarRevealPanel
- (BOOL)canBecomeKeyWindow { return YES; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

// CDXC:Sidebar 2026-11-07 DECISION:
// User approved PR #455 ("OK after your notes are addressed"), including this overlap, as the
// hit-testing rule in ai/ui-rules.md requires; GitHub #432 asked for the idea. With the sidebar hidden, the floating sidebar shows the main window's
// own traffic lights in its top-left, where the window keeps them. The window's lights hide with
// the sidebar (Rust asks through `GhostexGpuiSetWindowControlsHidden`); once the panel has slid
// all the way in, the panel lends them back (`lent`) and leaves a hole the size of each light in
// its shape, so the real buttons show through with AppKit's own colours, hover glyphs, the green
// button's menu, Option-zoom and VoiceOver, and a click there reaches them: AppKit passes clicks
// through the fully transparent pixels of a non-opaque window. Holes, not drawn copies of the
// lights, are the one place the panel overlaps the window's own controls; copies of the buttons in the panel would draw grey, since the panel never becomes the main window.
static const NSWindowButton GhostexGpuiRevealWindowButtons[] = {
    NSWindowCloseButton, NSWindowMiniaturizeButton, NSWindowZoomButton};
static const void *GhostexGpuiWindowLightsHiddenKey = &GhostexGpuiWindowLightsHiddenKey;
static const void *GhostexGpuiWindowLightsLentKey = &GhostexGpuiWindowLightsLentKey;

/// Hidden while Rust asks for it and no floating panel has lent the lights back.
///
/// Hiding or showing a standard button makes AppKit lay the title bar out again at its default
/// spot, which loses the position GPUI gave the lights (`traffic_light_position`, 11 by 11.5 or one
/// frame gutter more) until the window next resizes. So AppKit's layout runs at once and the frames
/// the buttons and their container had a moment before are put back.
static void GhostexGpuiApplyWindowLights(NSWindow *window) {
  BOOL requested = [objc_getAssociatedObject(window, GhostexGpuiWindowLightsHiddenKey) boolValue];
  BOOL lent = [objc_getAssociatedObject(window, GhostexGpuiWindowLightsLentKey) boolValue];
  BOOL hidden = requested && !lent;
  NSButton *buttons[3];
  NSRect frames[3];
  BOOL changes = NO;
  for (size_t i = 0; i < 3; i++) {
    buttons[i] = [window standardWindowButton:GhostexGpuiRevealWindowButtons[i]];
    frames[i] = buttons[i].frame;
    if (buttons[i] && buttons[i].hidden != hidden) changes = YES;
  }
  if (!changes) return;
  NSView *container = buttons[0].superview.superview;
  NSRect containerFrame = container.frame;
  for (size_t i = 0; i < 3; i++) buttons[i].hidden = hidden;
  [container.superview layoutSubtreeIfNeeded];
  if (container && !NSEqualRects(container.frame, containerFrame)) container.frame = containerFrame;
  for (size_t i = 0; i < 3; i++) {
    if (!buttons[i]) continue;
    if (!NSEqualRects(buttons[i].frame, frames[i])) buttons[i].frame = frames[i];
    [buttons[i] updateTrackingAreas];
  }
  [container updateTrackingAreas];
}

static void GhostexGpuiSetWindowLightsLent(NSWindow *window, BOOL lent) {
  objc_setAssociatedObject(window, GhostexGpuiWindowLightsLentKey, @(lent), OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  GhostexGpuiApplyWindowLights(window);
}

static const void *GhostexGpuiRevealPanelNeverMainKey = &GhostexGpuiRevealPanelNeverMainKey;
static IMP GhostexGpuiRevealPanelCanBecomeMainOriginal;

static BOOL GhostexGpuiRevealPanelCanBecomeMain(NSWindow *window, SEL selector) {
  if ([objc_getAssociatedObject(window, GhostexGpuiRevealPanelNeverMainKey) boolValue]) return NO;
  return ((BOOL (*)(id, SEL))GhostexGpuiRevealPanelCanBecomeMainOriginal)(window, selector);
}

/// CDXC:Sidebar 2026-11-07 WHY:
/// GPUI's window classes answer YES to `canBecomeMainWindow`, panels included, where a plain NSPanel
/// answers NO. So a click into the floating sidebar made it the main window, the workspace window
/// lost main, and the traffic lights the panel shows for it (GhostexGpuiSetWindowLightsLent) drew
/// in their faint inactive style, through which the header's toggles under them showed (GitHub #432
/// follow-up). The panel takes keys as before but never becomes main, as an NSPanel normally can't.
/// Only this panel is marked: GPUI's other windows of the same class keep its answer. The method is
/// replaced on GPUI's own class and the instance keeps its class; changing the class of a window
/// AppKit observes with KVO made GPUI panic when it was freed (2026-11-06).
static void GhostexGpuiRevealPanelNeverMain(NSWindow *panel) {
  objc_setAssociatedObject(panel, GhostexGpuiRevealPanelNeverMainKey, @YES, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    Class owner = [panel class];
    unsigned count = 0;
    Method *methods = class_copyMethodList(owner, &count);
    Method own = NULL;
    for (unsigned i = 0; i < count; i++) {
      if (method_getName(methods[i]) == @selector(canBecomeMainWindow)) own = methods[i];
    }
    free(methods);
    // Only GPUI's own answer is replaced, never AppKit's NSPanel or NSWindow one.
    if (own) GhostexGpuiRevealPanelCanBecomeMainOriginal = method_setImplementation(own, (IMP)GhostexGpuiRevealPanelCanBecomeMain);
  });
  if (panel.isMainWindow) [panel.parentWindow makeMainWindow];
}

@interface GhostexGpuiSidebarReveal : NSObject
@property(nonatomic, weak) NSView *sidebar;
@property(nonatomic, weak) NSView *root;
@property(nonatomic, weak) NSView *originalSuperview;
@property(nonatomic) NSRect originalFrame;
@property(nonatomic, strong) GhostexGpuiSidebarRevealPanel *panel;
@property(nonatomic) NSTimeInterval outsideSince;
@property(nonatomic) BOOL attached;
@property(nonatomic) BOOL companion;
@property(nonatomic) NSTimeInterval requestedRevealDeadline;
// The sidebar was closed: it slides away wherever the pointer is.
@property(nonatomic) BOOL dismissed;
@property(nonatomic) NSRect targetFrame;
@property(nonatomic) double revealProgress;
@property(nonatomic) double revealVelocity;
@property(nonatomic) double revealTarget;
@property(nonatomic) NSTimeInterval revealSteppedAt;
/// How wide the closed sidebar is under the panel, which opens from that width: the narrow column
/// (`sidebar_closed_extent` in app/sidebar_rail/closed.rs), or 0.
@property(nonatomic) CGFloat closedWidth;
/// The content stands still at the panel's left edge while it opens from `closedWidth`; otherwise
/// it comes in with the right edge, as from nothing (`floating_reveal_opens_from_left` in
/// app/floating_reveal/model.rs).
@property(nonatomic) BOOL opensFromLeft;
/// Seconds for one slide, in or out. The GPUI panel is handed the Collapse animation speed
/// setting on every update; the legacy CEF panel keeps its 0.22s.
@property(nonatomic) double slideDuration;
@property(nonatomic, strong) NSTimer *animationTimer;
/// The GPUI panel's own view, whose content size is held while the panel slides.
@property(nonatomic, weak) NSView *hostView;
/// The panel shows its main window's own traffic lights in its top-left (`wantWindowLights:`).
@property(nonatomic) BOOL windowLightsWanted;
/// The lights are lent back to the window and show through the panel's holes now.
@property(nonatomic) BOOL windowLightsOpen;
@property(nonatomic, weak) NSWindow *windowLightsOwner;
/// The panel's corner radii (top-left, top-right, bottom-right, bottom-left) from
/// `floating_panel_corner_radii` in app/floating_reveal/host_macos.rs; `cornersOwned` once set.
@property(nonatomic) CGFloat topLeftRadius;
@property(nonatomic) CGFloat topRightRadius;
@property(nonatomic) CGFloat bottomRightRadius;
@property(nonatomic) CGFloat bottomLeftRadius;
@property(nonatomic) BOOL cornersOwned;
/// The step the panel's top-left corner takes around the window's lights (`floating_reveal_lights_tab`
/// in app/floating_reveal/model.rs): the tab's width and height from the panel's left and top edges
/// and its rounded bottom-right corner's radius, then `windowEdgeLine`. No step while the width is 0.
@property(nonatomic) CGFloat lightsTabWidth;
@property(nonatomic) CGFloat lightsTabHeight;
@property(nonatomic) CGFloat lightsTabRadius;
/// How much of the panel's top edge, right of the step, the panel leaves out so the window's own
/// top edge line shows through it (`FLOATING_PANEL_WINDOW_EDGE_LINE` in
/// app/floating_reveal/host_macos.rs). 0 for none.
@property(nonatomic) CGFloat windowEdgeLine;
- (void)layoutReveal;
- (void)animateIn;
- (void)animateTo:(double)target;
- (void)hide;
@end

/// One step of the panels' spring towards `target`: `GEOM` in packages/islands-core/src/spring.rs,
/// which the docked sidebar opens on, at the pace of Settings' Panel animations (`slideDuration`,
/// 0.2s at Normal).
static void GhostexGpuiRevealSpringStep(double *value, double *velocity, double target,
                                        double slideDuration, double elapsed) {
  const double damping = 0.94;
  double omega = 2 * M_PI / (0.36 * slideDuration / 0.2);
  double ringing = omega * sqrt(1 - damping * damping);
  double from = *value - target;
  double turn = (*velocity + damping * omega * from) / ringing;
  double decay = exp(-damping * omega * elapsed);
  double c = cos(ringing * elapsed), s = sin(ringing * elapsed);
  *value = target + decay * (from * c + turn * s);
  *velocity = decay * ((turn * ringing - damping * omega * from) * c -
                       (from * ringing + damping * omega * turn) * s);
}

@implementation GhostexGpuiSidebarReveal
// CDXC:Sidebar 2026-09-23 WHY:
// The GPUI panel slides by resizing its child window, and every intermediate width used to reach
// GPUI as a real resize: a new drawable, a full layout and a repaint of the sidebar and sessions
// column, several times a frame, with AppKit showing the resized window before GPUI had painted
// into it. That is what made the floating slide stutter and flash. While it slides the panel's
// view now holds its full content size (`ghostexSetContentSizeHeld:` in the GPUI macOS crate):
// GPUI keeps the frame it already drew, the layer shows it pinned to the window's right edge, and
// the pointer is mapped the same way, so the slide costs no rendering and cannot flash. Moving a
// full-width window instead would have pushed the panel past the main window's left edge.
// Opening from the narrow column the content is pinned left instead: the column widens into it.
- (void)setContentSizeHeld:(BOOL)held {
  NSView *view = self.hostView;
  SEL hold = self.opensFromLeft ? @selector(ghostexSetContentSizeHeldFromLeft:)
                                  : @selector(ghostexSetContentSizeHeld:);
  if (self.companion && [view respondsToSelector:hold]) {
    ((void (*)(id, SEL, BOOL))objc_msgSend)(view, hold, held);
  }
}

- (void)wantWindowLights:(BOOL)wanted {
  if (self.windowLightsWanted == wanted) return;
  self.windowLightsWanted = wanted;
  // A hole in a window's shape lets its shadow through too, which would shade the lights; the panel
  // that shows them casts none.
  self.panel.hasShadow = !wanted;
  [self.panel invalidateShadow];
  [self syncWindowLights];
}

/// Lights the window hides with its sidebar show only while the panel is all the way in: they
/// belong to the main window and stay where they are, so during a slide they would sit over the
/// header instead of the panel. Shown, the window draws them before the holes open; hidden, the
/// holes close before they go, so neither order shows what the window draws under them.
///
/// CDXC:Titlebar 2026-12-07 WHY:
/// The window keeps its lights in its corner while the sidebar is hidden (the rail's top slot) and
/// the panel starts at the rail's edge, over the green light, from the first frame of its slide. So the
/// holes stay open the whole time the window shows its own lights (Rust asked for none hidden),
/// and the lights stay visible and clickable while the panel slides in, sits open and slides out.
- (void)syncWindowLights {
  NSWindow *owner = self.windowLightsOwner ?: self.panel.parentWindow;
  BOOL ownerShowsLights =
      owner && ![objc_getAssociatedObject(owner, GhostexGpuiWindowLightsHiddenKey) boolValue];
  BOOL settled = self.revealTarget == 1 && self.revealProgress >= 1;
  BOOL open = self.attached && owner && self.windowLightsWanted && (settled || ownerShowsLights);
  if (open == self.windowLightsOpen) return;
  self.windowLightsOpen = open;
  if (open) {
    self.windowLightsOwner = owner;
    GhostexGpuiSetWindowLightsLent(owner, YES);
    [owner displayIfNeeded];
    [CATransaction flush];
    [self layoutCornerMask];
  } else {
    [self layoutCornerMask];
    [CATransaction flush];
    if (owner) GhostexGpuiSetWindowLightsLent(owner, NO);
    self.windowLightsOwner = nil;
  }
}

/// CDXC:Sidebar 2026-11-07 WHY:
/// The panel's corners take their own radii (`floating_panel_corner_radii` in
/// app/floating_reveal/host_macos.rs): the window's where they sit on its rounded corners, square on
/// the screen's in full screen, the work area card's inside the frame. The GPUI view, its glass and
/// wallpaper views each round all four corners alike and a mask can only cut more, so GPUI draws
/// them square (floating_reveal/window.rs) and the panel's content view is masked with all four.
/// The panel's left edge stays where it is while it slides, so the mask follows its live bounds.
- (void)layoutCornerMask {
  NSView *content = self.panel.contentView;
  if (!content) return;
  BOOL masked = self.cornersOwned || self.windowLightsOpen;
  if (!masked) {
    if (content.layer.mask) content.layer.mask = nil;
    return;
  }
  content.wantsLayer = YES;
  CAShapeLayer *mask = [content.layer.mask isKindOfClass:CAShapeLayer.class] ? (CAShapeLayer *)content.layer.mask : nil;
  NSRect bounds = content.bounds;
  CGFloat limit = MIN(bounds.size.width, bounds.size.height) / 2;
  CGFloat top = MIN(self.topLeftRadius, limit);
  CGFloat topRight = MIN(self.topRightRadius, limit);
  CGFloat bottomRight = MIN(self.bottomRightRadius, limit);
  CGFloat bottom = MIN(self.bottomLeftRadius, limit);
  // In the view's coordinates, which the layer's sublayers share: the top is the low y when flipped.
  CGFloat minX = NSMinX(bounds), maxX = NSMaxX(bounds);
  CGFloat topY = content.flipped ? NSMinY(bounds) : NSMaxY(bounds);
  CGFloat bottomY = content.flipped ? NSMaxY(bounds) : NSMinY(bounds);
  // The tab the panel leaves out under the window's lights, clamped to the panel's live bounds:
  // while it slides in it can be narrower than the tab. Its left edge stays put through the slide,
  // so the step keeps its place in the window, level with the work area card's.
  CGFloat tabWidth = MIN(MAX(0, self.lightsTabWidth), maxX - minX);
  CGFloat tabHeight = MIN(MAX(0, self.lightsTabHeight), NSHeight(bounds));
  BOOL tab = tabWidth > 0 && tabHeight > 0;
  CGMutablePathRef path = CGPathCreateMutable();
  if (tab) {
    CGFloat stepX = minX + tabWidth;
    CGFloat stepY = content.flipped ? topY + tabHeight : topY - tabHeight;
    CGFloat inner = MIN(MAX(0, self.lightsTabRadius), MIN(tabWidth, tabHeight));
    // CDXC:Titlebar 2026-12-08 DECISION:
    // User, of the floating sidebar and chat open from the rail (the #1440 build, "looks good
    // now"): "add this line please to the top of the floating chat/sessions list so it doesn't look
    // cut off here", pointing at the thin line along the window's top over the work area. That line
    // is the window's own edge, which macOS draws on the main window; the panel, a borderless child
    // window over the window's top, covered it from the step to its right edge. Right of the step
    // the panel's top edge now starts `windowEdgeLine` lower, so the window's line shows there and
    // runs on unbroken across the top: the same line, so the same colour and width under glass, art
    // and opaque themes, dark and light. It stays on the window's top edge and does not turn down
    // round the step, which lies inside the window (no outline round the step, Q806); over the tab
    // the main window shows its own line already.
    CGFloat edge = MIN(MAX(0, self.windowEdgeLine), MAX(0, tabHeight - inner));
    CGFloat edgeY = content.flipped ? topY + edge : topY - edge;
    CGPathMoveToPoint(path, NULL, stepX, edgeY);
    CGPathAddArcToPoint(path, NULL, maxX, edgeY, maxX, bottomY, topRight);
    CGPathAddArcToPoint(path, NULL, maxX, bottomY, minX, bottomY, bottomRight);
    CGPathAddArcToPoint(path, NULL, minX, bottomY, minX, topY, bottom);
    CGPathAddLineToPoint(path, NULL, minX, stepY);
    CGPathAddArcToPoint(path, NULL, stepX, stepY, stepX, topY, inner);
    CGPathAddLineToPoint(path, NULL, stepX, edgeY);
  } else {
    CGPathMoveToPoint(path, NULL, minX, (topY + bottomY) / 2);
    CGPathAddArcToPoint(path, NULL, minX, topY, maxX, topY, top);
    CGPathAddArcToPoint(path, NULL, maxX, topY, maxX, bottomY, topRight);
    CGPathAddArcToPoint(path, NULL, maxX, bottomY, minX, bottomY, bottomRight);
    CGPathAddArcToPoint(path, NULL, minX, bottomY, minX, topY, bottom);
  }
  CGPathCloseSubpath(path);
  // A hole over each of the window's lights, half a point wider than its 14pt frame, so the light
  // keeps its whole anti-aliased rim over the window's own background, as it does docked. What the
  // window draws under the lights is only the header's background: its toggles there draw nothing
  // while the lights are lent (`window_lights_over_header` in app/floating_reveal/model.rs). A hole
  // inside the frame covered the rim and made each light look smaller beside the window's own, and
  // one exactly on it still dimmed the rim's outer device pixel (compared at 2x with the docked
  // lights, 2026-11-07). A panel that steps around the lights leaves them out whole and needs none.
  NSWindow *owner = self.windowLightsOwner;
  if (self.windowLightsOpen && owner && !tab) {
    for (size_t i = 0; i < 3; i++) {
      NSButton *button = [owner standardWindowButton:GhostexGpuiRevealWindowButtons[i]];
      if (!button || button.hidden) continue;
      NSRect rect = [owner convertRectToScreen:[button convertRect:button.bounds toView:nil]];
      rect = [content convertRect:[self.panel convertRectFromScreen:rect] fromView:nil];
      CGPathAddEllipseInRect(path, NULL, NSRectToCGRect(NSInsetRect(rect, -0.5, -0.5)));
    }
  }
  [CATransaction begin];
  [CATransaction setDisableActions:YES];
  BOOL fresh = mask == nil;
  if (fresh) mask = [CAShapeLayer layer];
  mask.frame = content.layer.bounds;
  mask.fillRule = kCAFillRuleEvenOdd;
  mask.path = path;
  if (fresh) content.layer.mask = mask;
  [CATransaction commit];
  CGPathRelease(path);
  if (fresh) [self.panel invalidateShadow];
}

- (void)setCornerRadii:(const double *)radii lightsTab:(const double *)lightsTab {
  if (!radii) return;
  CGFloat tabWidth = lightsTab ? lightsTab[0] : 0;
  CGFloat tabHeight = lightsTab ? lightsTab[1] : 0;
  CGFloat tabRadius = lightsTab ? lightsTab[2] : 0;
  CGFloat edgeLine = lightsTab ? lightsTab[3] : 0;
  if (self.cornersOwned && self.topLeftRadius == radii[0] && self.topRightRadius == radii[1] &&
      self.bottomRightRadius == radii[2] && self.bottomLeftRadius == radii[3] &&
      self.lightsTabWidth == tabWidth && self.lightsTabHeight == tabHeight &&
      self.lightsTabRadius == tabRadius && self.windowEdgeLine == edgeLine) {
    return;
  }
  if (!self.cornersOwned) {
    // The mask shapes every corner now; the GPUI view's own rounding would cut the smaller ones.
    self.hostView.layer.cornerRadius = 0;
    self.cornersOwned = YES;
  }
  self.topLeftRadius = radii[0];
  self.topRightRadius = radii[1];
  self.bottomRightRadius = radii[2];
  self.bottomLeftRadius = radii[3];
  self.lightsTabWidth = tabWidth;
  self.lightsTabHeight = tabHeight;
  self.lightsTabRadius = tabRadius;
  self.windowEdgeLine = edgeLine;
  [self layoutCornerMask];
  [self.panel invalidateShadow];
}

- (void)layoutReveal {
  NSRect frame = self.targetFrame;
  CGFloat fullWidth = frame.size.width;
  CGFloat closed = MIN(self.closedWidth, fullWidth);
  double opened = MIN(1, MAX(0, self.revealProgress));
  frame.size.width = MAX(1, closed + (fullWidth - closed) * opened);
  // Over the column the list fades in as it starts to widen.
  self.panel.alphaValue = closed > 0 && self.opensFromLeft ? MIN(1, opened / 0.3) : 1;
  if (!NSEqualRects(self.panel.frame, frame)) [self.panel setFrame:frame display:NO];
  [self syncWindowLights];
  [self layoutCornerMask];
  if (self.companion) return;
  // Keep Chromium's viewport full-sized while the child window clips the
  // entering page. Resizing the page itself would reflow every session row.
  NSRect sidebarFrame = NSMakeRect(frame.size.width - fullWidth, 0, fullWidth, frame.size.height);
  if (!NSEqualRects(self.sidebar.frame, sidebarFrame)) self.sidebar.frame = sidebarFrame;
  GhostexGpuiCEFRefreshSidebarPointerInside();
}

- (void)animateIn {
  self.revealProgress = 0;
  self.revealVelocity = 0;
  // Held before the first narrow frame, so GPUI never lays out at a sliver.
  if (self.slideDuration > 0 && !(!self.companion && NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion)) {
    [self setContentSizeHeld:YES];
  }
  [self layoutReveal];
  GhostexGpuiShowChildWindowAboveParent(self.panel, self.panel.parentWindow);
  if (!self.companion) GhostexGpuiCEFRefreshSidebarPointerInside();
  [self animateTo:1];
}

- (void)animateTo:(double)target {
  if (self.revealTarget == target && (self.animationTimer || self.revealProgress == target)) return;
  [self.animationTimer invalidate];
  self.animationTimer = nil;
  self.revealTarget = target;
  // Leaving, the window takes its lights back before the panel starts to move.
  [self syncWindowLights];
  // The GPUI panel's duration comes from `floating_reveal_slide_duration` in
  // app/floating_reveal/model.rs, already 0 under Off or Reduce Motion, so it is not re-checked here.
  BOOL instant = self.slideDuration <= 0 ||
                 (!self.companion && NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion);
  if (instant) {
    self.revealProgress = target;
    self.revealVelocity = 0;
    [self setContentSizeHeld:NO];
    [self layoutReveal];
    if (target == 0) {
      [self.panel orderOut:nil];
      if (!self.companion) GhostexGpuiCEFRefreshSidebarPointerInside();
    }
    return;
  }
  self.revealSteppedAt = NSProcessInfo.processInfo.systemUptime;
  [self setContentSizeHeld:YES];
  __weak GhostexGpuiSidebarReveal *weakSelf = self;
  self.animationTimer = [NSTimer timerWithTimeInterval:1.0 / 120.0 repeats:YES block:^(NSTimer *timer) {
    GhostexGpuiSidebarReveal *state = weakSelf;
    if (!state || !state.attached) {
      [timer invalidate];
      [state setContentSizeHeld:NO];
      return;
    }
    double now = NSProcessInfo.processInfo.systemUptime;
    double progress = state.revealProgress, velocity = state.revealVelocity;
    GhostexGpuiRevealSpringStep(&progress, &velocity, state.revealTarget, state.slideDuration,
                                MAX(0, now - state.revealSteppedAt));
    state.revealSteppedAt = now;
    // Under half a pixel from rest. The end is exact: the hosts know a closed panel by its 0.
    BOOL settled = fabs(progress - state.revealTarget) < 0.0008 && fabs(velocity) < 0.02;
    state.revealProgress = settled ? state.revealTarget : progress;
    state.revealVelocity = settled ? 0 : velocity;
    [state layoutReveal];
    if (settled) {
      [timer invalidate];
      state.animationTimer = nil;
      [state setContentSizeHeld:NO];
      // Keep the CEF view in the hidden panel until Rust's next visibility
      // update detaches it and hides the browser together, avoiding a flash
      // in its old docked frame between animation completion and that update.
      if (state.revealTarget == 0) {
        [state.panel orderOut:nil];
        if (!state.companion) GhostexGpuiCEFRefreshSidebarPointerInside();
      }
    }
  }];
  [NSRunLoop.mainRunLoop addTimer:self.animationTimer forMode:NSRunLoopCommonModes];
}

- (void)hide {
  self.requestedRevealDeadline = 0;
  [self.animationTimer invalidate];
  self.animationTimer = nil;
  [self setContentSizeHeld:NO];
  self.windowLightsWanted = NO;
  [self syncWindowLights];
  if (!self.attached) return;
  NSWindow *parent = self.panel.parentWindow;
  BOOL wasKey = self.panel.keyWindow;
  [self.panel orderOut:nil];
  if (!self.companion) GhostexGpuiCEFRefreshSidebarPointerInside();
  [parent removeChildWindow:self.panel];
  if (!self.companion) {
    [self.sidebar removeFromSuperview];
    [self.originalSuperview addSubview:self.sidebar];
    self.sidebar.frame = self.originalFrame;
  }
  self.attached = NO;
  if (wasKey && parent.visible && GhostexGpuiMayTakeKeyboard()) [parent makeKeyWindow];
  self.outsideSince = 0;
}
@end

static const void *GhostexGpuiSidebarRevealKey = &GhostexGpuiSidebarRevealKey;

// The sidebar's editable-focus bridge is the only reason this passive
// panel should become key. Normal session/project clicks keep typing in the workspace.
void GhostexGpuiSidebarRevealFocusEditable(void *sidebarPtr) {
  NSView *sidebar = (__bridge NSView *)sidebarPtr;
  GhostexGpuiSidebarReveal *state = objc_getAssociatedObject(sidebar, GhostexGpuiSidebarRevealKey);
  if (state.attached && GhostexGpuiMayTakeKeyboard()) [state.panel makeKeyWindow];
}

void GhostexGpuiSidebarRevealDispose(void *sidebarPtr) {
  NSView *sidebar = (__bridge NSView *)sidebarPtr;
  GhostexGpuiSidebarReveal *state = objc_getAssociatedObject(sidebar, GhostexGpuiSidebarRevealKey);
  [state hide];
  [state.panel close];
  objc_setAssociatedObject(sidebar, GhostexGpuiSidebarRevealKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}

// A GPUI companion owns a separate window because its header, split controls,
// terminals, and chat pages all need their normal window-local layout and input.
static bool GhostexGpuiNativeRevealUpdate(void *rootPtr, void *popupPtr, bool enabled,
                                         double width, double titlebarHeight, double leftInset,
                                         double bottomInset,
                                         bool requested, bool sticky, double slideSeconds,
                                         bool windowControls, const double *radii,
                                         const double *lightsTab, double closedWidth,
                                         bool opensFromLeft, bool held) {
  NSView *root = (__bridge NSView *)rootPtr;
  NSView *popup = (__bridge NSView *)popupPtr;
  NSWindow *parent = root.window;
  GhostexGpuiSidebarReveal *state = objc_getAssociatedObject(popup, GhostexGpuiSidebarRevealKey);
  NSWindow *keyRoot = NSApp.keyWindow;
  while (GhostexGpuiCarryingWindow(keyRoot)) keyRoot = GhostexGpuiCarryingWindow(keyRoot);
  if (!enabled || !parent.visible || parent.miniaturized || !NSApp.active || keyRoot != parent) {
    [state hide];
    objc_setAssociatedObject(popup, GhostexGpuiSidebarRevealKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return false;
  }
  if (state && (!state.attached || (state.revealTarget == 0 && state.revealProgress == 0 && !state.animationTimer))) {
    [state hide];
    objc_setAssociatedObject(popup, GhostexGpuiSidebarRevealKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return false;
  }
  NSRect body = root.bounds;
  // `titlebarHeight` is the panel's top: the header's bottom, the window's top, or the work area
  // frame's gutter, which the panel then keeps at the bottom too (`bottomInset`).
  body.size.height = MAX(0, body.size.height - titlebarHeight - MAX(0, bottomInset));
  body.origin.y += root.flipped ? titlebarHeight : MAX(0, bottomInset);
  body = [parent convertRectToScreen:[root convertRect:body toView:nil]];
  // A docked sidebar keeps the window's left edge, so the panel starts where the workarea does.
  CGFloat inset = MIN(MAX(0, leftInset), body.size.width);
  NSRect frame = body;
  frame.origin.x += inset;
  frame.size.width = MIN(width, body.size.width - inset);
  if (!state) {
    state = [GhostexGpuiSidebarReveal new];
    state.companion = YES;
    state.root = root;
    state.hostView = popup;
    state.panel = (GhostexGpuiSidebarRevealPanel *)popup.window;
    state.panel.level = parent.level;
    state.panel.styleMask = NSWindowStyleMaskNonactivatingPanel;
    state.panel.hasShadow = YES;
    state.panel.hidesOnDeactivate = YES;
    [parent addChildWindow:state.panel ordered:NSWindowAbove];
    state.attached = YES;
    state.targetFrame = frame;
    state.slideDuration = slideSeconds;
    state.closedWidth = MAX(0, closedWidth);
    state.opensFromLeft = opensFromLeft;
    objc_setAssociatedObject(popup, GhostexGpuiSidebarRevealKey, state, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    GhostexGpuiRevealPanelNeverMain(state.panel);
    [state wantWindowLights:windowControls];
    [state setCornerRadii:radii lightsTab:lightsTab];
    if (sticky) {
      state.revealTarget = 1;
      state.revealProgress = 1;
      [state layoutReveal];
      GhostexGpuiShowChildWindowAboveParent(state.panel, parent);
    } else {
      [state animateIn];
    }
  } else {
    state.targetFrame = frame;
    // Pinning the rail or closing the sidebar under the panel changes what it goes back to.
    if (!state.animationTimer) {
      state.closedWidth = MAX(0, closedWidth);
      state.opensFromLeft = opensFromLeft;
    }
    // A settings change reaches the next slide; one already running keeps its clock.
    if (!state.animationTimer) state.slideDuration = slideSeconds;
    [state wantWindowLights:windowControls];
    [state setCornerRadii:radii lightsTab:lightsTab];
    [state layoutReveal];
  }
  if (state.dismissed) {
    [state animateTo:0];
    return true;
  }
  NSPoint pointer = NSEvent.mouseLocation;
  if (requested) state.requestedRevealDeadline = NSProcessInfo.processInfo.systemUptime + 5;
  if (state.requestedRevealDeadline > 0) {
    if (NSPointInRect(pointer, state.panel.frame)) state.requestedRevealDeadline = 0;
    else if (NSProcessInfo.processInfo.systemUptime < state.requestedRevealDeadline) {
      [state animateTo:1];
      return true;
    } else {
      state.requestedRevealDeadline = 0;
      [state animateTo:0];
      return true;
    }
  }
  // Beside a docked sidebar the pointer that opened the panel is still over the sidebar (its left
  // edge, or the session row that was clicked), so the sidebar's slot keeps the panel open too.
  NSRect keep = frame;
  keep.origin.x -= inset;
  keep.size.width += inset;
  BOOL inside = held || NSPointInRect(pointer, state.revealTarget == 0 ? state.panel.frame : keep);
  for (NSWindow *child in parent.childWindows) {
    if (child != state.panel && child.visible && NSPointInRect(pointer, child.frame)) inside = YES;
  }
  if (inside || NSEvent.pressedMouseButtons != 0) {
    state.outsideSince = 0;
    [state animateTo:1];
  } else {
    NSTimeInterval now = NSProcessInfo.processInfo.systemUptime;
    if (state.outsideSince == 0) state.outsideSince = now;
    if (now - state.outsideSince >= 0.2) [state animateTo:0];
  }
  return true;
}

bool GhostexGpuiCompanionRevealUpdate(void *root, void *popup, bool enabled, double width, double titlebarHeight) {
  return GhostexGpuiNativeRevealUpdate(root, popup, enabled, width, titlebarHeight, 0, false, false, 0, 0.22, false, NULL, NULL, 0, false, false);
}

bool GhostexGpuiNativeSidebarRevealUpdate(void *root, void *popup, bool enabled, double width, double titlebarHeight, double leftInset, double bottomInset, bool requested, bool sticky, double slideSeconds, bool windowControls, const double *radii, const double *lightsTab, double closedWidth, bool opensFromLeft, bool held) {
  return GhostexGpuiNativeRevealUpdate(root, popup, enabled, width, titlebarHeight, leftInset, bottomInset, requested, sticky, slideSeconds, windowControls, radii, lightsTab, closedWidth, opensFromLeft, held);
}

// Hides or shows the main window's own traffic lights as Rust asks: hidden while the sidebar is
// hidden. An open floating sidebar lends them back (GhostexGpuiSetWindowLightsLent). Rust calls it
// on every render of the window, so it only writes on a change.
void GhostexGpuiSetWindowControlsHidden(void *rootPtr, bool hidden) {
  NSWindow *window = ((__bridge NSView *)rootPtr).window;
  if (!window) return;
  NSNumber *requested = objc_getAssociatedObject(window, GhostexGpuiWindowLightsHiddenKey);
  if (!requested || requested.boolValue != hidden) {
    objc_setAssociatedObject(window, GhostexGpuiWindowLightsHiddenKey, @(hidden), OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  }
  GhostexGpuiApplyWindowLights(window);
}

void GhostexGpuiNativeSidebarRevealSetDismissed(void *popupPtr, bool dismissed) {
  NSView *popup = (__bridge NSView *)popupPtr;
  GhostexGpuiSidebarReveal *state = objc_getAssociatedObject(popup, GhostexGpuiSidebarRevealKey);
  state.dismissed = dismissed;
}

// Where the pointer is, from the window content's left. False while it is off the content.
bool GhostexGpuiRevealPointerX(void *rootPtr, double *x) {
  NSView *root = (__bridge NSView *)rootPtr;
  if (!root.window) return false;
  NSPoint point = [root convertPoint:[root.window convertPointFromScreen:NSEvent.mouseLocation] fromView:nil];
  *x = point.x;
  return NSPointInRect(point, root.bounds);
}

// True while the panel slides out, so Rust can take down the chat windows that sit over it.
bool GhostexGpuiNativeSidebarRevealLeaving(void *popupPtr) {
  NSView *popup = (__bridge NSView *)popupPtr;
  GhostexGpuiSidebarReveal *state = objc_getAssociatedObject(popup, GhostexGpuiSidebarRevealKey);
  return state.attached && state.revealTarget == 0;
}

// CDXC:Sidebar 2026-09-20 DECISION:
// User (ruling 7B, screen 10): edge-hover floating works on macOS, Windows and Linux, and its hot
// zone is a real edge strip rather than an invisible layer over the content. The strip is a GPUI
// sibling in the main window's body row and it is the only trigger, so this no longer measures the
// pointer against a 10px rectangle of its own: Wayland cannot answer where the pointer is, and two
// measurements would have made one gesture mean two things. It supersedes the 2026-09-09 clause at
// the top of this file that split the edge into a Sessions half and a companion half; phase 3
// deleted the companion, and one panel carries both columns in its place.
// The pointer is still read for the sticky case, where a layout change must not pull the sidebar
// out from under it. This observes the pointer; each GPUI child window owns its normal input.
int GhostexGpuiNativeSidebarRevealRequest(void *rootPtr, double width, double titlebarHeight, double leftInset, bool edgeHovered, bool requested, bool keepUnderPointer) {
  NSView *root = (__bridge NSView *)rootPtr;
  NSWindow *parent = root.window;
  NSWindow *keyRoot = NSApp.keyWindow;
  while (GhostexGpuiCarryingWindow(keyRoot)) keyRoot = GhostexGpuiCarryingWindow(keyRoot);
  if (!parent || !parent.visible || parent.miniaturized || !NSApp.active || keyRoot != parent) return 0;
  NSRect body = root.bounds;
  body.size.height = MAX(0, body.size.height - titlebarHeight);
  if (root.flipped) body.origin.y += titlebarHeight;
  body = [parent convertRectToScreen:[root convertRect:body toView:nil]];
  NSPoint pointer = NSEvent.mouseLocation;
  CGFloat inset = MIN(MAX(0, leftInset), body.size.width);
  NSRect slot = body;
  slot.origin.x += inset;
  slot.size.width = MIN(width, body.size.width - inset);
  // CDXC:Sidebar 2026-09-12 DECISION:
  // User: a project or view switch that hides the docked sidebar must not pull it out from under the pointer.
  // While the pointer is over the sidebar's slot it stays as the floating panel at full width, with no slide, and leaves through the ordinary pointer-leave dismissal in GhostexGpuiNativeRevealUpdate.
  if (requested || (keepUnderPointer && NSPointInRect(pointer, slot))) return 1;
  if (!edgeHovered || NSEvent.pressedMouseButtons != 0) return 0;
  return 1;
}

// The collapsed sidebar's hot zone: a transparent view over the left edge of the main window's
// content, kept above the CEF pages so a page reaching the window edge cannot hide it (the decision
// is on `floating_reveal_edge_want` in app/floating_reveal/edge_strip.rs). It takes the clicks in
// its frame and records the pointer for the reveal's poll: movement arms the reveal and leaving
// disarms it, as the GPUI zone does on the other platforms.
@interface GhostexGpuiRevealEdgeView : NSView
/// 0 nothing new, 1 the pointer moved in the zone (at `pendingYFraction` from the top), 2 it left.
@property(nonatomic) int pending;
@property(nonatomic) double pendingYFraction;
@end

@implementation GhostexGpuiRevealEdgeView
- (BOOL)isFlipped { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)event { return YES; }
- (void)updateTrackingAreas {
  for (NSTrackingArea *area in [self.trackingAreas copy]) [self removeTrackingArea:area];
  [self addTrackingArea:[[NSTrackingArea alloc]
      initWithRect:NSZeroRect
           options:NSTrackingMouseEnteredAndExited | NSTrackingMouseMoved |
                   NSTrackingActiveInActiveApp | NSTrackingInVisibleRect
             owner:self
          userInfo:nil]];
  [super updateTrackingAreas];
}
- (void)recordPointer:(NSEvent *)event {
  NSPoint point = [self convertPoint:event.locationInWindow fromView:nil];
  CGFloat height = self.bounds.size.height;
  self.pendingYFraction = height > 0 ? point.y / height : 0;
  self.pending = 1;
}
- (void)mouseEntered:(NSEvent *)event { [self recordPointer:event]; }
- (void)mouseMoved:(NSEvent *)event { [self recordPointer:event]; }
- (void)mouseExited:(NSEvent *)event { self.pending = 2; }
- (void)mouseDown:(NSEvent *)event {}
- (void)mouseUp:(NSEvent *)event {}
- (void)mouseDragged:(NSEvent *)event {}
- (void)rightMouseDown:(NSEvent *)event {}
- (void)rightMouseUp:(NSEvent *)event {}
- (void)otherMouseDown:(NSEvent *)event {}
- (void)otherMouseUp:(NSEvent *)event {}
@end

static const void *GhostexGpuiRevealEdgeKey = &GhostexGpuiRevealEdgeKey;

// `x` is where the zone starts: right of the rail when the window shows one (app/sidebar_rail/).
void GhostexGpuiRevealEdgeSync(void *rootPtr, bool visible, double x, double width) {
  NSView *root = (__bridge NSView *)rootPtr;
  if (!root) return;
  GhostexGpuiRevealEdgeView *edge = objc_getAssociatedObject(root, GhostexGpuiRevealEdgeKey);
  if (!visible) {
    if (edge) {
      [edge removeFromSuperview];
      objc_setAssociatedObject(root, GhostexGpuiRevealEdgeKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    }
    return;
  }
  if (!edge) {
    edge = [[GhostexGpuiRevealEdgeView alloc] initWithFrame:NSZeroRect];
    objc_setAssociatedObject(root, GhostexGpuiRevealEdgeKey, edge, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  }
  double left = MAX(0, MIN(x, root.bounds.size.width));
  NSRect frame = NSMakeRect(left, 0, MIN(width, root.bounds.size.width - left), root.bounds.size.height);
  if (!NSEqualRects(edge.frame, frame)) edge.frame = frame;
  // A CEF page created or reparented since the last sweep is added above this view.
  if (edge.superview != root || root.subviews.lastObject != edge) {
    [root addSubview:edge positioned:NSWindowAbove relativeTo:nil];
  }
}

int GhostexGpuiRevealEdgeTake(void *rootPtr, double *yFraction) {
  NSView *root = (__bridge NSView *)rootPtr;
  if (!root) return 0;
  GhostexGpuiRevealEdgeView *edge = objc_getAssociatedObject(root, GhostexGpuiRevealEdgeKey);
  if (!edge) return 0;
  int pending = edge.pending;
  if (yFraction) *yFraction = edge.pendingYFraction;
  edge.pending = 0;
  return pending;
}

bool GhostexGpuiReparentPaneNativeView(void *viewPtr, void *parentPtr, void *fromPtr) {
  NSView *view = (__bridge NSView *)viewPtr;
  NSView *parent = (__bridge NSView *)parentPtr;
  NSView *from = (__bridge NSView *)fromPtr;
  if (!view || !parent || view.superview == parent) return false;
  if (from && view.window != from.window) return false;
  [view removeFromSuperview];
  [parent addSubview:view];
  return true;
}

// Where AppKit put the window's traffic lights, in points from the window's left edge: the close
// button's left and the zoom button's right (`refresh_window_lights_span` in
// app/floating_reveal/host_macos.rs). Their size and spacing change between macOS releases, so the
// tab the work area card and the floating panels step around is measured from them.
bool GhostexGpuiWindowLightsSpan(void *rootPtr, double *left, double *right) {
  NSWindow *window = ((__bridge NSView *)rootPtr).window;
  NSButton *close = [window standardWindowButton:NSWindowCloseButton];
  NSButton *zoom = [window standardWindowButton:NSWindowZoomButton];
  if (!close.superview || !zoom.superview || !left || !right) return false;
  NSRect closeFrame = [close convertRect:close.bounds toView:nil];
  NSRect zoomFrame = [zoom convertRect:zoom.bounds toView:nil];
  if (NSMaxX(zoomFrame) <= NSMinX(closeFrame) || NSMinX(closeFrame) < 0) return false;
  *left = NSMinX(closeFrame);
  *right = NSMaxX(zoomFrame);
  return true;
}
