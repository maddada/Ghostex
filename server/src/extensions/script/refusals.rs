//! What a script extension is told, and the user reads, when it asks for something its permissions
//! don't cover: what was refused, and the permission by its name in Settings > Extensions.
//!
//! CDXC:Extensions 2026-12-23 DECISION: The user picked "It says what was refused and which permission is missing" (14.1.0 warnings page, extension: A) over "Ghostex may be restarting". It names no place to allow it: a permission is given while installing, and Settings > Extensions only lists the ones given.
//!
//! CDXC:Extensions 2026-12-23 WHY: The permission comes first because a notice shows one detail line (CDXC:AppModal 2026-12-22 in apps/desktop/src/app/window/toast.rs), and a longer lead cut its name off.
//!
//! CDXC:Extensions 2026-12-23 SEE-ALSO: the names are `permission_label` in apps/desktop/src/app/window/settings_modal/tabs/extensions/data.rs; the apps translate these exact sentences (packages/i18n/locales, `translated_notice` in apps/desktop/src/app/native_chat/chat_extensions.rs, and the phone's src/i18n), so a changed one needs its translations changed too.

use crate::extensions::ExtensionPermission;

/// Without `composer.write`.
pub(super) const CHANGE_MESSAGE: &str =
    "It needs the “Change your draft” permission to change your message.";
/// Without `ai.quick`.
const ASK_MODEL: &str = "It needs the “Ask your Background model” permission to use that model.";
/// Without `chat.read`.
const READ_CHATS: &str = "It needs the “Read your chats” permission to read this chat.";

/// A handler that ran past its limit.
pub(super) const TOO_LONG: &str = "This extension took too long, so it was stopped.";
/// An extension whose engine ended before it answered.
pub(super) const STOPPED: &str = "This extension stopped.";

/// The refusal for a missing `permission`.
pub(super) fn refusal(permission: ExtensionPermission) -> String {
    match permission {
        ExtensionPermission::ComposerWrite => CHANGE_MESSAGE.to_string(),
        ExtensionPermission::AiQuick => ASK_MODEL.to_string(),
        ExtensionPermission::ChatRead => READ_CHATS.to_string(),
        other => format!("It needs the {} permission to do that.", other.as_str()),
    }
}

/// Whether a handler failed with one of these refusals.
pub(super) fn is_refusal(message: &str) -> bool {
    [CHANGE_MESSAGE, ASK_MODEL, READ_CHATS]
        .iter()
        .any(|refusal| message.contains(refusal))
}
