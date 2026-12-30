#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#import <dispatch/dispatch.h>
#import <objc/message.h>
#import <objc/runtime.h>
#import <stdint.h>

/*
 Sparkle is resolved at runtime from the packaged app bundle instead of being a
 build-time link dependency so `cargo check`/`cargo build` succeed on machines
 without a Sparkle SDK. `build-macos-app.sh` stages Sparkle.framework into
 Contents/Frameworks; unpackaged cargo runs report "unavailable" (start
 result 0) and the app runs without an updater.

 The update UX contract mirrors the macOS host exactly
 (AppDelegate.swift + GhostexSparkleUserDriver.swift):
 - Keep Sparkle's standard release-notes / install / relaunch / error UI.
 - Suppress only the download and extraction status windows.
 - Publish download-active state and a normalized 0...1 progress ratio so the
   native titlebar can render the ring without archive sizes or byte counts.
 - Scheduled/probed availability surfaces as quiet titlebar chrome, never as
   an unprompted modal.
*/

extern void GhostexGpuiSparkleUpdateAvailableChanged(int32_t available);
extern void GhostexGpuiSparkleUpdateDownloadingChanged(int32_t downloading);
extern void GhostexGpuiSparkleUpdateDownloadProgressChanged(int32_t hasProgress,
                                                            double progress);
extern void GhostexGpuiSparkleUpdateVersionFound(const char *version);
/* The user's own check found an update: show Ghostex's window for it. */
extern void GhostexGpuiSparkleShowUpdateWindow(void);
extern void GhostexGpuiSparkleUnattendedUpdateEvent(int32_t kind,
                                                    const char *text);
/* go_back/keep.rs: keeps the running app so the user can go back to it. */
extern void GhostexGpuiKeepAppBeforeUpdate(void);

/*
 CDXC:RemoteMachines 2026-10-16 WHY:
 Another device can ask this computer to update (gxserver `/api/appUpdateInstall`,
 app_update_remote_control.rs). Nobody is in front of this screen, so while
 `gGhostexGpuiSparkleUnattended` is set the user driver gives Sparkle the
 answers the user would click (Install on the update-found alert and on Install
 and Relaunch) and skips the checking/release-notes windows; signature checks,
 download, extraction and the relaunch stay Sparkle's own. Every other session
 forwards to SPUStandardUserDriver unchanged.
*/
enum {
  GhostexGpuiSparkleUnattendedFound = 1,
  GhostexGpuiSparkleUnattendedNotFound = 2,
  GhostexGpuiSparkleUnattendedFailed = 3,
  GhostexGpuiSparkleUnattendedInstalling = 4,
  GhostexGpuiSparkleUnattendedEnded = 5,
  GhostexGpuiSparkleUnattendedReady = 6,
  GhostexGpuiSparkleUnattendedCleared = 7,
};
/* SPUUserUpdateChoiceInstall in Sparkle 2's SPUUserUpdateChoice. */
static const NSInteger GhostexGpuiSparkleChoiceInstall = 1;
/* SPUUserUpdateChoiceSkip: at ready to install it cancels the update, and later
 checks still offer that version. */
static const NSInteger GhostexGpuiSparkleChoiceSkip = 0;
/* SPUUserUpdateChoiceDismiss. */
static const NSInteger GhostexGpuiSparkleChoiceDismiss = 2;
static BOOL gGhostexGpuiSparkleUnattended = NO;
/*
 CDXC:Updates 2026-12-30 DECISION:
 User: the Update button shows the notice of What's New, on every system. So
 Ghostex's own window (update_available_modal.rs) takes the place of Sparkle's
 release-notes window. Download update there starts a check with the version it
 showed here, and only that version answers Sparkle's update-found question; the
 signature checks, the download, Install and Relaunch and every error stay
 Sparkle's own. Nil whenever nothing was chosen.
*/
static NSString *gGhostexGpuiSparkleChosenVersion = nil;
static BOOL gGhostexGpuiSparkleAutoHold = NO;
static void (^gGhostexGpuiSparkleHeldReply)(NSInteger) = nil;
/* What Sparkle's own "ready to install" window will answer with, while it is open. */
static void (^gGhostexGpuiSparkleWindowReply)(NSInteger) = nil;
static BOOL gGhostexGpuiSparkleUnattendedSupported = NO;
static BOOL gGhostexGpuiDowngradeInProgress = NO;
static Class gGhostexGpuiSparkleStandardDriverClass = Nil;

@interface NSObject (GhostexGpuiSparkleDynamicMessaging)
- (id)initWithHostBundle:(NSBundle *)hostBundle delegate:(id)delegate;
- (id)initWithHostBundle:(NSBundle *)hostBundle
       applicationBundle:(NSBundle *)applicationBundle
              userDriver:(id)userDriver
                delegate:(id)delegate;
- (BOOL)startUpdater:(NSError **)error;
- (void)checkForUpdates;
- (void)checkForUpdateInformation;
- (BOOL)sessionInProgress;
@end

