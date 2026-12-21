/*
 CDXC:SessionChat 2026-12-08 WHY:
 The user's text replacements (System Settings > Keyboard > Text Replacements) for the app's text
 fields (app/text_replacements.rs). AppKit applies them only inside its own text views; GPUI's
 view is a plain NSTextInputClient, so the list is read here and the text input applies it.
 NSSpellChecker's userReplacementsDictionary is the same list AppKit uses, and
 isAutomaticTextReplacementEnabled is the user's Edit > Substitutions > Text Replacement choice.
*/

#import <AppKit/AppKit.h>
#include <stdlib.h>
#include <string.h>

/// The enabled replacements as JSON (`[["shortcut","phrase"], ...]`), or NULL when text
/// replacement is turned off. Free with GhostexTextReplacementsFree.
char *GhostexTextReplacementsJson(void) {
    @autoreleasepool {
        if (![NSSpellChecker isAutomaticTextReplacementEnabled]) {
            return NULL;
        }
        NSDictionary<NSString *, NSString *> *replacements =
            [[NSSpellChecker sharedSpellChecker] userReplacementsDictionary];
        NSMutableArray *pairs = [NSMutableArray arrayWithCapacity:replacements.count];
        [replacements enumerateKeysAndObjectsUsingBlock:^(id shortcut, id phrase, BOOL *stop) {
            (void)stop;
            if ([shortcut isKindOfClass:[NSString class]] && [phrase isKindOfClass:[NSString class]]) {
                [pairs addObject:@[ shortcut, phrase ]];
            }
        }];
        NSData *data = [NSJSONSerialization dataWithJSONObject:pairs options:0 error:nil];
        if (data == nil) {
            return NULL;
        }
        char *buffer = malloc(data.length + 1);
        if (buffer == NULL) {
            return NULL;
        }
        memcpy(buffer, data.bytes, data.length);
        buffer[data.length] = 0;
        return buffer;
    }
}

void GhostexTextReplacementsFree(char *buffer) { free(buffer); }
