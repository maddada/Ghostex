// What Settings > System > Permissions needs from AppKit and nothing else gives: macOS's microphone
// prompt, and whether macOS lets Ghostex's login item run (app/mac_permissions/).

#import <AVFoundation/AVFoundation.h>
#import <ServiceManagement/ServiceManagement.h>

/// macOS's own microphone prompt, which it shows only the first time an app asks. Waits for the
/// answer, so call it off the main thread.
void GhostexMacPermissionsAskMicrophone(void) {
  if ([AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio] !=
      AVAuthorizationStatusNotDetermined) {
    return;
  }
  dispatch_semaphore_t answered = dispatch_semaphore_create(0);
  [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio
                           completionHandler:^(BOOL __unused allowed) {
                             dispatch_semaphore_signal(answered);
                           }];
  dispatch_semaphore_wait(answered, dispatch_time(DISPATCH_TIME_NOW, 300 * NSEC_PER_SEC));
}

/// Whether macOS runs the LaunchAgent at `plist`: 0 it does, 1 it is switched off in Login Items,
/// 2 macOS can't say (before macOS 13, or it hasn't seen the file yet).
///
/// CDXC:MacPermissions 2026-12-24 WHY: Ghostex's login item is a plist in ~/Library/LaunchAgents
/// (server/src/computer_startup/login_entry_macos.rs), not a registered SMAppService, and
/// `statusForLegacyURL:` is the call that reads the Login Items switch of such a file.
int32_t GhostexMacPermissionsLoginItemState(const char *plist) {
  if (@available(macOS 13.0, *)) {
    NSURL *url = [NSURL fileURLWithFileSystemRepresentation:plist isDirectory:NO relativeToURL:nil];
    switch ([SMAppService statusForLegacyURL:url]) {
    case SMAppServiceStatusEnabled:
      return 0;
    case SMAppServiceStatusRequiresApproval:
      return 1;
    default:
      return 2;
    }
  }
  return 2;
}