static IMP GhostexGpuiSparkleSuperIMP(SEL selector) {
  if (gGhostexGpuiSparkleStandardDriverClass == Nil) {
    return NULL;
  }
  return class_getMethodImplementation(gGhostexGpuiSparkleStandardDriverClass,
                                       selector);
}

static NSString *GhostexGpuiSparkleItemVersion(id item) {
  @try {
    id version = [item valueForKey:@"displayVersionString"];
    if ([version isKindOfClass:[NSString class]]) {
      return version;
    }
  } @catch (NSException *exception) {
  }
  return nil;
}

/*
 Whether Ghostex's own window can ask about this update: not for one that Sparkle
 has already unpacked, whose Install restarts at once, nor for one it can only
 link to.
*/
static BOOL GhostexGpuiSparkleOwnWindowFits(id item, id state) {
  @try {
    return [[state valueForKey:@"stage"] integerValue] < 2 &&
           ![[item valueForKey:@"informationOnlyUpdate"] boolValue];
  } @catch (NSException *exception) {
    return NO;
  }
}

static void GhostexGpuiSparkleEmitUnattended(int32_t kind, NSString *text) {
  GhostexGpuiSparkleUnattendedUpdateEvent(kind, text.UTF8String);
}

static id gGhostexGpuiSparkleUpdater = nil;
static id gGhostexGpuiSparkleUserDriver = nil;
static id gGhostexGpuiSparkleDelegate = nil;
static int32_t gGhostexGpuiSparkleStartResult = 0;
static BOOL gGhostexGpuiSparkleStartAttempted = NO;

static uint64_t gGhostexGpuiSparkleDownloadExpectedLength = 0;
static uint64_t gGhostexGpuiSparkleDownloadReceivedLength = 0;

static void GhostexGpuiSparkleRunOnMain(dispatch_block_t block) {
  if ([NSThread isMainThread]) {
    block();
  } else {
    dispatch_sync(dispatch_get_main_queue(), block);
  }
}

static void GhostexGpuiSparkleResetDownloadProgress(void) {
  gGhostexGpuiSparkleDownloadExpectedLength = 0;
  gGhostexGpuiSparkleDownloadReceivedLength = 0;
}

static void GhostexGpuiSparkleEmitDownloadProgress(void) {
  if (gGhostexGpuiSparkleDownloadExpectedLength == 0) {
    GhostexGpuiSparkleUpdateDownloadProgressChanged(0, 0.0);
    return;
  }
  uint64_t received = gGhostexGpuiSparkleDownloadReceivedLength;
  if (received > gGhostexGpuiSparkleDownloadExpectedLength) {
    received = gGhostexGpuiSparkleDownloadExpectedLength;
  }
  double progress =
      (double)received / (double)gGhostexGpuiSparkleDownloadExpectedLength;
  if (progress < 0.0) {
    progress = 0.0;
  }
  if (progress > 1.0) {
    progress = 1.0;
  }
  GhostexGpuiSparkleUpdateDownloadProgressChanged(1, progress);
}

/*
 Runtime overrides for the SPUStandardUserDriver subclass. None of them call
 super: the whole point is that Sparkle's download/extraction status windows
 never appear (they would expose the archive size), matching
 GhostexSparkleUserDriver.swift.
*/
static void GhostexGpuiSparkleShowDownloadInitiated(id self, SEL _cmd,
                                                    id cancellation) {
  (void)self;
  (void)_cmd;
  (void)cancellation;
  GhostexGpuiSparkleResetDownloadProgress();
  GhostexGpuiSparkleUpdateDownloadingChanged(1);
  GhostexGpuiSparkleUpdateDownloadProgressChanged(0, 0.0);
}

static void GhostexGpuiSparkleShowDownloadDidReceiveExpectedContentLength(
    id self, SEL _cmd, uint64_t expectedContentLength) {
  (void)self;
  (void)_cmd;
  gGhostexGpuiSparkleDownloadExpectedLength = expectedContentLength;
  GhostexGpuiSparkleEmitDownloadProgress();
}

static void GhostexGpuiSparkleShowDownloadDidReceiveData(id self, SEL _cmd,
                                                         uint64_t length) {
  (void)self;
  (void)_cmd;
  uint64_t sum = gGhostexGpuiSparkleDownloadReceivedLength + length;
  if (sum < gGhostexGpuiSparkleDownloadReceivedLength) {
    sum = UINT64_MAX;
  }
  gGhostexGpuiSparkleDownloadReceivedLength = sum;
  GhostexGpuiSparkleEmitDownloadProgress();
}

static void GhostexGpuiSparkleShowDownloadDidStartExtractingUpdate(id self,
                                                                   SEL _cmd) {
  (void)self;
  (void)_cmd;
  GhostexGpuiSparkleUpdateDownloadingChanged(0);
  GhostexGpuiSparkleResetDownloadProgress();
  GhostexGpuiSparkleUpdateDownloadProgressChanged(0, 0.0);
}

