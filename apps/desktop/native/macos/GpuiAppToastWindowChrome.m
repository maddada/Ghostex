#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/runtime.h>

extern void GhostexGpuiCEFFocusGpuiRootView(void *nativeView);
extern NSWindow *GhostexGpuiCarryingWindow(NSWindow *window);
extern bool GhostexGpuiCEFFocusNativeView(void *nativeView);

static double gGhostexUserActivationGraceUntil = 0.0;

void GhostexGpuiNoteUserActivationGrace(double durationSeconds) {
  if (durationSeconds <= 0.0) {
    return;
  }
  double until = CACurrentMediaTime() + durationSeconds;
  if (until > gGhostexUserActivationGraceUntil) {
    gGhostexUserActivationGraceUntil = until;
  }
}

bool GhostexGpuiMayTakeKeyboard(void) {
  @autoreleasepool {
    return NSApp.active || CACurrentMediaTime() < gGhostexUserActivationGraceUntil;
  }
}

static char GhostexClosedWindowKey;

static BOOL GhostexGpuiIsGpuiWindow(NSWindow *window) {
  // An accessibility client makes AppKit swap a window's class for a subclass of it.
  for (Class type = object_getClass(window); type != Nil; type = class_getSuperclass(type)) {
    if (strncmp(class_getName(type), "GPUI", 4) == 0) {
      return YES;
    }
  }
  return NO;
}

static BOOL GhostexGpuiWindowHasClosed(NSWindow *window) {
  return objc_getAssociatedObject(window, &GhostexClosedWindowKey) != nil;
}

// Takes the closed window it watches off screen if anything orders it in again. The window owns it
// (`GhostexClosedWindowKey`), and AppKit sends no notification for such a window's return.
@interface GhostexClosedWindowWatcher : NSObject
@end

@implementation GhostexClosedWindowWatcher
- (void)observeValueForKeyPath:(NSString *)keyPath
                      ofObject:(id)object
                        change:(NSDictionary *)change
                       context:(void *)context {
  if (!((NSWindow *)object).isVisible) {
    return;
  }
  // AppKit is still in the middle of ordering it in.
  __weak NSWindow *weakWindow = object;
  dispatch_async(dispatch_get_main_queue(), ^{
    NSWindow *window = weakWindow;
    if (!window.isVisible) {
      return;
    }
    NSLog(@"Ghostex: a closed window came back on screen and was taken off it");
    for (NSWindow *child in [window.childWindows copy]) {
      [window removeChildWindow:child];
    }
    [window.parentWindow removeChildWindow:window];
    [window orderOut:nil];
  });
}
@end

// CDXC:AppModal 2026-12-24 WHY:
// The user's question card stayed on screen with dead buttons. A menu or tooltip over the card is an
// AppKit child of the card's window and stayed its child after the card closed. Showing a child
// orders its whole group in, so if anything still held the closed window for a few milliseconds, the
// menu taking the keyboard back put the card's last picture on screen again, with no GPUI window
// behind it to answer a click or close it. A closing window now lets go of its children (hidden with
// it, as AppKit does), and a closed GPUI window that still comes back on screen is taken off it: GPUI
// never shows a window again after closing it.
// SEE-ALSO: closed-window-check.m beside this file fails without either half.
static void GhostexGpuiKeepClosedWindowsOffScreen(void) {
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    NSNotificationCenter *center = [NSNotificationCenter defaultCenter];
    [center addObserverForName:NSWindowWillCloseNotification
                        object:nil
                         queue:nil
                    usingBlock:^(NSNotification *note) {
                      NSWindow *closing = note.object;
                      if (!GhostexGpuiIsGpuiWindow(closing)) {
                        return;
                      }
                      if (!GhostexGpuiWindowHasClosed(closing)) {
                        GhostexClosedWindowWatcher *watcher = [GhostexClosedWindowWatcher new];
                        objc_setAssociatedObject(closing, &GhostexClosedWindowKey, watcher,
                                                 OBJC_ASSOCIATION_RETAIN_NONATOMIC);
                        [closing addObserver:watcher forKeyPath:@"visible" options:0 context:NULL];
                      }
                      for (NSWindow *child in [closing.childWindows copy]) {
                        [closing removeChildWindow:child];
                        [child orderOut:nil];
                      }
                    }];
  });
}

