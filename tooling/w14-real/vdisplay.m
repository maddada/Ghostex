// A headless virtual display (private CGVirtualDisplay) that lives until SIGTERM/SIGINT: the
// display vanishes with this process, so it is fully reversible. Test windows go on it instead of
// the user's screen. Adapted from SpaceO's probes/vdisplay.m.
//
//   vdisplay [width] [height] [hertz]     points, always HiDPI (2x)
//   vdisplay --bounds                     prints the running one's bounds, or fails
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <objc/runtime.h>
#import <signal.h>

@interface CGVirtualDisplayDescriptor : NSObject
@property(nonatomic, assign) unsigned int vendorID, productID, serialNum;
@property(nonatomic, strong) NSString *name;
@property(nonatomic, assign) CGSize sizeInMillimeters;
@property(nonatomic, assign) unsigned int maxPixelsWide, maxPixelsHigh;
@property(nonatomic, assign) CGPoint redPrimary, greenPrimary, bluePrimary, whitePoint;
@property(nonatomic, strong) dispatch_queue_t queue;
@property(nonatomic, copy) void (^terminationHandler)(id a, id b);
@end

@interface CGVirtualDisplayMode : NSObject
- (instancetype)initWithWidth:(unsigned int)w height:(unsigned int)h refreshRate:(double)r;
@end

@interface CGVirtualDisplaySettings : NSObject
@property(nonatomic, strong) NSArray *modes;
@property(nonatomic, assign) unsigned int hiDPI;
@end

@interface CGVirtualDisplay : NSObject
- (instancetype)initWithDescriptor:(CGVirtualDisplayDescriptor *)d;
- (BOOL)applySettings:(CGVirtualDisplaySettings *)s;
@property(nonatomic, readonly) CGDirectDisplayID displayID;
@end

// Its own identity, so macOS remembers its place apart from any other virtual display.
static const unsigned kVendor = 0x1514, kProduct = 0x0128, kSerial = 0x15A2;
static CGVirtualDisplay *g_display = nil;

static CGDirectDisplayID FindOurs(void) {
  CGDirectDisplayID displays[32];
  uint32_t count = 0;
  CGGetActiveDisplayList(32, displays, &count);
  for (uint32_t i = 0; i < count; i++) {
    if (CGDisplayVendorNumber(displays[i]) == kVendor && CGDisplayModelNumber(displays[i]) == kProduct) return displays[i];
  }
  return kCGNullDirectDisplay;
}

static void PrintBounds(CGDirectDisplayID display) {
  CGRect b = CGDisplayBounds(display);
  CGDisplayModeRef mode = CGDisplayCopyDisplayMode(display);
  printf("%.0f %.0f %.0f %.0f\n", b.origin.x, b.origin.y, b.size.width, b.size.height);
  fprintf(stderr, "display %u, %zux%zu pixels, %.0f Hz\n", display, CGDisplayModeGetPixelWidth(mode),
          CGDisplayModeGetPixelHeight(mode), CGDisplayModeGetRefreshRate(mode));
  CGDisplayModeRelease(mode);
}

// Right of everything else and below it, touching at one corner only: the user's pointer must not slide onto it.
// The main display keeps its place.
static void PlaceBesideOthers(CGDirectDisplayID ours) {
  CGDirectDisplayID displays[32];
  uint32_t count = 0;
  CGGetActiveDisplayList(32, displays, &count);
  CGFloat right = 0, low = CGRectGetMaxY(CGDisplayBounds(CGMainDisplayID())) - 1;
  for (uint32_t i = 0; i < count; i++) {
    if (displays[i] != ours) right = MAX(right, CGRectGetMaxX(CGDisplayBounds(displays[i])));
  }
  if (CGDisplayBounds(ours).origin.x == right && CGDisplayBounds(ours).origin.y == low) return;
  CGDisplayConfigRef config;
  if (CGBeginDisplayConfiguration(&config) != kCGErrorSuccess) return;
  CGConfigureDisplayOrigin(config, ours, (int32_t)right, (int32_t)low);
  CGCompleteDisplayConfiguration(config, kCGConfigureForAppOnly);
}

int main(int argc, char **argv) {
  @autoreleasepool {
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc > 1 && strcmp(argv[1], "--bounds") == 0) {
      CGDirectDisplayID display = FindOurs();
      if (display == kCGNullDirectDisplay) return 1;
      PrintBounds(display);
      return 0;
    }
    unsigned width = argc > 1 ? atoi(argv[1]) : 1728;
    unsigned height = argc > 2 ? atoi(argv[2]) : 1080;
    double hertz = argc > 3 ? atof(argv[3]) : 120;
    CGDirectDisplayID main = CGMainDisplayID();

    CGVirtualDisplayDescriptor *descriptor = [[objc_getClass("CGVirtualDisplayDescriptor") alloc] init];
    descriptor.name = @"Mac14 Build Test Display";
    descriptor.vendorID = kVendor;
    descriptor.productID = kProduct;
    descriptor.serialNum = kSerial + width;
    descriptor.maxPixelsWide = width * 2;
    descriptor.maxPixelsHigh = height * 2;
    descriptor.sizeInMillimeters = CGSizeMake(width / 4.6, height / 4.6);
    descriptor.redPrimary = CGPointMake(0.6800, 0.3200);
    descriptor.greenPrimary = CGPointMake(0.2650, 0.6900);
    descriptor.bluePrimary = CGPointMake(0.1500, 0.0600);
    descriptor.whitePoint = CGPointMake(0.3127, 0.3290);
    descriptor.queue = dispatch_get_main_queue();
    descriptor.terminationHandler = ^(id a, id b) { exit(0); };
    g_display = [[objc_getClass("CGVirtualDisplay") alloc] initWithDescriptor:descriptor];
    if (!g_display) {
      fprintf(stderr, "could not make a virtual display\n");
      return 1;
    }
    CGVirtualDisplaySettings *settings = [[objc_getClass("CGVirtualDisplaySettings") alloc] init];
    settings.modes = @[ [[objc_getClass("CGVirtualDisplayMode") alloc] initWithWidth:width height:height refreshRate:hertz] ];
    settings.hiDPI = 1;
    if (![g_display applySettings:settings]) {
      fprintf(stderr, "the virtual display refused %ux%u at %.0f Hz\n", width, height, hertz);
      return 1;
    }
    for (int i = 0; i < 100 && FindOurs() == kCGNullDirectDisplay; i++) usleep(50 * 1000);
    if (FindOurs() == kCGNullDirectDisplay) {
      fprintf(stderr, "the virtual display never came online\n");
      return 1;
    }
    PlaceBesideOthers(g_display.displayID);
    if (CGMainDisplayID() != main) {
      fprintf(stderr, "the virtual display became the main one; stopping\n");
      return 1;
    }
    printf("READY\n");
    dispatch_source_t sources[2];
    int signals[2] = {SIGTERM, SIGINT};
    for (int i = 0; i < 2; i++) {
      signal(signals[i], SIG_IGN);
      sources[i] = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, signals[i], 0, dispatch_get_main_queue());
      dispatch_source_set_event_handler(sources[i], ^{
        g_display = nil;
        exit(0);
      });
      dispatch_resume(sources[i]);
    }
    [[NSRunLoop currentRunLoop] run];
  }
  return 0;
}