static void GhostexGpuiSparkleShowExtractionReceivedProgress(id self, SEL _cmd,
                                                             double progress) {
  (void)self;
  (void)_cmd;
  (void)progress;
  GhostexGpuiSparkleUpdateDownloadingChanged(0);
  GhostexGpuiSparkleResetDownloadProgress();
  GhostexGpuiSparkleUpdateDownloadProgressChanged(0, 0.0);
}

static void GhostexGpuiSparkleShowUserInitiatedCheck(id self, SEL _cmd,
                                                    id cancellation) {
  if (gGhostexGpuiSparkleUnattended ||
      gGhostexGpuiSparkleChosenVersion != nil) {
    return;
  }
  ((void (*)(id, SEL, id))GhostexGpuiSparkleSuperIMP(_cmd))(self, _cmd,
                                                           cancellation);
}

static void GhostexGpuiSparkleShowUpdateFound(id self, SEL _cmd, id item,
                                              id state, id reply) {
  NSString *version = GhostexGpuiSparkleItemVersion(item);
  BOOL chosen = version != nil &&
                [version isEqualToString:gGhostexGpuiSparkleChosenVersion];
  gGhostexGpuiSparkleChosenVersion = nil;
  if (gGhostexGpuiDowngradeInProgress) {
    ((void (^)(NSInteger))reply)(GhostexGpuiSparkleChoiceDismiss);
    return;
  }
  if (version != nil) {
    GhostexGpuiSparkleUpdateVersionFound(version.UTF8String);
  }
  if (gGhostexGpuiSparkleUnattended) {
    GhostexGpuiSparkleEmitUnattended(GhostexGpuiSparkleUnattendedFound,
                                     version);
    ((void (^)(NSInteger))reply)(GhostexGpuiSparkleChoiceInstall);
    return;
  }
  if (version != nil && GhostexGpuiSparkleOwnWindowFits(item, state)) {
    if (chosen) {
      ((void (^)(NSInteger))reply)(GhostexGpuiSparkleChoiceInstall);
      return;
    }
    GhostexGpuiSparkleUpdateAvailableChanged(1);
    // Found by the user's own check, or newer than the one they chose: they are
    // asked about this one. Ends this session, and with it Sparkle's "Checking
    // for updates" window.
    ((void (^)(NSInteger))reply)(GhostexGpuiSparkleChoiceDismiss);
    dispatch_async(dispatch_get_main_queue(), ^{
      GhostexGpuiSparkleShowUpdateWindow();
    });
    return;
  }
  ((void (*)(id, SEL, id, id, id))GhostexGpuiSparkleSuperIMP(_cmd))(
      self, _cmd, item, state, reply);
}

static void GhostexGpuiSparkleShowReleaseNotes(id self, SEL _cmd, id data) {
  if (gGhostexGpuiSparkleUnattended) {
    return;
  }
  ((void (*)(id, SEL, id))GhostexGpuiSparkleSuperIMP(_cmd))(self, _cmd, data);
}

static void GhostexGpuiSparkleShowReleaseNotesFailed(id self, SEL _cmd,
                                                     id error) {
  if (gGhostexGpuiSparkleUnattended) {
    return;
  }
  ((void (*)(id, SEL, id))GhostexGpuiSparkleSuperIMP(_cmd))(self, _cmd, error);
}

static void GhostexGpuiSparkleShowNotFound(id self, SEL _cmd, NSError *error,
                                           id acknowledgement) {
  gGhostexGpuiSparkleChosenVersion = nil;
  if (gGhostexGpuiSparkleUnattended) {
    gGhostexGpuiSparkleUnattended = NO;
    gGhostexGpuiSparkleAutoHold = NO;
    gGhostexGpuiSparkleHeldReply = nil;
    GhostexGpuiSparkleEmitUnattended(GhostexGpuiSparkleUnattendedNotFound,
                                     nil);
    ((void (^)(void))acknowledgement)();
    return;
  }
  ((void (*)(id, SEL, id, id))GhostexGpuiSparkleSuperIMP(_cmd))(
      self, _cmd, error, acknowledgement);
}

static void GhostexGpuiSparkleShowUpdaterError(id self, SEL _cmd,
                                               NSError *error,
                                               id acknowledgement) {
  gGhostexGpuiSparkleChosenVersion = nil;
  if (gGhostexGpuiSparkleUnattended) {
    gGhostexGpuiSparkleUnattended = NO;
    gGhostexGpuiSparkleAutoHold = NO;
    gGhostexGpuiSparkleHeldReply = nil;
    GhostexGpuiSparkleEmitUnattended(GhostexGpuiSparkleUnattendedFailed,
                                     error.localizedDescription);
    ((void (^)(void))acknowledgement)();
    return;
  }
  ((void (*)(id, SEL, id, id))GhostexGpuiSparkleSuperIMP(_cmd))(
      self, _cmd, error, acknowledgement);
}

