#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <WebKit/WebKit.h>

/*
 CDXC:RemoteScreen 2026-11-27 WHY:
 The remote screen's viewer (the screen helper's own page, through gxserver's ticket proxy) decodes H.264 with WebCodecs, and Ghostex's CEF was a stock build without H.264 until 2026-12-27 (measured in a test copy on 2026-11-27: VideoDecoder.isConfigSupported is false for every avc1 profile, true for VP8, VP9 and AV1). WKWebView decodes H.264 in hardware, so the window shows the viewer in the system web view, a plain child of the window's GPUI view that fills it. It stays on the viewer's own address: any other navigation or new window is refused, so a page that went wrong cannot become a browser here. It takes the keyboard when made and whenever its window becomes key, since every key belongs to the remote computer.
 SEE-ALSO: apps/desktop/src/app/window/remote_screen/web_view.rs (the Rust side and the Windows WebView2 twin), native/macos/GpuiIntroVideoWebView.m (the same shape for the intro video).
*/
typedef void (*GhostexRemoteScreenHeard)(void *context, const char *message);
/* A picture of the page as BGRA rows (premultiplied, the byte order GPUI's atlas takes), or NULL when WebKit took none. */
typedef void (*GhostexRemoteScreenPicture)(void *context, const uint8_t *bgra, size_t width,
                                           size_t height, size_t bytesPerRow);

static NSString *const GhostexRemoteScreenChannel = @"voxlHost";

/* The content controller keeps its handler, and the web view keeps the controller, so the handler is an object of its own: the web view as its own handler would never be released. */
@interface GhostexRemoteScreenListener : NSObject <WKScriptMessageHandler>
@property(nonatomic) GhostexRemoteScreenHeard heard;
@property(nonatomic) void *context;
@end

@implementation GhostexRemoteScreenListener

- (void)userContentController:(WKUserContentController *)controller
      didReceiveScriptMessage:(WKScriptMessage *)message {
  if (self.heard != NULL && message.frameInfo.isMainFrame &&
      [message.body isKindOfClass:[NSString class]]) {
    self.heard(self.context, [(NSString *)message.body UTF8String]);
  }
}

@end

@interface GhostexRemoteScreenWebView : WKWebView <WKNavigationDelegate, WKUIDelegate>
@property(nonatomic, copy) NSString *allowedPrefix;
/* The window draws over the page (a menu, over its picture): it stays hidden until uncovered, whatever its frame does. */
@property(nonatomic) BOOL coveredByApp;
@property(nonatomic, strong) GhostexRemoteScreenListener *listener;
/* The device the page was last told scrolling comes from, and when it last scrolled. */
@property(nonatomic, copy) NSString *wheelDevice;
@property(nonatomic) NSTimeInterval wheelAt;
/* The left Option key is a modifier on the viewed computer. */
@property(nonatomic) BOOL plainLeftOption;
/* Sees keys before Ghostex's own shortcuts and menus do. */
@property(nonatomic, strong) id keyMonitor;
/* Takes the system's own shortcuts while the window is in full screen. */
@property(nonatomic) CFMachPortRef systemKeys;
@property(nonatomic) CFRunLoopSourceRef systemKeysSource;
- (BOOL)takeSystemKey:(CGEventRef)event;
@end

static NSString *const GhostexAskedForSystemKeys = @"GhostexRemoteScreenAskedForSystemKeys";

/* The device bit of the left Option key in an event's flags (IOKit's NX_DEVICELALTKEYMASK). */
static const NSEventModifierFlags GhostexLeftOption = 0x20;

static CGEventRef GhostexRemoteScreenSystemKey(CGEventTapProxy proxy, CGEventType type, CGEventRef event,
                                               void *context) {
  GhostexRemoteScreenWebView *webView = (__bridge GhostexRemoteScreenWebView *)context;
  // macOS turns off a tap that answered late once.
  if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
    if (webView.systemKeys != NULL) {
      CGEventTapEnable(webView.systemKeys, true);
    }
    return event;
  }
  return [webView takeSystemKey:event] ? NULL : event;
}

