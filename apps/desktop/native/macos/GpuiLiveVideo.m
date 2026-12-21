#import <AppKit/AppKit.h>
#import <AVKit/AVKit.h>

// CDXC:SessionChat 2026-12-12 WHY: stock CEF cannot decode AVC/AAC. Keep the page,
// scroll and answers in CEF and give only the pressed video to AVKit. Its clipping
// parent is the intersection with the page viewport, never a second window.
@interface GXLiveVideo : NSView
@property(nonatomic, strong) AVPlayerView *movie;
@end
@implementation GXLiveVideo
- (BOOL)isFlipped { return YES; }
@end

void *GXLiveVideoCreate(void *parentView, const char *address, double seconds) {
  NSView *parent = (__bridge NSView *)parentView;
  NSURL *url = [NSURL URLWithString:[NSString stringWithUTF8String:address]];
  if (!parent || !url || ![@[@"https", @"http"] containsObject:url.scheme.lowercaseString]) return NULL;
  GXLiveVideo *clip = [[GXLiveVideo alloc] initWithFrame:NSZeroRect];
  clip.wantsLayer = YES;
  clip.layer.masksToBounds = YES;
  clip.hidden = YES;
  clip.movie = [[AVPlayerView alloc] initWithFrame:NSZeroRect];
  clip.movie.controlsStyle = AVPlayerViewControlsStyleInline;
  clip.movie.showsFullScreenToggleButton = YES;
  clip.movie.player = [AVPlayer playerWithURL:url];
  clip.movie.player.allowsExternalPlayback = NO;
  [clip addSubview:clip.movie];
  [parent addSubview:clip positioned:NSWindowAbove relativeTo:nil];
  if (seconds > 0) [clip.movie.player seekToTime:CMTimeMakeWithSeconds(seconds, 600)];
  [clip.movie.player play];
  return (__bridge_retained void *)clip;
}

// Returns the position for a later resume, or -1 for a decoder/network failure.
double GXLiveVideoFrame(void *ptr, double x, double y, double w, double h, double left,
                        double top, double right, double bottom) {
  GXLiveVideo *clip = (__bridge GXLiveVideo *)ptr;
  NSView *parent = clip.superview;
  if (!parent || clip.movie.player.status == AVPlayerStatusFailed ||
      clip.movie.player.currentItem.status == AVPlayerItemStatusFailed) return -1;
  NSRect viewport = NSMakeRect(left, top, MAX(0, right-left), MAX(0, bottom-top));
  NSRect part = NSIntersectionRect(viewport, NSMakeRect(x, y, w, h));
  clip.hidden = NSIsEmptyRect(part);
  if (!clip.hidden) {
    CGFloat py = parent.isFlipped ? part.origin.y : NSHeight(parent.bounds)-NSMaxY(part);
    clip.frame = NSMakeRect(part.origin.x, py, part.size.width, part.size.height);
    clip.movie.frame = NSMakeRect(x-part.origin.x, y-part.origin.y, w, h);
  }
  double time = CMTimeGetSeconds(clip.movie.player.currentTime);
  return isfinite(time) ? MAX(0, time) : 0;
}

void GXLiveVideoDestroy(void *ptr) {
  GXLiveVideo *clip = (__bridge_transfer GXLiveVideo *)ptr;
  [clip.movie.player pause];
  clip.movie.player = nil;
  [clip removeFromSuperview];
}