/*
 The reply for Sparkle's own window, which works once: closing that window drops
 it unanswered, so a downgrade answers it first
 (GhostexGpuiSparkleCancelPendingInstall).
*/
static void (^GhostexGpuiSparkleWindowReply(id reply))(NSInteger) {
  void (^original)(NSInteger) = [(void (^)(NSInteger))reply copy];
  __block BOOL answered = NO;
  void (^once)(NSInteger) = ^(NSInteger choice) {
    if (answered) {
      return;
    }
    answered = YES;
    // Clearing the global can free this block.
    void (^answer)(NSInteger) = original;
    gGhostexGpuiSparkleWindowReply = nil;
    answer(choice);
  };
  gGhostexGpuiSparkleWindowReply = [once copy];
  return gGhostexGpuiSparkleWindowReply;
}

static void GhostexGpuiSparkleShowReadyToInstall(id self, SEL _cmd,
                                                 id reply) {
  // Left unanswered, or dismissed, Sparkle installs it once Ghostex quits, over the older version.
  if (gGhostexGpuiDowngradeInProgress) {
    if (gGhostexGpuiSparkleUnattended) {
      gGhostexGpuiSparkleUnattended = NO;
      gGhostexGpuiSparkleAutoHold = NO;
      gGhostexGpuiSparkleHeldReply = nil;
      GhostexGpuiSparkleEmitUnattended(GhostexGpuiSparkleUnattendedCleared,
                                       nil);
    }
    ((void (^)(NSInteger))reply)(GhostexGpuiSparkleChoiceSkip);
    return;
  }
  if (gGhostexGpuiSparkleUnattended && gGhostexGpuiSparkleAutoHold) {
    gGhostexGpuiSparkleHeldReply = [(void (^)(NSInteger))reply copy];
    gGhostexGpuiSparkleAutoHold = NO;
    GhostexGpuiSparkleEmitUnattended(GhostexGpuiSparkleUnattendedReady, nil);
    return;
  }
  if (gGhostexGpuiSparkleUnattended) {
    GhostexGpuiSparkleEmitUnattended(GhostexGpuiSparkleUnattendedInstalling,
                                     nil);
    ((void (^)(NSInteger))reply)(GhostexGpuiSparkleChoiceInstall);
    return;
  }
  ((void (*)(id, SEL, id))GhostexGpuiSparkleSuperIMP(_cmd))(
      self, _cmd, GhostexGpuiSparkleWindowReply(reply));
}

static void GhostexGpuiSparkleDismissInstallation(id self, SEL _cmd) {
  gGhostexGpuiSparkleChosenVersion = nil;
  gGhostexGpuiSparkleWindowReply = nil;
  if (gGhostexGpuiSparkleUnattended) {
    gGhostexGpuiSparkleUnattended = NO;
    gGhostexGpuiSparkleAutoHold = NO;
    gGhostexGpuiSparkleHeldReply = nil;
    GhostexGpuiSparkleEmitUnattended(GhostexGpuiSparkleUnattendedEnded, nil);
  }
  ((void (*)(id, SEL))GhostexGpuiSparkleSuperIMP(_cmd))(self, _cmd);
}

static BOOL GhostexGpuiSparkleAddOverride(Class subclass, Class superclass,
                                          SEL selector, IMP imp) {
  Method superMethod = class_getInstanceMethod(superclass, selector);
  if (superMethod == NULL) {
    return NO;
  }
  return class_addMethod(subclass, selector, imp,
                         method_getTypeEncoding(superMethod));
}