@implementation GhostexRemoteScreenWebView

- (void)webView:(WKWebView *)webView
    decidePolicyForNavigationAction:(WKNavigationAction *)navigationAction
                    decisionHandler:(void (^)(WKNavigationActionPolicy))decisionHandler {
  NSString *address = navigationAction.request.URL.absoluteString;
  // Subframes and the page itself must stay under the viewer's own path.
  if (address != nil && [address hasPrefix:self.allowedPrefix]) {
    decisionHandler(WKNavigationActionPolicyAllow);
    return;
  }
  decisionHandler(WKNavigationActionPolicyCancel);
}

- (WKWebView *)webView:(WKWebView *)webView
    createWebViewWithConfiguration:(WKWebViewConfiguration *)configuration
               forNavigationAction:(WKNavigationAction *)navigationAction
                    windowFeatures:(WKWindowFeatures *)windowFeatures {
  return nil;
}

/*
 CDXC:RemoteScreen 2026-12-24 WHY:
 Reverse mouse scrolling and Reverse trackpad scrolling need the device, and WebKit's wheel events look the same for both (wheelDelta is always three times the delta). Only the NSEvent tells: a trackpad's scrolling has a phase or a momentum phase, a wheel's has none, also when a smooth wheel gives precise deltas. A Magic Mouse has phases too, so it counts as a trackpad. The page hears it before the scroll that needs it, again at each new scroll in case it was loaded anew.
*/
- (void)scrollWheel:(NSEvent *)event {
  BOOL trackpad = event.phase != NSEventPhaseNone || event.momentumPhase != NSEventPhaseNone;
  NSString *device = trackpad ? @"trackpad" : @"mouse";
  if (![device isEqualToString:self.wheelDevice] || event.timestamp - self.wheelAt > 0.2) {
    self.wheelDevice = device;
    [self evaluateJavaScript:[NSString stringWithFormat:@"window.voxlHost&&window.voxlHost({t:'wheelDevice',device:'%@'})", device]
           completionHandler:nil];
  }
  self.wheelAt = event.timestamp;
  [super scrollWheel:event];
}

/*
 CDXC:RemoteScreen 2026-12-27 WHY:
 With left Option as the viewed computer's Alt, WebKit would still make Option's own character of the next key (Alt+F there got "ƒ"), or start an accent for a dead key and give the page no key at all. The page can't undo either: WebKit has no layout map. So the press reaches WebKit as the plain key; the page has Alt down already, from the Option key itself. Right Option keeps typing its characters.
*/
- (NSEvent *)forPage:(NSEvent *)event {
  // A system shortcut comes from the event tap, without a window.
  BOOL tapped = event.windowNumber != self.window.windowNumber;
  BOOL plainOption = self.plainLeftOption && (event.modifierFlags & GhostexLeftOption) != 0;
  if (!plainOption && !tapped) {
    return event;
  }
  if (!plainOption) {
    return [NSEvent keyEventWithType:event.type
                                   location:event.locationInWindow
                              modifierFlags:event.modifierFlags
                                  timestamp:event.timestamp
                               windowNumber:self.window.windowNumber
                                    context:nil
                                 characters:event.characters ?: @""
                charactersIgnoringModifiers:event.charactersIgnoringModifiers ?: @""
                                  isARepeat:event.isARepeat
                                    keyCode:event.keyCode];
  }
  NSEventModifierFlags shift = event.modifierFlags & (NSEventModifierFlagShift | NSEventModifierFlagCapsLock);
  NSString *plain = [event charactersByApplyingModifiers:shift];
  if (plain.length == 0) {
    return event;
  }
  NSEvent *rewritten =
      [NSEvent keyEventWithType:event.type
                             location:event.locationInWindow
                        modifierFlags:event.modifierFlags & ~(NSEventModifierFlagOption | GhostexLeftOption)
                            timestamp:event.timestamp
                         windowNumber:self.window.windowNumber
                              context:nil
                           characters:plain
          charactersIgnoringModifiers:plain
                            isARepeat:event.isARepeat
                              keyCode:event.keyCode];
  return rewritten ?: event;
}

