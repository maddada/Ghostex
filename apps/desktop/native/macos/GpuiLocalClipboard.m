#import <AppKit/AppKit.h>

/*
 CDXC:RemoteScreen 2026-12-27 WHY:
 The Mac's clipboard for the remote screen's shared clipboard: whether something new was copied, and what, without what a password manager marked. Called from a thread of its own, because macOS may hold a read until the person answers whether Ghostex may read the clipboard; the change count and the list of types never ask.
 SEE-ALSO: apps/desktop/src/app/window/remote_screen/local_clipboard/mac.rs (the Rust side).
*/
typedef void (*GhostexLocalClipboardTake)(void *context, const uint8_t *bytes, size_t length);

enum { GhostexCopyNothing = 0, GhostexCopyHidden = 1, GhostexCopyTooLarge = 2, GhostexCopyText = 3, GhostexCopyPicture = 4 };

int64_t GhostexGpuiLocalClipboardMark(void) {
  @autoreleasepool {
    return NSPasteboard.generalPasteboard.changeCount;
  }
}

static int GhostexTake(NSData *data, size_t most, int kind, GhostexLocalClipboardTake take,
                       void *context) {
  if (data.length == 0) {
    return GhostexCopyNothing;
  }
  if (data.length > most) {
    return GhostexCopyTooLarge;
  }
  take(context, data.bytes, data.length);
  return kind;
}

int GhostexGpuiLocalClipboardRead(size_t maxText, size_t maxPicture,
                                  GhostexLocalClipboardTake take, void *context) {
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
    if ([types containsObject:NSPasteboardTypeString]) {
      NSString *text = [pasteboard stringForType:NSPasteboardTypeString];
      return GhostexTake([text dataUsingEncoding:NSUTF8StringEncoding], maxText, GhostexCopyText,
                         take, context);
    }
    NSData *png = nil;
    if ([types containsObject:NSPasteboardTypePNG]) {
      png = [pasteboard dataForType:NSPasteboardTypePNG];
    } else if ([types containsObject:NSPasteboardTypeTIFF]) {
      NSData *tiff = [pasteboard dataForType:NSPasteboardTypeTIFF];
      NSBitmapImageRep *picture = tiff == nil ? nil : [NSBitmapImageRep imageRepWithData:tiff];
      png = [picture representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    }
    return GhostexTake(png, maxPicture, GhostexCopyPicture, take, context);
  }
}

/* The copied text's formatting as HTML. TextEdit, Pages and other Mac apps offer only RTF, which no other system's apps take. */
void GhostexGpuiLocalClipboardReadFormatting(size_t maxText, GhostexLocalClipboardTake take, void *context) {
  @autoreleasepool {
    NSPasteboard *pasteboard = NSPasteboard.generalPasteboard;
    NSArray<NSPasteboardType> *types = pasteboard.types;
    NSData *html = nil;
    if ([types containsObject:NSPasteboardTypeHTML]) {
      html = [[pasteboard stringForType:NSPasteboardTypeHTML] dataUsingEncoding:NSUTF8StringEncoding];
    } else if ([types containsObject:NSPasteboardTypeRTF]) {
      NSData *rtf = [pasteboard dataForType:NSPasteboardTypeRTF];
      NSAttributedString *text =
          rtf == nil ? nil : [[NSAttributedString alloc] initWithRTF:rtf documentAttributes:nil];
      html = [text dataFromRange:NSMakeRange(0, text.length)
              documentAttributes:@{
                NSDocumentTypeDocumentAttribute : NSHTMLTextDocumentType,
                NSCharacterEncodingDocumentAttribute : @(NSUTF8StringEncoding)
              }
                           error:nil];
    }
    GhostexTake(html, maxText, GhostexCopyText, take, context);
  }
}
