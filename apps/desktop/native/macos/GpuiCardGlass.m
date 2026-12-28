#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/runtime.h>

static char GhostexCardGlassKey;

// One opaque pixel of a grey. The blur view's own upkeep clears the background colour of every
// layer in it (remove_layer_background in the GPUI macOS window), but not what a layer contains.
static CGImageRef GhostexShadePixel(double shade) CF_RETURNS_RETAINED {
  CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
  CGContextRef context =
      CGBitmapContextCreate(NULL, 1, 1, 8, 0, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
  CGColorSpaceRelease(space);
  if (context == NULL) {
    return NULL;
  }
  CGContextSetRGBFillColor(context, shade, shade, shade, 1.0);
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
void GhostexGpuiHoldBackCardGlass(void *nativeView, bool on, bool light, double shade) {
  @autoreleasepool {
    NSWindow *window = ((__bridge NSView *)nativeView).window;
    if (window == nil) {
      return;
    }
    CALayer *hold = objc_getAssociatedObject(window, &GhostexCardGlassKey);
    NSView *blur = nil;
    for (NSView *view in window.contentView.subviews) {
      if ([view isKindOfClass:NSVisualEffectView.class]) {
        blur = view;
        break;
      }
    }
    if (!on || blur.layer == nil) {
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
      objc_setAssociatedObject(window, &GhostexCardGlassKey, hold, OBJC_ASSOCIATION_RETAIN);
    }
    if (hold.superlayer != blur.layer) {
      hold.frame = blur.layer.bounds;
      [blur.layer addSublayer:hold];
    }
    NSString *filter = light ? @"lightenBlendMode" : @"darkenBlendMode";
    if (![hold.compositingFilter isEqual:filter]) {
      hold.compositingFilter = filter;
      CGImageRef pixel = GhostexShadePixel(shade);
      hold.contents = (__bridge id)pixel;
      CGImageRelease(pixel);
    }
    [CATransaction commit];
  }
}
