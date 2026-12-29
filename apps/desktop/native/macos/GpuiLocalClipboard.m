#import <AppKit/AppKit.h>
#import <objc/message.h>

/*
 CDXC:RemoteScreen 2026-12-29 WHY:
 Supersedes 2026-12-27: calling `NSPasteboard.generalPasteboard` from a background thread of Ghostex raced with GPUI, AppKit and Chromium on the main thread and crashed inside `pasteboard.types` (issue #3206), while reading synchronously on Ghostex's own main thread would freeze every window whenever macOS holds a read for its clipboard permission question or a slow pasteboard promise.
 This shim now runs only on the main thread of a short-lived-per-watch helper copy of Ghostex (`--ghostex-local-clipboard`), where no other thread touches AppKit or `NSPasteboard`.
 SEE-ALSO: apps/desktop/src/app/window/remote_screen/local_clipboard/mac.rs (the Rust side).
*/
typedef void (*GhostexLocalClipboardTake)(void *context, const uint8_t *bytes, size_t length);

enum {
  GhostexCopyEmpty = 0,
  GhostexCopyHidden = 1,
  GhostexCopyTooLarge = 2,
  GhostexCopyText = 3,
  GhostexCopyPicture = 4,
  GhostexCopyNothing = 5,
};

int64_t GhostexGpuiLocalClipboardMark(void) {
  @autoreleasepool {
    return NSPasteboard.generalPasteboard.changeCount;
  }
}

/* macOS 15.4+ accessBehavior values (checked via selector so older SDKs compile):
   0 = Default, 1 = Ask, 2 = AlwaysAllow, 3 = AlwaysDeny. */
static NSInteger GhostexPasteboardAccessBehavior(NSPasteboard *pasteboard) {
  if (@available(macOS 15.4, *)) {
    SEL sel = @selector(accessBehavior);
    if ([pasteboard respondsToSelector:sel]) {
      return ((NSInteger (*)(id, SEL))objc_msgSend)(pasteboard, sel);
    }
  }
  return 2;
}

static BOOL GhostexPasteboardAlwaysDenied(NSPasteboard *pasteboard) {
  return GhostexPasteboardAccessBehavior(pasteboard) == 3;
}

static BOOL GhostexPasteboardMayAsk(NSPasteboard *pasteboard) {
  NSInteger behavior = GhostexPasteboardAccessBehavior(pasteboard);
  return behavior == 0 || behavior == 1;
}

static int GhostexTake(NSData *data, size_t most, int kind, int emptyKind,
                       GhostexLocalClipboardTake take, void *context) {
  if (data.length == 0) {
    return emptyKind;
  }
  if (data.length > most) {
    return GhostexCopyTooLarge;
  }
  take(context, data.bytes, data.length);
  return kind;
}

/* The copied text's formatting as HTML. TextEdit, Pages and other Mac apps offer only RTF, which no other system's apps take. */
static NSData *GhostexReadFormatting(NSPasteboard *pasteboard, NSArray<NSPasteboardType> *types,
                                     size_t maxBytes) {
  if (maxBytes == 0) {
    return nil;
  }
  if ([types containsObject:NSPasteboardTypeHTML]) {
    return [[pasteboard stringForType:NSPasteboardTypeHTML] dataUsingEncoding:NSUTF8StringEncoding];
  }
  if ([types containsObject:NSPasteboardTypeRTF]) {
    NSData *rtf = [pasteboard dataForType:NSPasteboardTypeRTF];
    if (rtf.length == 0 || rtf.length / 2 > maxBytes) {
      return nil;
    }
    @try {
      NSAttributedString *text = [[NSAttributedString alloc] initWithRTF:rtf
                                                      documentAttributes:nil];
      if (text.length == 0) {
        return nil;
      }
      return [text dataFromRange:NSMakeRange(0, text.length)
              documentAttributes:@{
                NSDocumentTypeDocumentAttribute : NSHTMLTextDocumentType,
                NSCharacterEncodingDocumentAttribute : @(NSUTF8StringEncoding)
              }
                           error:nil];
    } @catch (NSException *__unused exception) {
      return nil;
    }
  }
  return nil;
}

int GhostexGpuiLocalClipboardRead(size_t maxText, size_t maxPicture,
                                  GhostexLocalClipboardTake take, void *context,
                                  GhostexLocalClipboardTake takeFormatting,
                                  void *formattingContext) {
  @autoreleasepool {
    NSPasteboard *pasteboard = NSPasteboard.generalPasteboard;
    NSArray<NSPasteboardType> *types = pasteboard.types;
    // The types password managers agreed on (nspasteboard.org).
    for (NSPasteboardType hidden in @[
           @"org.nspasteboard.ConcealedType", @"org.nspasteboard.TransientType",
           @"com.agilebits.onepassword"
         ]) {
      if ([types containsObject:hidden]) {
        return GhostexCopyHidden;
      }
    }
    if ([types containsObject:NSPasteboardTypeFileURL]) {
      return GhostexCopyNothing;
    }
    BOOL hasString = [types containsObject:NSPasteboardTypeString];
    BOOL hasPNG = [types containsObject:NSPasteboardTypePNG];
    BOOL hasTIFF = [types containsObject:NSPasteboardTypeTIFF];
    if (!hasString && !hasPNG && !hasTIFF) {
      return GhostexCopyEmpty;
    }
    if (GhostexPasteboardAlwaysDenied(pasteboard)) {
      return GhostexCopyNothing;
    }
    // When macOS may prompt, stop after an empty/refused read instead of prompting five times;
    // when access is already allowed, let the settle loop retry an app that declared the type first.
    int emptyKind = GhostexPasteboardMayAsk(pasteboard) ? GhostexCopyNothing : GhostexCopyEmpty;
    if (hasString) {
      NSString *text = [pasteboard stringForType:NSPasteboardTypeString];
      NSData *utf8 = [text dataUsingEncoding:NSUTF8StringEncoding];
      int kind = GhostexTake(utf8, maxText, GhostexCopyText, emptyKind, take, context);
      if (kind == GhostexCopyText && takeFormatting != NULL && utf8.length < maxText) {
        size_t formattingBudget = maxText - utf8.length;
        NSData *html = GhostexReadFormatting(pasteboard, types, formattingBudget);
        if (html.length > 0 && html.length <= formattingBudget) {
          takeFormatting(formattingContext, html.bytes, html.length);
        }
      }
      return kind;
    }
    NSData *png = nil;
    if (hasPNG) {
      png = [pasteboard dataForType:NSPasteboardTypePNG];
    } else if (hasTIFF) {
      NSData *tiff = [pasteboard dataForType:NSPasteboardTypeTIFF];
      NSBitmapImageRep *picture = tiff == nil ? nil : [NSBitmapImageRep imageRepWithData:tiff];
      png = [picture representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    }
    return GhostexTake(png, maxPicture, GhostexCopyPicture, emptyKind, take, context);
  }
}