/* Whether keys go to the viewed computer now, and not to a control or a menu of the window. */
- (BOOL)hasKeyboard {
  NSResponder *first = self.window.firstResponder;
  return self.window.isKeyWindow && !self.hidden && [first isKindOfClass:[NSView class]] &&
         [(NSView *)first isDescendantOf:self];
}

/*
 CDXC:RemoteScreen 2026-12-27 WHY:
 Every key belongs to the viewed computer while its screen has the keyboard, also Command+Q and Command+W: AppKit offers those to the window's view and the app's menus first, which quit Ghostex. The monitor hands them straight to the page. Command+V stays with AppKit as well, since only its Paste gives the page this computer's clipboard for a copy that is not shared by itself (a password).
*/
- (NSEvent *)takeKey:(NSEvent *)event {
  if (event.window != self.window || ![self hasKeyboard]) {
    return event;
  }
  [self giveKey:event];
  return nil;
}

- (void)giveKey:(NSEvent *)event {
  if (event.type == NSEventTypeKeyUp) {
    // AppKit sends no key up while Command is held.
    [self keyUp:[self forPage:event]];
    return;
  }
  [self keyDown:[self forPage:event]];
  NSEventModifierFlags held = event.modifierFlags & (NSEventModifierFlagCommand | NSEventModifierFlagControl | NSEventModifierFlagOption);
  if (held == NSEventModifierFlagCommand && !event.isARepeat &&
      [event.charactersIgnoringModifiers.lowercaseString isEqualToString:@"v"]) {
    [NSApp sendAction:@selector(paste:) to:self from:self];
  }
}

/*
 CDXC:RemoteScreen 2026-12-27 DECISION:
 Asked when the system's own keys should go over, the user picked "fullscreen": Command+Tab, Command+Space and Mission Control's keys reach the viewed computer only while the viewer is in full screen. In a window they stay with this Mac, and the Keys menu sends them.
 macOS hands them out only to an event tap, which needs the Accessibility permission. It is asked for once, the first time a screen goes full screen; without it these keys stay here. The mouse at the top edge is the way out of full screen.
*/
- (void)enteredFullScreen:(NSNotification *)notification {
  if (self.systemKeys != NULL) {
    return;
  }
  NSUserDefaults *defaults = NSUserDefaults.standardUserDefaults;
  BOOL ask = ![defaults boolForKey:GhostexAskedForSystemKeys];
  NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt : @(ask)};
  if (!AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options)) {
    [defaults setBool:YES forKey:GhostexAskedForSystemKeys];
    return;
  }
  CGEventMask keys = CGEventMaskBit(kCGEventKeyDown) | CGEventMaskBit(kCGEventKeyUp);
  self.systemKeys = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionDefault,
                                     keys, GhostexRemoteScreenSystemKey, (__bridge void *)self);
  if (self.systemKeys == NULL) {
    return;
  }
  self.systemKeysSource = CFMachPortCreateRunLoopSource(NULL, self.systemKeys, 0);
  CFRunLoopAddSource(CFRunLoopGetMain(), self.systemKeysSource, kCFRunLoopCommonModes);
}

- (void)leftFullScreen:(NSNotification *)notification {
  if (self.systemKeys == NULL) {
    return;
  }
  CGEventTapEnable(self.systemKeys, false);
  CFRunLoopRemoveSource(CFRunLoopGetMain(), self.systemKeysSource, kCFRunLoopCommonModes);
  CFMachPortInvalidate(self.systemKeys);
  CFRelease(self.systemKeysSource);
  CFRelease(self.systemKeys);
  self.systemKeysSource = NULL;
  self.systemKeys = NULL;
}

/* Only combinations can be the system's: letters go their normal way, through the input method. */
- (BOOL)takeSystemKey:(CGEventRef)event {
  CGEventFlags held = CGEventGetFlags(event) & (kCGEventFlagMaskCommand | kCGEventFlagMaskControl);
  if (held == 0 || !NSApp.isActive || ![self hasKeyboard]) {
    return NO;
  }
  NSEvent *key = [NSEvent eventWithCGEvent:event];
  if (key == nil) {
    return NO;
  }
  [self giveKey:key];
  return YES;
}