static Class GhostexGpuiSparkleUserDriverClass(Class standardUserDriverClass) {
  static Class driverClass = Nil;
  static dispatch_once_t onceToken;
  dispatch_once(&onceToken, ^{
    Class allocated = objc_allocateClassPair(standardUserDriverClass,
                                             "GhostexGpuiSparkleUserDriver", 0);
    if (allocated == Nil) {
      return;
    }
    BOOL added = YES;
    added = GhostexGpuiSparkleAddOverride(
                allocated, standardUserDriverClass,
                @selector(showDownloadInitiatedWithCancellation:),
                (IMP)GhostexGpuiSparkleShowDownloadInitiated) &&
            added;
    added =
        GhostexGpuiSparkleAddOverride(
            allocated, standardUserDriverClass,
            @selector(showDownloadDidReceiveExpectedContentLength:),
            (IMP)
                GhostexGpuiSparkleShowDownloadDidReceiveExpectedContentLength) &&
        added;
    added = GhostexGpuiSparkleAddOverride(
                allocated, standardUserDriverClass,
                @selector(showDownloadDidReceiveDataOfLength:),
                (IMP)GhostexGpuiSparkleShowDownloadDidReceiveData) &&
            added;
    added = GhostexGpuiSparkleAddOverride(
                allocated, standardUserDriverClass,
                @selector(showDownloadDidStartExtractingUpdate),
                (IMP)GhostexGpuiSparkleShowDownloadDidStartExtractingUpdate) &&
            added;
    added = GhostexGpuiSparkleAddOverride(
                allocated, standardUserDriverClass,
                @selector(showExtractionReceivedProgress:),
                (IMP)GhostexGpuiSparkleShowExtractionReceivedProgress) &&
            added;
    if (!added) {
      // The bundled Sparkle no longer exposes the standard download
      // callbacks this compact driver suppresses. Refuse the subclass so the
      // caller reports a start error instead of shipping unknown update UI.
      objc_disposeClassPair(allocated);
      return;
    }
    // The unattended answers are all-or-nothing: without every one of them a
    // remote install could leave an alert waiting on a screen nobody sees,
    // so a Sparkle that lacks any refuses remote installs instead.
    BOOL unattended = YES;
    unattended = GhostexGpuiSparkleAddOverride(
                     allocated, standardUserDriverClass,
                     @selector(showUserInitiatedUpdateCheckWithCancellation:),
                     (IMP)GhostexGpuiSparkleShowUserInitiatedCheck) &&
                 unattended;
    unattended = GhostexGpuiSparkleAddOverride(
                     allocated, standardUserDriverClass,
                     @selector(showUpdateFoundWithAppcastItem:state:reply:),
                     (IMP)GhostexGpuiSparkleShowUpdateFound) &&
                 unattended;
    unattended = GhostexGpuiSparkleAddOverride(
                     allocated, standardUserDriverClass,
                     @selector(showUpdateReleaseNotesWithDownloadData:),
                     (IMP)GhostexGpuiSparkleShowReleaseNotes) &&
                 unattended;
    unattended =
        GhostexGpuiSparkleAddOverride(
            allocated, standardUserDriverClass,
            @selector(showUpdateReleaseNotesFailedToDownloadWithError:),
            (IMP)GhostexGpuiSparkleShowReleaseNotesFailed) &&
        unattended;
    unattended = GhostexGpuiSparkleAddOverride(
                     allocated, standardUserDriverClass,
                     @selector(showUpdateNotFoundWithError:acknowledgement:),
                     (IMP)GhostexGpuiSparkleShowNotFound) &&
                 unattended;
    unattended = GhostexGpuiSparkleAddOverride(
                     allocated, standardUserDriverClass,
                     @selector(showUpdaterError:acknowledgement:),
                     (IMP)GhostexGpuiSparkleShowUpdaterError) &&
                 unattended;
    unattended = GhostexGpuiSparkleAddOverride(
                     allocated, standardUserDriverClass,
                     @selector(showReadyToInstallAndRelaunch:),
                     (IMP)GhostexGpuiSparkleShowReadyToInstall) &&
                 unattended;
    unattended = GhostexGpuiSparkleAddOverride(
                     allocated, standardUserDriverClass,
                     @selector(dismissUpdateInstallation),
                     (IMP)GhostexGpuiSparkleDismissInstallation) &&
                 unattended;
    gGhostexGpuiSparkleStandardDriverClass = standardUserDriverClass;
    gGhostexGpuiSparkleUnattendedSupported = unattended;
    objc_registerClassPair(allocated);
    driverClass = allocated;
  });
  return driverClass;
}

/*
 Delegate for both SPUUpdaterDelegate and SPUStandardUserDriverDelegate.
 Sparkle probes delegate capabilities with respondsToSelector:, so a plain
 NSObject subclass implementing the selectors is sufficient.
*/
@interface GhostexGpuiSparkleDelegate : NSObject
@end

@implementation GhostexGpuiSparkleDelegate

- (BOOL)supportsGentleScheduledUpdateReminders {
  return YES;
}

- (BOOL)standardUserDriverShouldHandleShowingScheduledUpdate:(id)update
                                         andInImmediateFocus:
                                             (BOOL)immediateFocus {
  // Scheduled availability surfaces as the quiet titlebar affordance, never
  // as Sparkle's own scheduled alert (AppDelegate.swift parity).
  (void)update;
  (void)immediateFocus;
  GhostexGpuiSparkleUpdateAvailableChanged(1);
  return NO;
}

- (void)standardUserDriverWillHandleShowingUpdate:(BOOL)handleShowingUpdate
                                        forUpdate:(id)update
                                            state:(id)state {
  (void)handleShowingUpdate;
  (void)update;
  BOOL userInitiated = NO;
  @try {
    userInitiated = [[state valueForKey:@"userInitiated"] boolValue];
  } @catch (NSException *exception) {
    userInitiated = NO;
  }
  if (!userInitiated) {
    GhostexGpuiSparkleUpdateAvailableChanged(1);
  }
}

- (void)standardUserDriverDidReceiveUserAttentionForUpdate:(id)update {
  // Clicking into the update dialog must not consume the titlebar affordance
  // while the installed build remains behind the appcast.
  (void)update;
  GhostexGpuiSparkleUpdateAvailableChanged(1);
}