static char GhostexPendingVisibilityObserversKey;

static void GhostexGpuiOrderChildWhenParentVisible(NSWindow *child,
                                                   NSWindow *parent) {
  if (child == nil || parent == nil || child == parent || child.isVisible) {
    return;
  }
  if (parent.isVisible) {
    child.level = parent.level;
    if (child.parentWindow != parent) {
      [parent addChildWindow:child ordered:NSWindowAbove];
    }
    [child orderWindow:NSWindowAbove relativeTo:parent.windowNumber];
    return;
  }
  if (objc_getAssociatedObject(child, &GhostexPendingVisibilityObserversKey) !=
      nil) {
    return;
  }
  NSNotificationCenter *center = [NSNotificationCenter defaultCenter];
  __weak NSWindow *weakChild = child;
  __weak NSWindow *weakParent = parent;
  __block NSArray<id> *observers = nil;
  void (^cleanup)(void) = ^{
    NSWindow *strongChild = weakChild;
    if (strongChild != nil) {
      objc_setAssociatedObject(strongChild,
                               &GhostexPendingVisibilityObserversKey, nil,
                               OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    }
    if (observers != nil) {
      for (id observer in observers) {
        [center removeObserver:observer];
      }
      observers = nil;
    }
  };
  void (^maybeOrderIn)(NSNotification *) = ^(NSNotification *note) {
    (void)note;
    NSWindow *strongChild = weakChild;
    NSWindow *strongParent = weakParent;
    if (strongChild == nil || strongParent == nil ||
        strongChild.parentWindow != strongParent) {
      cleanup();
      return;
    }
    if (strongParent.isVisible) {
      if (!strongChild.isVisible) {
        strongChild.level = strongParent.level;
        [strongChild orderWindow:NSWindowAbove
                      relativeTo:strongParent.windowNumber];
      }
      cleanup();
    }
  };
  void (^onWindowClose)(NSNotification *) = ^(NSNotification *note) {
    (void)note;
    cleanup();
  };
  id unhideObserver = [center
      addObserverForName:NSApplicationDidUnhideNotification
                  object:NSApp
                   queue:nil
              usingBlock:maybeOrderIn];
  id deminiObserver = [center
      addObserverForName:NSWindowDidDeminiaturizeNotification
                  object:parent
                   queue:nil
              usingBlock:maybeOrderIn];
  id keyObserver = [center
      addObserverForName:NSWindowDidBecomeKeyNotification
                  object:parent
                   queue:nil
              usingBlock:maybeOrderIn];
  id activeObserver = [center
      addObserverForName:NSApplicationDidBecomeActiveNotification
                  object:NSApp
                   queue:nil
              usingBlock:maybeOrderIn];
  id childCloseObserver = [center
      addObserverForName:NSWindowWillCloseNotification
                  object:child
                   queue:nil
              usingBlock:onWindowClose];
  id parentCloseObserver = [center
      addObserverForName:NSWindowWillCloseNotification
                  object:parent
                   queue:nil
              usingBlock:onWindowClose];
  observers = @[
    unhideObserver, deminiObserver, keyObserver, activeObserver,
    childCloseObserver, parentCloseObserver
  ];
  objc_setAssociatedObject(child, &GhostexPendingVisibilityObserversKey,
                           observers, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}

void GhostexGpuiEnsureChildWindowVisibleAboveParent(void *childNativeView,
                                                   void *parentNativeView) {
  @autoreleasepool {
    if (childNativeView == NULL || parentNativeView == NULL) {
      return;
    }
    NSWindow *child = ((__bridge NSView *)childNativeView).window;
    NSWindow *parent = ((__bridge NSView *)parentNativeView).window;
    if (child == nil || parent == nil || child == parent) {
      return;
    }
    GhostexGpuiOrderChildWhenParentVisible(child, parent);
  }
}

@interface GhostexUsageKeyboardFocus : NSObject
@property(nonatomic, weak) NSResponder *previous;
@property(nonatomic, weak) NSView *root;
@end
@implementation GhostexUsageKeyboardFocus
@end

static char GhostexUsageKeyboardFocusKey;

// CDXC:AgentProviders 2026-09-12 WHY:
// A non-activating usage popup needs keyboard input in GPUI, otherwise Tab and Space still reach Chromium's composer. Preserve its responder until the popup closes.
void GhostexGpuiBeginUsageKeyboardFocus(void *nativeView) {
  NSView *root = (__bridge NSView *)nativeView;
  if (!root.window) return;
  GhostexUsageKeyboardFocus *state = [GhostexUsageKeyboardFocus new];
  state.previous = root.window.firstResponder;
  state.root = root;
  objc_setAssociatedObject(root.window, &GhostexUsageKeyboardFocusKey, state,
                           OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  GhostexGpuiCEFFocusGpuiRootView(nativeView);
}

void GhostexGpuiEndUsageKeyboardFocus(void *nativeView) {
  NSView *root = (__bridge NSView *)nativeView;
  NSWindow *window = root.window;
  if (!window) return;
  GhostexUsageKeyboardFocus *state =
      objc_getAssociatedObject(window, &GhostexUsageKeyboardFocusKey);
  NSResponder *previous = state.previous;
  if (window.firstResponder == state.root &&
      [previous isKindOfClass:[NSView class]] &&
      ((NSView *)previous).window == window) {
    GhostexGpuiCEFFocusNativeView((__bridge void *)previous);
  }
  objc_setAssociatedObject(window, &GhostexUsageKeyboardFocusKey, nil,
                           OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}

void GhostexGpuiRemoveToastPopupWindowChrome(void *nativeView) {
  @autoreleasepool {
    if (nativeView == NULL) {
      return;
    }

    NSView *view = (__bridge NSView *)nativeView;
    NSWindow *window = view.window;
    if (window == nil) {
      return;
    }

    /*
     CDXC:AppModal 2026-07-04:
     App toasts render inside a transparent GPUI popup because native CEF and
     Ghostty child views draw above in-window GPUI layers. Strip all AppKit
     frame chrome from the popup host so macOS cannot draw a titlebar edge,
     border, or window shadow behind the actual toast card. Keep only the
     card border/background in GPUI.
     */
    /*
     CDXC:VoiceMode 2026-11-11 WHY:
     User: "i can't type in the text box" (the voice panel's, a pop-up with this chrome). Setting the
     style mask rebuilds the window's frame and leaves the window itself as first responder instead
     of GPUI's view, so a pop-up that takes the keyboard drew its caret but every typed key went to
     the window and was dropped (Cmd+C still worked: key equivalents travel the view tree). Measured
     on the panel's own window options: GPUIView before, GPUIPanel after. The responder the window
     had is put back.
     */
    NSResponder *responder = window.firstResponder;
    window.styleMask = NSWindowStyleMaskNonactivatingPanel;
    if (responder != nil && responder != window && window.firstResponder != responder) {
      [window makeFirstResponder:responder];
    }
    window.titleVisibility = NSWindowTitleHidden;
    window.titlebarAppearsTransparent = YES;
    window.opaque = NO;
    window.backgroundColor = NSColor.clearColor;
    window.hasShadow = NO;
    [window invalidateShadow];

    NSView *contentView = window.contentView;
    contentView.wantsLayer = YES;
    contentView.layer.backgroundColor = NSColor.clearColor.CGColor;
    view.wantsLayer = YES;
    view.layer.backgroundColor = NSColor.clearColor.CGColor;
  }
}

/*
 CDXC:AppModal 2026-08-18:
 gpui gives every WindowKind::PopUp window NSPopUpWindowLevel, which floats the
 toast panel above every other application. Toasts belong to the Ghostex main
 window, so attach the panel as a real AppKit child window at the parent's own
 level: it then stays ordered directly above the main window, follows it when
 the user moves it, disappears with it on miniaturize/hide, and no longer draws
 over whatever app the user switched to.
 */
void GhostexGpuiAttachToastPopupToMainWindow(void *toastNativeView,
                                             void *mainNativeView) {
  @autoreleasepool {
    if (toastNativeView == NULL || mainNativeView == NULL) {
      return;
    }

    NSWindow *toastWindow = ((__bridge NSView *)toastNativeView).window;
    NSWindow *mainWindow = ((__bridge NSView *)mainNativeView).window;
    if (toastWindow == nil || mainWindow == nil || toastWindow == mainWindow) {
      return;
    }

    GhostexGpuiKeepClosedWindowsOffScreen();
    toastWindow.level = mainWindow.level;
    if (toastWindow.parentWindow != mainWindow) {
      [mainWindow addChildWindow:toastWindow ordered:NSWindowAbove];
    }
    if (mainWindow.isVisible) {
      [toastWindow orderWindow:NSWindowAbove relativeTo:mainWindow.windowNumber];
    } else {
      GhostexGpuiOrderChildWhenParentVisible(toastWindow, mainWindow);
    }
  }
}

/*
 CDXC:Onboarding 2026-09-15 DECISION:
 User: "the modal must stay on top of the main ghostex app and centered on top
 of it". gpui opens the onboarding host as an independent NSWindow, so clicking
 the workspace behind it raised the main window over the modal. Attaching it as
 an AppKit child window (ordered above, at the parent's level) keeps it above the
 main window no matter which one is key, and moves it with the main window so it
 stays centered where the launcher placed it. The window-will-close observer
 detaches it first: a child window closed while still attached lingers in the
 parent's childWindows list and can be ordered back in with the parent.
 */
static void GhostexGpuiAttachChildWindow(void *modalNativeView,
                                        void *mainNativeView, BOOL activate) {
  @autoreleasepool {
    if (modalNativeView == NULL || mainNativeView == NULL) {
      return;
    }

    NSWindow *modalWindow = ((__bridge NSView *)modalNativeView).window;
    NSWindow *mainWindow = ((__bridge NSView *)mainNativeView).window;
    if (modalWindow == nil || mainWindow == nil || modalWindow == mainWindow) {
      return;
    }

    GhostexGpuiKeepClosedWindowsOffScreen();
    modalWindow.level = mainWindow.level;
    if (modalWindow.parentWindow != mainWindow && !GhostexGpuiWindowHasClosed(mainWindow)) {
      [mainWindow addChildWindow:modalWindow ordered:NSWindowAbove];
    }
    __block id observer = [[NSNotificationCenter defaultCenter]
        addObserverForName:NSWindowWillCloseNotification
                    object:modalWindow
                     queue:nil
                usingBlock:^(NSNotification *note) {
                  NSWindow *closing = note.object;
                  NSWindow *parent = closing.parentWindow;
                  if (parent != nil) {
                    [parent removeChildWindow:closing];
                  }
                  if (observer != nil) {
                    [[NSNotificationCenter defaultCenter] removeObserver:observer];
                    observer = nil;
                  }
                }];
    if (activate && GhostexGpuiMayTakeKeyboard()) {
      [modalWindow makeKeyAndOrderFront:nil];
    } else if (mainWindow.isVisible) {
      [modalWindow orderWindow:NSWindowAbove relativeTo:mainWindow.windowNumber];
    } else if (activate) {
      GhostexGpuiOrderChildWhenParentVisible(modalWindow, mainWindow);
    }
  }
}

void GhostexGpuiAttachAppModalWindowToMainWindow(void *modalNativeView,
                                               void *mainNativeView) {
  GhostexGpuiAttachChildWindow(modalNativeView, mainNativeView, YES);
}

// CDXC:SessionChat 2026-09-17 WHY:
// Autocomplete owns a child window but typing must remain in the composer's window.
// It keeps the shadowless chrome set above: the macOS window shadow outlines the rounded card with
// a dark hairline that React's picker does not have, which read as a black border in light mode.
void GhostexGpuiAttachComposerSuggestionsWindow(void *nativeView,
                                               void *mainNativeView) {
  NSWindow *window = ((__bridge NSView *)nativeView).window;
  GhostexGpuiRemoveToastPopupWindowChrome(nativeView);
  if ([window isKindOfClass:[NSPanel class]]) {
    ((NSPanel *)window).becomesKeyOnlyIfNeeded = YES;
  }
  GhostexGpuiAttachChildWindow(nativeView, mainNativeView, NO);
}

// A frosted chat control fades as a whole window, blur included (the fork switcher at rest).
void GhostexGpuiSetChildWindowAlpha(void *nativeView, double alpha) {
  NSWindow *window = ((__bridge NSView *)nativeView).window;
  if (window != nil && window.alphaValue != alpha) {
    window.alphaValue = alpha;
  }
}

// CDXC:SessionChat 2026-09-19 WHY:
// A pane-sized chat overlay (the image preview) has to follow its pane when a divider or the main
// window is resized. GPUI can resize a window but not move it, and a pane resized from its left or
// top edge moves as well, so the frame is set here. The rect is in the main window's content
// coordinates, top-left origin, which is what GPUI reports for the pane.
void GhostexGpuiSetChildWindowContentFrame(void *childNativeView,
                                          void *mainNativeView, double x,
                                          double y, double width,
                                          double height) {
  @autoreleasepool {
    if (childNativeView == NULL || mainNativeView == NULL) {
      return;
    }
    NSWindow *child = ((__bridge NSView *)childNativeView).window;
    NSWindow *mainWindow = ((__bridge NSView *)mainNativeView).window;
    if (child == nil || mainWindow == nil || child == mainWindow) {
      return;
    }
    NSRect content = [mainWindow contentRectForFrameRect:mainWindow.frame];
    NSRect frame = NSMakeRect(content.origin.x + x,
                              content.origin.y + content.size.height - y - height,
                              width, height);
    if (!NSEqualRects(child.frame, frame)) {
      [child setFrame:frame display:YES];
    }
  }
}

// Fades a just-opened popup window in, its backdrop blur and shadow with it. Runs before the window's
// first flush, so it never shows at full alpha first.
// CDXC:AgentProviders 2026-11-11 WHY:
// The user's trace of a usage meter click showed the main window's own alpha drop to 0 and climb
// back over 150ms: this fade was handed the main window. The app's main window is never faded
// (a pop-up or chat menu window never becomes main); it is refused (0) so the caller can log it.
int GhostexGpuiFadeInPopupWindow(void *nativeView, double seconds) {
  @autoreleasepool {
    if (nativeView == NULL) {
      return 0;
    }
    NSWindow *window = ((__bridge NSView *)nativeView).window;
    if (window == nil || window == NSApp.mainWindow || window.isMainWindow) {
      return 0;
    }
    window.alphaValue = 0.0;
    [NSAnimationContext
        runAnimationGroup:^(NSAnimationContext *context) {
          context.duration = seconds;
          context.timingFunction =
              [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionEaseOut];
          window.animator.alphaValue = 1.0;
        }
        completionHandler:nil];
    return 1;
  }
}

// Fades a popup window out, its backdrop blur and shadow with it; the caller removes the window
// once the fade has run. Like the fade in, never the app's main window (0 when refused).
int GhostexGpuiFadeOutPopupWindow(void *nativeView, double seconds) {
  @autoreleasepool {
    if (nativeView == NULL) {
      return 0;
    }
    NSWindow *window = ((__bridge NSView *)nativeView).window;
    if (window == nil || window == NSApp.mainWindow || window.isMainWindow) {
      return 0;
    }
    [NSAnimationContext
        runAnimationGroup:^(NSAnimationContext *context) {
          context.duration = seconds;
          context.timingFunction =
              [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionEaseIn];
          window.animator.alphaValue = 0.0;
        }
        completionHandler:nil];
    return 1;
  }
}

// Keeps a bordered floating panel (DockAskPanel) visually invisible while it measures and fits
// itself on its first frame: drops its shadow and sets alphaValue to 0.001 (above 0.0 so AppKit
// still reports NSWindowOcclusionStateVisible and GPUI keeps drawing it; 0.001 * 255 rounds to 0
// in 8-bit colour so neither the macOS window rim nor any pixel shows). Never touches the main
// window.
void GhostexGpuiHideHeldPanelWindow(void *nativeView) {
  @autoreleasepool {
    if (nativeView == NULL) {
      return;
    }
    NSWindow *window = ((__bridge NSView *)nativeView).window;
    if (window == nil || window == NSApp.mainWindow || window.isMainWindow) {
      return;
    }
    window.hasShadow = NO;
    window.alphaValue = 0.001;
  }
}

// Restores a held floating panel's shadow and full alpha once it has been sized to its content,
// called on the same frame tick that paints its content opaque.
void GhostexGpuiRevealHeldPanelWindow(void *nativeView) {
  @autoreleasepool {
    if (nativeView == NULL) {
      return;
    }
    NSWindow *window = ((__bridge NSView *)nativeView).window;
    if (window == nil || window == NSApp.mainWindow || window.isMainWindow) {
      return;
    }
    window.hasShadow = YES;
    [window invalidateShadow];
    window.alphaValue = 1.0;
  }
}

void GhostexGpuiPrepareTitlebarPopupWindow(void *nativeView) {
  @autoreleasepool {
    if (nativeView == NULL) {
      return;
    }

    NSView *view = (__bridge NSView *)nativeView;
    NSWindow *window = view.window;
    if (window == nil) {
      return;
    }

    GhostexGpuiRemoveToastPopupWindowChrome(nativeView);
    if ([window isKindOfClass:[NSPanel class]]) {
      /*
       Titlebar dropdown panels must never take key status from the main
       window: the menu is mouse-driven, Escape is handled by the main
       window, and a key-stealing panel makes the whole app look
       deactivated the moment the menu opens.
       */
      ((NSPanel *)window).becomesKeyOnlyIfNeeded = YES;
      window.hidesOnDeactivate = NO;
    }
    if (GhostexGpuiMayTakeKeyboard()) {
      [window orderFrontRegardless];
    } else {
      window.level = NSNormalWindowLevel;
      [window orderFront:nil];
    }
  }
}

// Where the pointer is, in GPUI's global space: points from the top-left corner of the primary
// display (the one whose bottom-left corner is AppKit's origin), which is the space window frames
// are opened in.
bool GhostexGpuiPointerScreenLocation(double *x, double *y) {
  NSScreen *primary = NSScreen.screens.firstObject;
  if (primary == nil || x == NULL || y == NULL) {
    return false;
  }
  NSPoint location = NSEvent.mouseLocation;
  *x = location.x;
  *y = NSMaxY(primary.frame) - location.y;
  return true;
}

// The "Copied!" bubble's window (app/window/copied_indicator.rs): a borderless non-activating
// panel that ignores the mouse, so a click made while it fades lands on whatever it floats over,
// and that joins every Space, so it shows over a fullscreen window too.
void GhostexGpuiPrepareCopiedIndicatorWindow(void *nativeView) {
  @autoreleasepool {
    NSView *view = (__bridge NSView *)nativeView;
    NSWindow *window = view.window;
    if (window == nil) {
      return;
    }
    GhostexGpuiRemoveToastPopupWindowChrome(nativeView);
    window.ignoresMouseEvents = YES;
    window.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
                                NSWindowCollectionBehaviorFullScreenAuxiliary |
                                NSWindowCollectionBehaviorIgnoresCycle |
                                NSWindowCollectionBehaviorTransient;
    if ([window isKindOfClass:[NSPanel class]]) {
      ((NSPanel *)window).becomesKeyOnlyIfNeeded = YES;
      window.hidesOnDeactivate = NO;
    }
    [window orderFrontRegardless];
  }
}

// CDXC:AppModal 2026-09-27 WHY:
// Shows `child` attached directly above `parent` without `orderFront:`. On an attached child that
// call brings the parent's whole group forward, so a main-window tooltip, menu or panel that
// appeared while an app modal was open (Saved Prompts, reached by a right-click whose pointer then
// rested on the button's tooltip) raised the main window over the modal and the modal looked
// closed. Re-attaching keeps the child above the parent's other child windows, as `orderFront:` did.
// SEE-ALSO: GpuiSidebarReveal.m and GpuiDocsDrawer.m show their panels through this too.
void GhostexGpuiShowChildWindowAboveParent(NSWindow *child, NSWindow *parent) {
  if (child == nil) {
    return;
  }
  if (parent == nil || parent == child) {
    [child orderFront:nil];
    return;
  }
  // What it belonged to is gone, so there is nothing to show it over.
  if (GhostexGpuiWindowHasClosed(parent)) {
    return;
  }
  if (child.parentWindow != nil) {
    [child.parentWindow removeChildWindow:child];
  }
  [parent addChildWindow:child ordered:NSWindowAbove];
  [child orderWindow:NSWindowAbove relativeTo:parent.windowNumber];
}

// Whether the window holding `childNativeView` is attached to the one holding `parentNativeView`,
// directly or through other child windows: a workspace window that closes while another stays open
// closes what it carries (app/workspace_windows/close.rs).
bool GhostexGpuiWindowIsAttachedTo(void *childNativeView, void *parentNativeView) {
  @autoreleasepool {
    if (childNativeView == NULL || parentNativeView == NULL) {
      return false;
    }
    NSWindow *child = ((__bridge NSView *)childNativeView).window;
    NSWindow *parent = ((__bridge NSView *)parentNativeView).window;
    if (child == nil || parent == nil || child == parent) {
      return false;
    }
    // A child dragged off its parent (GpuiGhostexCapture.m) is still carried by it.
    for (NSWindow *ancestor = GhostexGpuiCarryingWindow(child); ancestor != nil;
         ancestor = GhostexGpuiCarryingWindow(ancestor)) {
      if (ancestor == parent) {
        return true;
      }
    }
    return false;
  }
}

// CDXC:Theming 2026-09-25 WHY:
// Under window glass the app's menus and tooltips draw in small frosted child windows, and only
// one of each kind is up at a time, so each kind keeps one window and hides it between uses:
// creating a GPUI window pays for a new Metal surface every time a tooltip appears. Hiding orders
// the child out; showing orders it back in above its parent (re-attaching it, since an ordered-out
// child can be dropped from the parent's list). A tooltip window also ignores the mouse, so it can
// never take the hover away from the control it describes.
void GhostexGpuiSetFrostedChildWindowVisible(void *childNativeView,
                                            void *mainNativeView,
                                            bool visible) {
  @autoreleasepool {
    if (childNativeView == NULL) {
      return;
    }
    NSWindow *child = ((__bridge NSView *)childNativeView).window;
    if (child == nil) {
      return;
    }
    if (!visible) {
      [child orderOut:nil];
      return;
    }
    NSWindow *mainWindow =
        mainNativeView == NULL ? nil : ((__bridge NSView *)mainNativeView).window;
    if (mainWindow != nil && mainWindow != child) {
      child.level = mainWindow.level;
    }
    GhostexGpuiShowChildWindowAboveParent(child, mainWindow);
  }
}

// Whether Ghostex is the frontmost app, so a closing modal can hand key status back to the main
// window without pulling Ghostex in front of the app the user switched to.
bool GhostexGpuiApplicationIsActive(void) {
  @autoreleasepool {
    return NSApp.active;
  }
}

void GhostexGpuiSetWindowIgnoresMouse(void *nativeView, bool ignores) {
  @autoreleasepool {
    if (nativeView == NULL) {
      return;
    }
    NSWindow *window = ((__bridge NSView *)nativeView).window;
    window.ignoresMouseEvents = ignores;
  }
}

// Gives a pop-up window (whose chrome removal took its shadow away) a shadow, or takes it off, and
// works its shape out again from what the window drew last (the page window's ⋯ menu,
// frosted_host.rs `host_casts_shadow`).
void GhostexGpuiSetWindowCastsShadow(void *nativeView, bool casts) {
  @autoreleasepool {
    if (nativeView == NULL) {
      return;
    }
    NSWindow *window = ((__bridge NSView *)nativeView).window;
    if (window == nil) {
      return;
    }
    if (window.hasShadow != casts) {
      window.hasShadow = casts;
    }
    [window invalidateShadow];
  }
}

// Names a window so AppKit-side observers can tell it apart (the sidebar's outside-click monitor
// in GpuiCefAppKitHooks.m recognises the frosted sidebar menu this way).
void GhostexGpuiSetWindowIdentifier(void *nativeView, const char *identifier) {
  @autoreleasepool {
    if (nativeView == NULL || identifier == NULL) {
      return;
    }
    NSWindow *window = ((__bridge NSView *)nativeView).window;
    window.identifier = [NSString stringWithUTF8String:identifier];
  }
}
