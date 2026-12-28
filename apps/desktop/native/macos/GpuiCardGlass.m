#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/runtime.h>

static char GhostexCardGlassKey;
static char GhostexCardGlassKeeperKey;

// One opaque pixel of a colour. The blur view's own upkeep clears the background colour of every
// layer in it (remove_layer_background in the GPUI macOS window), but not what a layer contains.
static CGImageRef GhostexShadePixel(double red, double green, double blue) CF_RETURNS_RETAINED {
  CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
  CGContextRef context =
      CGBitmapContextCreate(NULL, 1, 1, 8, 0, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
  CGColorSpaceRelease(space);
  if (context == NULL) {
    return NULL;
  }
  CGContextSetRGBFillColor(context, red, green, blue, 1.0);
  CGContextFillRect(context, CGRectMake(0, 0, 1, 1));
  CGImageRef pixel = CGBitmapContextCreateImage(context);
  CGContextRelease(context);
  return pixel;
}

// CDXC:AppModal 2026-12-26 WHY:
// The system blurs behind a card's window (GPUI's BlurredView) and the card's colour covers two
// thirds of that, so over a white page a dark card turned mid-grey. This layer lies on the blur: in
// dark mode it lets nothing brighter than `shade` through, in light mode nothing darker, and leaves
// the rest of the blur exactly as it was (helpers/frozen_glass.rs has the shades, and does the same
// to its picture on Linux and Windows).
//
// CDXC:Theming 2026-12-28 WHY:
// The same layer keeps every frosted window dark in a picture of the window (Cmd+Shift+4 and Space,
// ScreenCaptureKit for chosen windows). Such a picture has nothing behind the glass, so macOS lays a
// flat light grey (about 77%) where the blur would be. Apple's own material covers that with dark
// layers, which GPUI's BlurredView strips to leave only the blur, so our menus came out light grey
// while other apps' stayed dark. It is a layer of the blur view, not a view over it, so it takes the
// view's round corners and its region mask (a tooltip's window is wider than its bubble).
//
// CDXC:Theming 2026-12-28 WHY:
// Over an art theme a menu's window shows the theme's blurred artwork on this layer instead of the
// system's blur (helpers/window_glass.rs, `glass_behind_menu`, has the user's decision). The layer
// is opaque then, so the menu looks the same on the screen and in any picture. The artwork lies
// where the window the menu belongs to paints it (the first window up the chain of parents), and
// follows both windows. A window without a parent floats over other apps (Capture's button, Hey
// Ghostex's pill), where the artwork would line up with nothing: it keeps the held back blur.
static CGImageRef GhostexMenuArtwork = NULL;
static CGImageRef GhostexMenuArtworkBase = NULL;
static uint64_t GhostexMenuArtworkKey = 0;

@interface GhostexGlassKeeper : NSObject
@property(nonatomic, weak) NSWindow *window;
@property(nonatomic) BOOL artwork;
@property(nonatomic) BOOL light;
@property(nonatomic) double shade;
- (void)lay;
@end

@implementation GhostexGlassKeeper

- (instancetype)initWithWindow:(NSWindow *)window {
  self = [super init];
  if (self) {
    _window = window;
    for (NSNotificationName name in @[ NSWindowDidMoveNotification, NSWindowDidResizeNotification ]) {
      [NSNotificationCenter.defaultCenter addObserver:self
                                             selector:@selector(windowChanged:)
                                                 name:name
                                               object:nil];
    }
  }
  return self;
}

- (void)dealloc {
  [NSNotificationCenter.defaultCenter removeObserver:self];
}

- (NSWindow *)owner {
  NSWindow *owner = self.window.parentWindow;
  while (owner.parentWindow != nil) {
    owner = owner.parentWindow;
  }
  return owner;
}

- (void)windowChanged:(NSNotification *)note {
  if (self.artwork && (note.object == self.window || note.object == self.owner)) {
    [self lay];
  }
}

- (void)lay {
  NSWindow *window = self.window;
  CALayer *hold = objc_getAssociatedObject(window, &GhostexCardGlassKey);
  NSView *blur = nil;
  for (NSView *view in window.contentView.subviews) {
    if ([view isKindOfClass:NSVisualEffectView.class]) {
      blur = view;
      break;
    }
  }
  if (blur.layer == nil) {
    [hold removeFromSuperlayer];
    objc_setAssociatedObject(window, &GhostexCardGlassKey, nil, OBJC_ASSOCIATION_RETAIN);
    return;
  }
  [CATransaction begin];
  [CATransaction setDisableActions:YES];
  if (hold == nil) {
    hold = [CALayer layer];
    hold.autoresizingMask = kCALayerWidthSizable | kCALayerHeightSizable;
    hold.zPosition = 1;
    hold.masksToBounds = YES;
    objc_setAssociatedObject(window, &GhostexCardGlassKey, hold, OBJC_ASSOCIATION_RETAIN);
  }
  if (hold.superlayer != blur.layer) {
    [blur.layer addSublayer:hold];
  }
  hold.frame = blur.layer.bounds;
  NSWindow *owner = self.artwork ? self.owner : nil;
  if (owner != nil && GhostexMenuArtwork != NULL) {
    CALayer *picture = hold.sublayers.firstObject;
    if (picture == nil) {
      picture = [CALayer layer];
      [hold addSublayer:picture];
    }
    hold.compositingFilter = nil;
    hold.contents = (__bridge id)GhostexMenuArtworkBase;
    picture.contents = (__bridge id)GhostexMenuArtwork;
    // The artwork covers its window whole and is cropped to it (`ObjectFit::Cover`).
    NSRect screen = [owner convertRectToScreen:[owner.contentView convertRect:owner.contentView.bounds
                                                                       toView:nil]];
    NSRect here = [blur convertRectToLayer:[blur convertRect:[window convertRectFromScreen:screen]
                                                    fromView:nil]];
    CGFloat width = CGImageGetWidth(GhostexMenuArtwork);
    CGFloat height = CGImageGetHeight(GhostexMenuArtwork);
    CGFloat scale = MAX(here.size.width / width, here.size.height / height);
    CGSize size = CGSizeMake(width * scale, height * scale);
    picture.frame = CGRectMake(NSMidX(here) - size.width / 2, NSMidY(here) - size.height / 2,
                               size.width, size.height);
  } else {
    [hold.sublayers.firstObject removeFromSuperlayer];
    hold.compositingFilter = self.light ? @"lightenBlendMode" : @"darkenBlendMode";
    CGImageRef pixel = GhostexShadePixel(self.shade, self.shade, self.shade);
    hold.contents = (__bridge id)pixel;
    CGImageRelease(pixel);
  }
  [CATransaction commit];
}

@end

// Whether the artwork `key` stands for is the one the menus have.
bool GhostexGpuiHasMenuArtwork(uint64_t key) {
  return GhostexMenuArtwork != NULL && GhostexMenuArtworkKey == key;
}

// The artwork the menus show from now on: `bgra` pixels under `layers` colours (r, g, b, a each,
// bottom first), baked into one picture that every menu shares. The last colour, opaque, stands in
// where a menu hangs over its window's edge.
void GhostexGpuiSetMenuArtwork(uint64_t key, const uint8_t *bgra, size_t width, size_t height,
                               const double *layers, size_t count) {
  @autoreleasepool {
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef context = CGBitmapContextCreate(
        NULL, width, height, 8, width * 4, space,
        (CGBitmapInfo)kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little);
    CGColorSpaceRelease(space);
    if (context == NULL || count == 0) {
      CGContextRelease(context);
      return;
    }
    memcpy(CGBitmapContextGetData(context), bgra, width * height * 4);
    for (size_t i = 0; i < count; i++) {
      const double *color = layers + i * 4;
      CGContextSetRGBFillColor(context, color[0], color[1], color[2], color[3]);
      CGContextFillRect(context, CGRectMake(0, 0, width, height));
    }
    CGImageRelease(GhostexMenuArtwork);
    CGImageRelease(GhostexMenuArtworkBase);
    GhostexMenuArtwork = CGBitmapContextCreateImage(context);
    const double *last = layers + (count - 1) * 4;
    GhostexMenuArtworkBase = GhostexShadePixel(last[0], last[1], last[2]);
    GhostexMenuArtworkKey = key;
    CGContextRelease(context);
  }
}

void GhostexGpuiHoldBackCardGlass(void *nativeView, bool on, bool artwork, bool light, double shade) {
  @autoreleasepool {
    NSWindow *window = ((__bridge NSView *)nativeView).window;
    if (window == nil) {
      return;
    }
    GhostexGlassKeeper *keeper = objc_getAssociatedObject(window, &GhostexCardGlassKeeperKey);
    if (!on) {
      CALayer *hold = objc_getAssociatedObject(window, &GhostexCardGlassKey);
      [hold removeFromSuperlayer];
      objc_setAssociatedObject(window, &GhostexCardGlassKey, nil, OBJC_ASSOCIATION_RETAIN);
      objc_setAssociatedObject(window, &GhostexCardGlassKeeperKey, nil, OBJC_ASSOCIATION_RETAIN);
      return;
    }
    if (keeper == nil) {
      keeper = [[GhostexGlassKeeper alloc] initWithWindow:window];
      objc_setAssociatedObject(window, &GhostexCardGlassKeeperKey, keeper, OBJC_ASSOCIATION_RETAIN);
    }
    keeper.artwork = artwork;
    keeper.light = light;
    keeper.shade = shade;
    [keeper lay];
    if (artwork && window.parentWindow == nil) {
      // A menu gets its glass while it opens, before it is made a child of its window.
      dispatch_async(dispatch_get_main_queue(), ^{
        if (keeper.window != nil && keeper.artwork) {
          [keeper lay];
        }
      });
    }
  }
}