- (void)standardUserDriverWillFinishUpdateSession {
  // Closing Sparkle's dialog is not proof the app is current; only a
  // confirmed no-update probe clears the affordance.
  GhostexGpuiSparkleUpdateDownloadingChanged(0);
}

- (void)updater:(id)updater didFindValidUpdate:(id)item {
  (void)updater;
  NSString *version = GhostexGpuiSparkleItemVersion(item);
  if (version != nil) {
    GhostexGpuiSparkleUpdateVersionFound(version.UTF8String);
  }
  GhostexGpuiSparkleUpdateAvailableChanged(1);
}

- (BOOL)updater:(id)updater mayPerformUpdateCheck:(NSInteger)updateCheck
          error:(NSError **)error {
  (void)updater;
  (void)updateCheck;
  (void)error;
  return !gGhostexGpuiDowngradeInProgress;
}

- (BOOL)updaterShouldRelaunchApplication:(id)updater {
  (void)updater;
  return !gGhostexGpuiDowngradeInProgress;
}

/*
 CDXC:Release 2026-11-17 WHY:
 Sparkle replaces this bundle once Ghostex quits; this is the last moment the running version is
 still on disk, so it is kept here for Go back (Q3729, apps/desktop/src/go_back/keep.rs). Called
 for an Install and Relaunch and for an update installed on quit alike.
*/
- (void)updater:(id)updater willInstallUpdate:(id)item {
  (void)updater;
  (void)item;
  if (gGhostexGpuiDowngradeInProgress) {
    return;
  }
  GhostexGpuiKeepAppBeforeUpdate();
}

- (void)updaterDidNotFindUpdate:(id)updater {
  (void)updater;
  GhostexGpuiSparkleUpdateDownloadingChanged(0);
  GhostexGpuiSparkleUpdateAvailableChanged(0);
}

- (void)updater:(id)updater didAbortWithError:(NSError *)error {
  (void)updater;
  (void)error;
  GhostexGpuiSparkleUpdateDownloadingChanged(0);
}

@end

static int32_t GhostexGpuiSparkleUpdaterStartOnMain(void) {
  if (gGhostexGpuiSparkleStartAttempted) {
    return gGhostexGpuiSparkleStartResult;
  }
  gGhostexGpuiSparkleStartAttempted = YES;
  gGhostexGpuiSparkleStartResult = 0;

  NSURL *frameworksURL = [[NSBundle mainBundle] privateFrameworksURL];
  if (frameworksURL == nil) {
    return gGhostexGpuiSparkleStartResult;
  }
  NSURL *sparkleURL =
      [frameworksURL URLByAppendingPathComponent:@"Sparkle.framework"];
  NSBundle *sparkleBundle = [NSBundle bundleWithURL:sparkleURL];
  if (sparkleBundle == nil || ![sparkleBundle load]) {
    return gGhostexGpuiSparkleStartResult;
  }

  Class updaterClass = NSClassFromString(@"SPUUpdater");
  Class standardUserDriverClass = NSClassFromString(@"SPUStandardUserDriver");
  if (updaterClass == Nil || standardUserDriverClass == Nil) {
    gGhostexGpuiSparkleStartResult = -1;
    return gGhostexGpuiSparkleStartResult;
  }
  Class driverClass =
      GhostexGpuiSparkleUserDriverClass(standardUserDriverClass);
  if (driverClass == Nil) {
    gGhostexGpuiSparkleStartResult = -1;
    return gGhostexGpuiSparkleStartResult;
  }

  GhostexGpuiSparkleDelegate *delegate =
      [[GhostexGpuiSparkleDelegate alloc] init];
  id userDriver = [[driverClass alloc] initWithHostBundle:[NSBundle mainBundle]
                                                 delegate:delegate];
  if (userDriver == nil) {
    gGhostexGpuiSparkleStartResult = -1;
    return gGhostexGpuiSparkleStartResult;
  }
  id updater = [[updaterClass alloc] initWithHostBundle:[NSBundle mainBundle]
                                      applicationBundle:[NSBundle mainBundle]
                                             userDriver:userDriver
                                               delegate:delegate];
  if (updater == nil) {
    gGhostexGpuiSparkleStartResult = -1;
    return gGhostexGpuiSparkleStartResult;
  }
  NSError *error = nil;
  if (![updater startUpdater:&error]) {
    gGhostexGpuiSparkleStartResult = -1;
    return gGhostexGpuiSparkleStartResult;
  }

  gGhostexGpuiSparkleDelegate = delegate;
  gGhostexGpuiSparkleUserDriver = userDriver;
  gGhostexGpuiSparkleUpdater = updater;
  gGhostexGpuiSparkleStartResult = 1;
  return gGhostexGpuiSparkleStartResult;
}

