#import <AppKit/AppKit.h>
#import <objc/runtime.h>

// How far to the front Hey Ghostex's windows are (app/hey_ghostex/floating.rs).
//
// CDXC:HeyGhostex 2026-12-28 WHY:
// macOS puts the window that was clicked last over every other one on its level. The pill was on the
// level of Ghostex's pinned windows, and the card on that of the pictures it lies on, which show
// Ghostex's own window: a click there covered the card. So each kind has a level to itself, and no
// click or switch of apps can change their order. macOS asks for permissions on the modal panel
// level. The pill is right under that. The pictures and the card have to cover the menu bar and the
// Dock, which are above it, so those two go under a question while it shows.

typedef NS_ENUM(int32_t, GhostexHeyGhostexPiece) {
  GhostexHeyGhostexPiecePill = 0,
  GhostexHeyGhostexPiecePicture = 1,
  GhostexHeyGhostexPieceCard = 2,
};

static char GhostexHeyGhostexPieceKey;
static NSHashTable<NSWindow *> *GhostexHeyGhostexCovering;
static NSTimer *GhostexHeyGhostexLook;

static NSWindowLevel GhostexHeyGhostexLevel(GhostexHeyGhostexPiece piece, BOOL asked) {
  NSWindowLevel under = NSModalPanelWindowLevel - 1;
  switch (piece) {
  case GhostexHeyGhostexPiecePicture:
    return asked ? under - 1 : NSScreenSaverWindowLevel;
  case GhostexHeyGhostexPieceCard:
    return asked ? under : NSScreenSaverWindowLevel + 1;
  default:
    return under;
  }
}

/// Whether macOS asks the user something now: for a permission, a password or a fingerprint.
static BOOL GhostexHeyGhostexSystemAsks(void) {
  static NSSet<NSString *> *asking;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    asking = [NSSet setWithObjects:@"com.apple.UserNotificationCenter", @"com.apple.SecurityAgent",
                                   @"com.apple.LocalAuthentication.UIAgent",
                                   @"com.apple.coreservices.uiagent",
                                   @"com.apple.accessibility.universalAccessAuthWarn", nil];
  });
  NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(
      kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
  for (NSDictionary *info in windows) {
    if ([info[(__bridge NSString *)kCGWindowLayer] integerValue] < NSModalPanelWindowLevel) {
      continue;
    }
    pid_t pid = [info[(__bridge NSString *)kCGWindowOwnerPID] intValue];
    NSString *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleIdentifier;
    if (app && [asking containsObject:app]) {
      return YES;
    }
  }
  return NO;
}

static void GhostexHeyGhostexSettle(void) {
  BOOL asked = GhostexHeyGhostexSystemAsks();
  BOOL open = NO;
  for (NSWindow *window in GhostexHeyGhostexCovering.allObjects) {
    open = open || window.isVisible;
    NSNumber *piece = objc_getAssociatedObject(window, &GhostexHeyGhostexPieceKey);
    NSWindowLevel level = GhostexHeyGhostexLevel(piece.intValue, asked);
    if (window.level != level) {
      window.level = level;
    }
  }
  if (!open) {
    [GhostexHeyGhostexLook invalidate];
    GhostexHeyGhostexLook = nil;
  } else if (GhostexHeyGhostexLook == nil) {
    // macOS tells nobody that it asks, so this looks for as long as they cover the screen.
    GhostexHeyGhostexLook = [NSTimer timerWithTimeInterval:0.25
                                                   repeats:YES
                                                     block:^(NSTimer *timer) {
                                                       GhostexHeyGhostexSettle();
                                                     }];
    [NSRunLoop.mainRunLoop addTimer:GhostexHeyGhostexLook forMode:NSRunLoopCommonModes];
  }
}

/// Puts a prepared floating window on the level of its kind.
void GhostexGpuiHeyGhostexSetPiece(void *native_view, int32_t piece) {
  NSWindow *window = ((__bridge NSView *)native_view).window;
  if (window == nil) {
    return;
  }
  // They belong to the app the user is in, so hiding Ghostex leaves them there.
  window.canHide = NO;
  window.level = GhostexHeyGhostexLevel(piece, NO);
  if (piece == GhostexHeyGhostexPiecePill) {
    return;
  }
  objc_setAssociatedObject(window, &GhostexHeyGhostexPieceKey, @(piece),
                           OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  if (GhostexHeyGhostexCovering == nil) {
    GhostexHeyGhostexCovering = [NSHashTable weakObjectsHashTable];
  }
  [GhostexHeyGhostexCovering addObject:window];
  GhostexHeyGhostexSettle();
}