- (void)windowBecameKey:(NSNotification *)notification {
  [self.window makeFirstResponder:self];
}

@end

/* `heard` gets each message the page posts to `webkit.messageHandlers.voxlHost`, on the main thread, until destroy. */
void *GhostexGpuiRemoteScreenWebViewCreate(void *parentView, const char *url,
                                           GhostexRemoteScreenHeard heard, void *context) {
  NSView *parent = (__bridge NSView *)parentView;
  if (parent == nil || url == NULL) {
    return NULL;
  }
  NSString *address = [NSString stringWithUTF8String:url];
  NSURL *pageURL = address == nil ? nil : [NSURL URLWithString:address];
  if (pageURL == nil) {
    return NULL;
  }
  WKWebViewConfiguration *configuration = [[WKWebViewConfiguration alloc] init];
  configuration.mediaTypesRequiringUserActionForPlayback = WKAudiovisualMediaTypeNone;
  GhostexRemoteScreenListener *listener = [[GhostexRemoteScreenListener alloc] init];
  listener.heard = heard;
  listener.context = context;
  [configuration.userContentController addScriptMessageHandler:listener
                                                          name:GhostexRemoteScreenChannel];
  GhostexRemoteScreenWebView *webView =
      [[GhostexRemoteScreenWebView alloc] initWithFrame:NSZeroRect configuration:configuration];
  webView.allowedPrefix = address;
  webView.listener = listener;
  webView.navigationDelegate = webView;
  webView.UIDelegate = webView;
  webView.autoresizingMask = NSViewNotSizable;
  webView.allowsBackForwardNavigationGestures = NO;
  webView.allowsMagnification = NO;
  [webView setValue:@NO forKey:@"drawsBackground"];
  webView.hidden = YES;
  __weak GhostexRemoteScreenWebView *weakView = webView;
  webView.keyMonitor =
      [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskKeyDown | NSEventMaskKeyUp
                                            handler:^NSEvent *(NSEvent *event) {
                                              GhostexRemoteScreenWebView *view = weakView;
                                              return view == nil ? event : [view takeKey:event];
                                            }];
  [webView loadRequest:[NSURLRequest requestWithURL:pageURL]];
  [parent addSubview:webView positioned:NSWindowAbove relativeTo:nil];
  if (parent.window != nil) {
    [[NSNotificationCenter defaultCenter] addObserver:webView
                                             selector:@selector(windowBecameKey:)
                                                 name:NSWindowDidBecomeKeyNotification
                                               object:parent.window];
    [[NSNotificationCenter defaultCenter] addObserver:webView
                                             selector:@selector(enteredFullScreen:)
                                                 name:NSWindowDidEnterFullScreenNotification
                                               object:parent.window];
    [[NSNotificationCenter defaultCenter] addObserver:webView
                                             selector:@selector(leftFullScreen:)
                                                 name:NSWindowWillExitFullScreenNotification
                                               object:parent.window];
    [parent.window makeFirstResponder:webView];
  }
  return (__bridge_retained void *)webView;
}

void GhostexGpuiRemoteScreenWebViewSetFrame(void *handle, double x, double y, double width,
                                            double height) {
  GhostexRemoteScreenWebView *webView = (__bridge GhostexRemoteScreenWebView *)handle;
  if (webView == nil) {
    return;
  }
  NSView *parent = webView.superview;
  CGFloat nativeY = y;
  if (parent != nil && !parent.isFlipped) {
    nativeY = NSHeight(parent.bounds) - y - height;
  }
  webView.frame = NSMakeRect(x, nativeY, MAX(0.0, width), MAX(0.0, height));
  if (webView.hidden && !webView.coveredByApp) {
    webView.hidden = NO;
    [webView.window makeFirstResponder:webView];
  }
}

void GhostexGpuiRemoteScreenWebViewEvaluate(void *handle, const char *script) {
  GhostexRemoteScreenWebView *webView = (__bridge GhostexRemoteScreenWebView *)handle;
  NSString *source = script == NULL ? nil : [NSString stringWithUTF8String:script];
  if (webView != nil && source != nil) {
    [webView evaluateJavaScript:source completionHandler:nil];
  }
}