int32_t GhostexGpuiSparkleUpdaterStart(void) {
  @autoreleasepool {
    __block int32_t result = 0;
    GhostexGpuiSparkleRunOnMain(^{
      result = GhostexGpuiSparkleUpdaterStartOnMain();
    });
    return result;
  }
}

static BOOL GhostexGpuiSparkleSessionInProgress(void) {
  @try {
    return [gGhostexGpuiSparkleUpdater sessionInProgress];
  } @catch (NSException *exception) {
    return NO;
  }
}

void GhostexGpuiSparkleCheckForUpdates(void) {
  @autoreleasepool {
    GhostexGpuiSparkleRunOnMain(^{
      if (gGhostexGpuiSparkleHeldReply != nil) {
        void (^held)(NSInteger) = gGhostexGpuiSparkleHeldReply;
        gGhostexGpuiSparkleHeldReply = nil;
        gGhostexGpuiSparkleAutoHold = NO;
        gGhostexGpuiSparkleUnattended = NO;
        GhostexGpuiSparkleEmitUnattended(GhostexGpuiSparkleUnattendedCleared,
                                         nil);
        SEL sel = @selector(showReadyToInstallAndRelaunch:);
        IMP superImp = GhostexGpuiSparkleSuperIMP(sel);
        if (superImp != NULL && gGhostexGpuiSparkleUserDriver != nil) {
          ((void (*)(id, SEL, id))superImp)(
              gGhostexGpuiSparkleUserDriver, sel,
              GhostexGpuiSparkleWindowReply(held));
        } else {
          held(GhostexGpuiSparkleChoiceInstall);
        }
        return;
      }
      if (gGhostexGpuiSparkleUpdater == nil) {
        return;
      }
      // This check asks about what it finds.
      if (!GhostexGpuiSparkleSessionInProgress()) {
        gGhostexGpuiSparkleChosenVersion = nil;
      }
      [gGhostexGpuiSparkleUpdater checkForUpdates];
    });
  }
}

/*
 Whether the Update button can open Ghostex's own window: 0 while a Sparkle
 session is open or an update is held ready to install, whose window is
 Sparkle's.
*/
int32_t GhostexGpuiSparkleOwnWindowPossible(void) {
  @autoreleasepool {
    __block int32_t result = 0;
    GhostexGpuiSparkleRunOnMain(^{
      result = gGhostexGpuiSparkleUpdater != nil &&
               gGhostexGpuiSparkleUnattendedSupported &&
               gGhostexGpuiSparkleHeldReply == nil &&
               !gGhostexGpuiDowngradeInProgress &&
               !GhostexGpuiSparkleSessionInProgress();
    });
    return result;
  }
}

/* Download update in Ghostex's own window, which showed `version`. */
void GhostexGpuiSparkleInstallChosen(const char *version) {
  @autoreleasepool {
    NSString *chosen =
        version != NULL ? [NSString stringWithUTF8String:version] : nil;
    GhostexGpuiSparkleRunOnMain(^{
      if (chosen == nil || GhostexGpuiSparkleOwnWindowPossible() != 1) {
        // Something started meanwhile: Sparkle shows what.
        GhostexGpuiSparkleCheckForUpdates();
        return;
      }
      gGhostexGpuiSparkleChosenVersion = [chosen copy];
      [gGhostexGpuiSparkleUpdater checkForUpdates];
      // Sparkle opens the session before it returns, unless it refused.
      if (!GhostexGpuiSparkleSessionInProgress()) {
        gGhostexGpuiSparkleChosenVersion = nil;
      }
    });
  }
}

void GhostexGpuiSparkleProbeForUpdateInformation(void) {
  @autoreleasepool {
    GhostexGpuiSparkleRunOnMain(^{
      if (gGhostexGpuiSparkleUpdater == nil) {
        return;
      }
      // Informational probe: never offers, downloads, or shows UI on its own;
      // availability arrives through the updater delegate callbacks.
      [gGhostexGpuiSparkleUpdater checkForUpdateInformation];
    });
  }
}

/*
 Sparkle's own scheduled checks: the app turns them off at start
 (os_integration/updater.rs `turn_off_sparkle_schedule`) and checks quietly
 itself as often as Settings > Updates > Checking for updates > Ghostex says,
 so Sparkle never holds a hidden update session of its own. Info.plist's
 SUEnableAutomaticChecks stays on so Sparkle never asks on second launch.
*/
void GhostexGpuiSparkleSetAutomaticChecks(int32_t enabled,
                                          double intervalSeconds) {
  @autoreleasepool {
    GhostexGpuiSparkleRunOnMain(^{
      id updater = gGhostexGpuiSparkleUpdater;
      if (updater == nil) {
        return;
      }
      @try {
        if (enabled && intervalSeconds > 0 &&
            [updater respondsToSelector:@selector(setUpdateCheckInterval:)]) {
          [updater setValue:@(intervalSeconds) forKey:@"updateCheckInterval"];
        }
        if ([updater
                respondsToSelector:@selector(setAutomaticallyChecksForUpdates:)]) {
          [updater setValue:@(enabled ? YES : NO)
                     forKey:@"automaticallyChecksForUpdates"];
        }
      } @catch (NSException *exception) {
        (void)exception;
      }
    });
  }
}

