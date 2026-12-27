#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/runtime.h>

static char GhostexCardGlassKey;

// CDXC:AppModal 2026-12-26 WHY:
// The system blurs behind a card's window (GPUI's BlurredView) and the card's colour covers two
// thirds of that, so over a white page a dark card turned mid-grey. This view sits between the
// two: in dark mode it lets nothing brighter than `shade` through, in light mode nothing darker,
// and leaves the rest of the blur exactly as it was (helpers/frozen_glass.rs has the shades, and
// does the same to its picture on Linux and Windows).
void GhostexGpuiHoldBackCardGlass(void *nativeView, bool on, bool light, double shade) {
  @autoreleasepool {
    NSWindow *window = ((__bridge NSView *)nativeView).window;
    if (window == nil) {
      return;
    }
    NSView *hold = objc_getAssociatedObject(window, &GhostexCardGlassKey);
    NSView *blur = nil;
    for (NSView *view in window.contentView.subviews) {
      if ([view isKindOfClass:NSVisualEffectView.class]) {
        blur = view;
        break;
      }
    }
    if (!on || blur == nil) {
      [hold removeFromSuperview];
      objc_setAssociatedObject(window, &GhostexCardGlassKey, nil, OBJC_ASSOCIATION_RETAIN);
      return;
    }
    if (hold == nil) {
      hold = [[NSView alloc] initWithFrame:blur.frame];
      hold.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
      hold.wantsLayer = YES;
      objc_setAssociatedObject(window, &GhostexCardGlassKey, hold, OBJC_ASSOCIATION_RETAIN);
    }
    if (hold.superview != blur.superview) {
      [window.contentView addSubview:hold positioned:NSWindowAbove relativeTo:blur];
    }
    NSString *filter = light ? @"lightenBlendMode" : @"darkenBlendMode";
    if (![hold.layer.compositingFilter isEqual:filter]) {
      hold.layer.compositingFilter = filter;
      hold.layer.backgroundColor =
          [NSColor colorWithSRGBRed:shade green:shade blue:shade alpha:1.0].CGColor;
    }
    if (hold.layer.cornerRadius != blur.layer.cornerRadius) {
      hold.layer.cornerRadius = blur.layer.cornerRadius;
    }
  }
}