void GhostexGpuiRemoteScreenWebViewFocus(void *handle) {
  GhostexRemoteScreenWebView *webView = (__bridge GhostexRemoteScreenWebView *)handle;
  [webView.window makeFirstResponder:webView];
}

/* `done` runs once, on the main thread, unless the web view goes away first. */
void GhostexGpuiRemoteScreenWebViewTakePicture(void *handle, GhostexRemoteScreenPicture done,
                                               void *context) {
  GhostexRemoteScreenWebView *webView = (__bridge GhostexRemoteScreenWebView *)handle;
  if (done == NULL) {
    return;
  }
  if (webView == nil || webView.hidden) {
    done(context, NULL, 0, 0, 0);
    return;
  }
  WKSnapshotConfiguration *configuration = [[WKSnapshotConfiguration alloc] init];
  [webView takeSnapshotWithConfiguration:configuration
                       completionHandler:^(NSImage *image, NSError *error) {
                         (void)error;
                         CGImageRef picture =
                             image == nil ? NULL
                                          : [image CGImageForProposedRect:NULL
                                                                  context:nil
                                                                    hints:nil];
                         if (picture == NULL) {
                           done(context, NULL, 0, 0, 0);
                           return;
                         }
                         size_t width = CGImageGetWidth(picture);
                         size_t height = CGImageGetHeight(picture);
                         size_t bytesPerRow = width * 4;
                         NSMutableData *pixels = [NSMutableData dataWithLength:bytesPerRow * height];
                         CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
                         CGContextRef bitmap = CGBitmapContextCreate(
                             pixels.mutableBytes, width, height, 8, bytesPerRow, space,
                             (CGBitmapInfo)kCGImageAlphaPremultipliedFirst |
                                 kCGBitmapByteOrder32Little);
                         CGColorSpaceRelease(space);
                         if (bitmap == NULL) {
                           done(context, NULL, 0, 0, 0);
                           return;
                         }
                         CGContextDrawImage(bitmap, CGRectMake(0, 0, width, height), picture);
                         CGContextRelease(bitmap);
                         done(context, pixels.bytes, width, height, bytesPerRow);
                       }];
}

void GhostexGpuiRemoteScreenWebViewSetCovered(void *handle, bool covered) {
  GhostexRemoteScreenWebView *webView = (__bridge GhostexRemoteScreenWebView *)handle;
  if (webView == nil) {
    return;
  }
  webView.coveredByApp = covered;
  if (covered) {
    webView.hidden = YES;
  } else if (!NSIsEmptyRect(webView.frame)) {
    webView.hidden = NO;
  }
}

void GhostexGpuiRemoteScreenWebViewSetPlainLeftOption(void *handle, bool plain) {
  GhostexRemoteScreenWebView *webView = (__bridge GhostexRemoteScreenWebView *)handle;
  webView.plainLeftOption = plain;
}

void GhostexGpuiRemoteScreenWebViewDestroy(void *handle) {
  GhostexRemoteScreenWebView *webView = (__bridge_transfer GhostexRemoteScreenWebView *)handle;
  if (webView == nil) {
    return;
  }
  [NSEvent removeMonitor:webView.keyMonitor];
  webView.keyMonitor = nil;
  [webView leftFullScreen:nil];
  [[NSNotificationCenter defaultCenter] removeObserver:webView];
  webView.listener.heard = NULL;
  [webView.configuration.userContentController
      removeScriptMessageHandlerForName:GhostexRemoteScreenChannel];
  NSWindow *window = webView.window;
  NSResponder *firstResponder = window.firstResponder;
  if ([firstResponder isKindOfClass:[NSView class]] &&
      [(NSView *)firstResponder isDescendantOf:webView]) {
    [window makeFirstResponder:webView.superview];
  }
  [webView stopLoading];
  webView.navigationDelegate = nil;
  webView.UIDelegate = nil;
  [webView removeFromSuperview];
}