/*
 Starts Sparkle's user-initiated check in unattended mode (or finishes an
 update that was held at ready-to-install): 1 started/restarting, 0 no updater,
 2 an interactive Sparkle session (an update window) is already open, -1 this
 Sparkle cannot be answered unattended. When `holdAtReady` is non-zero,
 `showReadyToInstallAndRelaunch:` saves its reply block and notifies gxserver
 instead of restarting right away; a later call (manual or once away again)
 invokes that held reply block.
*/
int32_t GhostexGpuiSparkleInstallUnattended(int32_t holdAtReady) {
  @autoreleasepool {
    __block int32_t result = 0;
    GhostexGpuiSparkleRunOnMain(^{
      if (gGhostexGpuiSparkleUpdater == nil) {
        result = 0;
        return;
      }
      if (!gGhostexGpuiSparkleUnattendedSupported) {
        result = -1;
        return;
      }
      if (gGhostexGpuiSparkleHeldReply != nil) {
        void (^held)(NSInteger) = gGhostexGpuiSparkleHeldReply;
        gGhostexGpuiSparkleHeldReply = nil;
        gGhostexGpuiSparkleAutoHold = NO;
        GhostexGpuiSparkleEmitUnattended(GhostexGpuiSparkleUnattendedInstalling,
                                         nil);
        held(GhostexGpuiSparkleChoiceInstall);
        result = 1;
        return;
      }
      BOOL busy = NO;
      @try {
        busy = [gGhostexGpuiSparkleUpdater sessionInProgress];
      } @catch (NSException *exception) {
        busy = NO;
      }
      if (busy && gGhostexGpuiSparkleUnattended) {
        if (!holdAtReady) {
          gGhostexGpuiSparkleAutoHold = NO;
        }
        result = 1;
        return;
      }
      if (busy) {
        result = 2;
        return;
      }
      gGhostexGpuiSparkleChosenVersion = nil;
      gGhostexGpuiSparkleUnattended = YES;
      gGhostexGpuiSparkleAutoHold = holdAtReady != 0;
      [gGhostexGpuiSparkleUpdater checkForUpdates];
      result = 1;
    });
    return result;
  }
}

/*
 Called before Ghostex quits to swap in an older version (go_back/swap.rs):
 blocks any new Sparkle check/relaunch/willInstallUpdate, cancels
 an update held at ready-to-install (Sparkle installs one that nobody answered
 when the app quits) and dismisses any open Sparkle update window so a
 downloaded Sparkle update cannot race with the downgrade swap on quit. Does
 NOT mutate Sparkle's persisted `automaticallyChecksForUpdates` /
 `automaticallyDownloadsUpdates` defaults so a rolled-back or failed downgrade
 leaves the user's update settings intact.
*/
void GhostexGpuiSparkleCancelPendingInstall(void) {
  @autoreleasepool {
    GhostexGpuiSparkleRunOnMain(^{
      gGhostexGpuiDowngradeInProgress = YES;
      gGhostexGpuiSparkleChosenVersion = nil;
      BOOL unattended = gGhostexGpuiSparkleUnattended;
      gGhostexGpuiSparkleUnattended = NO;
      gGhostexGpuiSparkleAutoHold = NO;
      if (gGhostexGpuiSparkleHeldReply != nil) {
        void (^held)(NSInteger) = gGhostexGpuiSparkleHeldReply;
        gGhostexGpuiSparkleHeldReply = nil;
        GhostexGpuiSparkleEmitUnattended(GhostexGpuiSparkleUnattendedCleared,
                                         nil);
        held(GhostexGpuiSparkleChoiceSkip);
      } else if (unattended) {
        // Still checking or downloading: the app would go on waiting for it.
        GhostexGpuiSparkleEmitUnattended(GhostexGpuiSparkleUnattendedEnded,
                                         nil);
      }
      void (^window)(NSInteger) = gGhostexGpuiSparkleWindowReply;
      if (window != nil) {
        window(GhostexGpuiSparkleChoiceSkip);
      }
      id driver = gGhostexGpuiSparkleUserDriver;
      if (driver != nil &&
          [driver respondsToSelector:@selector(dismissUpdateInstallation)]) {
        @try {
          [driver performSelector:@selector(dismissUpdateInstallation)];
        } @catch (NSException *exception) {
          (void)exception;
        }
      }
    });
  }
}

/*
 Re-enables Sparkle update checks if launching the swap helper fails before
 Ghostex quits.
*/
void GhostexGpuiSparkleResetDowngradeInProgress(void) {
  @autoreleasepool {
    GhostexGpuiSparkleRunOnMain(^{
      gGhostexGpuiDowngradeInProgress = NO;
    });
  }
}
