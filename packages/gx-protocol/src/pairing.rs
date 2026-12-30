//! Pairing v2 (GitHub #495, 11.0.1): device keys, a Pending step and a matching PIN (three words with a Ghostex older than 13.7.0).
//!
//! A phone that scans the computer's Show QR sheet sends its own public device key with the
//! one-time nonce from the QR. gxserver keeps it Pending and shows three words on the computer
//! (and on the phones already paired); the phone works out the same three words itself from the
//! nonce and its own key. The owner checks the words match and approves with a signed approval
//! (`SensitiveAction::PairingApproveDevice`); only then does gxserver write the phone's SSH key
//! and issue its device token, bound to the device key.
//!
//! Byte formats here are pinned by tests; the phone's TypeScript port
//! (`apps/mobile/app/src/machines/pairingWords.ts`) must produce the same bytes and words.
//! This crate carries no hash function (serde only, see Cargo.toml), so callers hash with
//! SHA-256 themselves and pass the digest in.

use serde::{Deserialize, Serialize};

/// The device key algorithm every phone uses: P-256 ECDSA with SHA-256 (Secure Enclave on iOS,
/// Android Keystore, StrongBox when present). Public key: the 65-byte uncompressed X9.63 point,
/// base64 standard with padding; signature: ASN.1 DER, base64 standard.
pub const DEVICE_KEY_ALGORITHM: &str = "ecdsaP256Sha256";

/// Whether a paired device with this platform is a phone; the others are computers.
pub fn is_phone_platform(platform: &str) -> bool {
    matches!(
        platform.trim().to_lowercase().as_str(),
        "android" | "ios" | "iphone" | "ipad" | "mobile" | "phone"
    )
}

/// First line of the bytes hashed into the match words (legacy 11.2.1+ phones).
pub const PAIRING_WORDS_DOMAIN: &str = "ghostex-pairing-words-v1";
/// First line of the bytes hashed into the match PIN.
///
/// CDXC:Security 2026-12-26 DECISION:
/// User (W1124, Q3020, asked whether the PIN should have 4 or 8 characters): "6 chars is ok 8 is
/// overboard honestly". Supersedes the 4 characters of 2026-12-17 (Q1837); the alphabet (no
/// 0/O/1/I/L) and a pairing's 3-minute expiry, 3 attempts per 15 minutes and 15-minute lockout
/// after 3 denials or failures stay. A Ghostex from 13.7.0 until then knows 4 characters only: the side
/// that asks says it knows six (`supportsFullPin`), and the first four of the six are its PIN of
/// four, so an older app that approves still shows characters the asking screen shows too.
/// `PAIRING_WORDS` stays on the wire for backwards compatibility with older phones (11.2.1+).
pub const PAIRING_PIN_DOMAIN: &str = "ghostex-pairing-pin-v1";
/// First line of the payload a pending phone signs to read its pairing status.
pub const PAIRING_STATUS_DOMAIN: &str = "ghostex-pairing-status-v1";
/// First line of the payload a pending phone signs to take its pairing request back.
pub const PAIRING_CANCEL_DOMAIN: &str = "ghostex-pairing-cancel-v1";
/// First line of the payload a paired phone signs to renew its device token.
pub const DEVICE_TOKEN_RENEW_DOMAIN: &str = "ghostex-device-token-v1";
/// First line of [`easy_connect_client_keys_payload`].
pub const EASY_CONNECT_CLIENT_KEYS_DOMAIN: &str = "ghostex-easy-connect-client-keys-v1";

/// First line of [`phone_ask_commit_input`].
pub const PHONE_ASK_COMMIT_DOMAIN: &str = "ghostex-phone-ask-commit-v1";
/// First line of [`phone_ask_pin_input`].
pub const PHONE_ASK_PIN_DOMAIN: &str = "ghostex-phone-ask-pin-v1";

/// How many words legacy screens show.
pub const PAIRING_WORD_COUNT: usize = 3;
/// How many characters both screens show for a pairing or owner-key PIN.
pub const PAIRING_PIN_LENGTH: usize = 6;
/// How many a Ghostex from 13.7.0 until the PIN of six shows: the first ones of the same PIN.
pub const SHORT_PAIRING_PIN_LENGTH: usize = 4;
/// Unambiguous uppercase alphanumeric alphabet (31 characters, skipping `0/O/1/I/L`).
/// Never reorder or edit: the phone's copy (`apps/mobile/app/src/machines/pairingWords.ts`)
/// must match index for index.
pub const PAIRING_PIN_ALPHABET: &[u8; 31] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";

/// The bytes whose SHA-256 picks the pairing PIN:
///
/// ```text
/// ghostex-pairing-pin-v1
/// <the QR's one-time nonce, as scanned>
/// <the device's public key, base64 as sent>
/// ```
pub fn pairing_pin_input(nonce: &str, device_public_key: &str) -> Vec<u8> {
    format!("{PAIRING_PIN_DOMAIN}\n{nonce}\n{device_public_key}").into_bytes()
}

/*
CDXC:RemotePairing 2026-12-26 WHY:
A phone that asks to use all of the user's computers and the app that approves it only reach each other through a computer the phone is paired with. That computer has the phone's card, so a PIN made from the card alone let it make cards of its own until one had the same PIN. Therefore, in this order: the phone sends the hash of its card and a random value (`phone_ask_commit_input`), the app answers with a random value of its own, only then the phone says its value, and the PIN comes from all three (`phone_ask_pin_input`). Whoever changes what passes through has to settle on a card before it can know either PIN, so it has one guess for each value of the app. The app gives one value per ask and few in a while; each side takes only the first value it gets.
SEE-ALSO: apps/desktop/src/app/native_sidebar/device_checks/phone_check.rs, the phone's src/machines/phoneAsk.ts.
*/
/// The bytes whose SHA-256 (hex) the phone sends first: its random value and the text of its card.
pub fn phone_ask_commit_input(card: &str, phone_random: &str) -> Vec<u8> {
    format!("{PHONE_ASK_COMMIT_DOMAIN}\n{phone_random}\n{card}").into_bytes()
}

/// The bytes whose SHA-256 picks the PIN of that ask.
pub fn phone_ask_pin_input(card: &str, phone_random: &str, app_random: &str) -> Vec<u8> {
    format!("{PHONE_ASK_PIN_DOMAIN}\n{phone_random}\n{app_random}\n{card}").into_bytes()
}

/// Whether `value` is 32 bytes as lowercase hex: a random value or a hash of such an ask.
pub fn is_phone_ask_value(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The PIN for `digest` (SHA-256 of [`pairing_pin_input`] or
/// [`crate::approval::owner_key_pin_input`]): six consecutive big-endian `u32` slices modulo
/// [`PAIRING_PIN_ALPHABET`].len() (31), giving 887,503,681 uniform combinations with no `0/O/1/I/L`.
pub fn pairing_match_pin(digest: &[u8]) -> String {
    let mut out = String::with_capacity(PAIRING_PIN_LENGTH);
    let len = PAIRING_PIN_ALPHABET.len() as u32;
    for chunk in digest.chunks_exact(4).take(PAIRING_PIN_LENGTH) {
        let value = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        out.push(PAIRING_PIN_ALPHABET[(value % len) as usize] as char);
    }
    out
}

/// `pin` as a Ghostex that knows [`SHORT_PAIRING_PIN_LENGTH`] characters shows it.
pub fn short_pairing_pin(pin: &str) -> &str {
    pin.get(..SHORT_PAIRING_PIN_LENGTH).unwrap_or(pin)
}

/// The PIN `computed` here for a device that says which PINs it knows; `None` when it knows only
/// words.
pub fn pin_for_asker(computed: &str, supports_pin: bool, supports_full_pin: bool) -> Option<&str> {
    match (supports_full_pin, supports_pin) {
        (true, _) => Some(computed),
        (false, true) => Some(short_pairing_pin(computed)),
        (false, false) => None,
    }
}

/// Whether `theirs`, the PIN another Ghostex answered with, is the one `computed` here: whole, or
/// its first four from one that knows no more.
pub fn is_same_pin(computed: &str, theirs: &str) -> bool {
    theirs == computed || theirs == short_pairing_pin(computed)
}

/// The bytes whose SHA-256 picks the match words:
///
/// ```text
/// ghostex-pairing-words-v1
/// <the QR's one-time nonce, as scanned>
/// <the phone's device public key, base64 as sent>
/// ```
///
/// UTF-8, `\n` between lines, no trailing newline. The nonce never leaves the QR, the phone and
/// this computer, so nobody else can work out the words for a key of their own.
pub fn pairing_words_input(nonce: &str, device_public_key: &str) -> Vec<u8> {
    format!("{PAIRING_WORDS_DOMAIN}\n{nonce}\n{device_public_key}").into_bytes()
}

/// The three words for `digest` (SHA-256 of [`pairing_words_input`]): its first three bytes,
/// each an index into [`PAIRING_WORDS`].
pub fn pairing_match_words(digest: &[u8]) -> Vec<&'static str> {
    digest
        .iter()
        .take(PAIRING_WORD_COUNT)
        .map(|byte| PAIRING_WORDS[usize::from(*byte)])
        .collect()
}

/// The payload a pending phone signs with its device key to ask for its status:
/// `ghostex-pairing-status-v1\n<pendingId>\n<timestampMs>`.
pub fn pairing_status_payload(pending_id: &str, timestamp_ms: u64) -> Vec<u8> {
    format!("{PAIRING_STATUS_DOMAIN}\n{pending_id}\n{timestamp_ms}").into_bytes()
}

/// The payload a pending phone signs with its device key to take its pairing request back:
/// `ghostex-pairing-cancel-v1\n<pendingId>\n<timestampMs>`.
pub fn pairing_cancel_payload(pending_id: &str, timestamp_ms: u64) -> Vec<u8> {
    format!("{PAIRING_CANCEL_DOMAIN}\n{pending_id}\n{timestamp_ms}").into_bytes()
}

/// The payload a paired phone signs with its device key to get a fresh device token:
/// `ghostex-device-token-v1\n<deviceId>\n<timestampMs>`.
pub fn device_token_renew_payload(device_id: &str, timestamp_ms: u64) -> Vec<u8> {
    format!("{DEVICE_TOKEN_RENEW_DOMAIN}\n{device_id}\n{timestamp_ms}").into_bytes()
}

/// The payload a paired computer signs with its pairing device key to register Easy Connect client
/// keys of its own on the computer it paired with: `ghostex-easy-connect-client-keys-v1\n<device
/// public key>\n<timestampMs>` and then one `<purpose>=<client key>` line per key, sorted by purpose.
pub fn easy_connect_client_keys_payload(
    device_public_key: &str,
    timestamp_ms: u64,
    keys: &[(String, String)],
) -> Vec<u8> {
    let mut sorted: Vec<&(String, String)> = keys.iter().collect();
    sorted.sort();
    let mut payload =
        format!("{EASY_CONNECT_CLIENT_KEYS_DOMAIN}\n{device_public_key}\n{timestamp_ms}");
    for (purpose, key) in sorted {
        payload.push('\n');
        payload.push_str(purpose);
        payload.push('=');
        payload.push_str(key);
    }
    payload.into_bytes()
}

/// First line of [`server_link_payload`].
pub const SERVER_LINK_DOMAIN: &str = "ghostex-server-link-v1";

/// The payload a computer signs with its pairing device key to ask the computer it is linked to
/// (`/api/serverLink`, a server link between two gxservers, GitHub #674):
///
/// ```text
/// ghostex-server-link-v1
/// <op: grant | connectBack | unlink>
/// <the receiver's server id>
/// <the asker's server id>
/// <the asker's device public key, base64 as sent>
/// <timestampMs>
/// <rotate: 0 | 1>
/// <one line per extra field, `key=value`, sorted by key>
/// ```
///
/// The receiver's server id is signed so an ask meant for one computer can't be replayed to
/// another the asker is also linked with (both hold the same device key).
pub fn server_link_payload(
    op: &str,
    to_server_id: &str,
    from_server_id: &str,
    device_public_key: &str,
    timestamp_ms: u64,
    rotate: bool,
    extra: &[(String, String)],
) -> Vec<u8> {
    let mut sorted: Vec<&(String, String)> = extra.iter().collect();
    sorted.sort();
    let mut payload = format!(
        "{SERVER_LINK_DOMAIN}\n{op}\n{to_server_id}\n{from_server_id}\n{device_public_key}\n{timestamp_ms}\n{}",
        u8::from(rotate)
    );
    for (key, value) in sorted {
        payload.push('\n');
        payload.push_str(key);
        payload.push('=');
        payload.push_str(value);
    }
    payload.into_bytes()
}

/// The device key a phone sends with `/api/pairDevice`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceKey {
    /// [`DEVICE_KEY_ALGORITHM`].
    pub algorithm: String,
    /// The 65-byte uncompressed P-256 point, base64 standard.
    pub public_key: String,
}

/// Where a pairing stands, as `/api/pairingStatus` answers it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PairingStatus {
    /// Waiting for the owner to compare the words and approve.
    Pending,
    /// Approved: the reply carries the device id and token.
    Approved,
    /// The owner said no.
    Denied,
    /// Nobody answered in time, or the computer restarted.
    Expired,
}

/// A device waiting for approval, as `/api/pairedDevices` lists it under `pending`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingDevice {
    pub id: String,
    pub name: String,
    pub platform: String,
    /// The match PIN, as long as the device that asks shows it ([`pin_for_asker`]). Absent from
    /// older gxservers and for legacy phones that predate PIN support.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    pub words: Vec<String>,
    /// The approval request (`SensitiveAction::PairingApproveDevice`) to approve or deny.
    pub approval_id: String,
    pub requested_at_ms: u64,
    pub expires_at_ms: u64,
    /// A phone that signs in over SSH (Tailscale, the local network) and asked through that
    /// login (`/api/pairOverSsh`), not with the Show QR code.
    #[serde(default)]
    pub over_ssh: bool,
    /// Approving also installs and starts this computer's SSH server and adds the phone's key in
    /// one Windows administrator prompt (`windows_phone_ssh.rs` in gxserver). Absent from older
    /// gxservers and whenever SSH is already on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sets_up_ssh: bool,
}

/// 256 short, distinct, everyday English words: one per byte value. Never reorder or edit: the
/// phone's copy must match index for index (pinned by `words_match_the_shared_vector`).
pub const PAIRING_WORDS: [&str; 256] = [
    "acorn", "actor", "agent", "alarm", "album", "alley", "amber", "anchor", "angle", "ankle",
    "apple", "apron", "arch", "arrow", "aspen", "atlas", "attic", "autumn", "avocado", "badge",
    "bagel", "baker", "bamboo", "banana", "banjo", "barn", "basket", "beach", "beacon", "beard",
    "beaver", "bell", "berry", "bicycle", "bison", "blanket", "blossom", "boat", "bonfire", "book",
    "bottle", "bread", "brick", "bridge", "broom", "bubble", "bucket", "buffalo", "butter",
    "button", "cabin", "cactus", "camel", "camera", "candle", "canoe", "canyon", "carpet",
    "carrot", "castle", "cedar", "cello", "chair", "cherry", "chess", "chimney", "circle", "clock",
    "cloud", "clover", "cobalt", "coconut", "comet", "compass", "copper", "coral", "cotton",
    "cougar", "cradle", "crane", "crayon", "cricket", "crown", "cup", "daisy", "dancer", "desert",
    "diamond", "dolphin", "donkey", "dragon", "drum", "eagle", "easel", "echo", "elbow",
    "elephant", "elm", "ember", "engine", "falcon", "feather", "fern", "fiddle", "field", "flag",
    "flamingo", "flute", "forest", "fossil", "fountain", "fox", "garden", "garlic", "gecko",
    "ginger", "giraffe", "glacier", "globe", "goat", "grape", "guitar", "hammer", "harbor", "harp",
    "hazel", "helmet", "heron", "hill", "honey", "horizon", "hornet", "igloo", "iris", "island",
    "ivory", "jacket", "jaguar", "jasmine", "jelly", "jigsaw", "juniper", "kayak", "kettle",
    "kitten", "kiwi", "koala", "ladder", "lagoon", "lamp", "lantern", "lemon", "leopard",
    "lettuce", "lily", "lion", "lizard", "lobster", "locket", "lotus", "magnet", "mango", "maple",
    "marble", "meadow", "melon", "meteor", "mirror", "mitten", "monkey", "moose", "mosaic",
    "muffin", "mushroom", "napkin", "nectar", "needle", "nest", "nutmeg", "oasis", "ocean",
    "olive", "onion", "orange", "orbit", "orchid", "otter", "owl", "oyster", "paddle", "palace",
    "panda", "parrot", "peach", "peanut", "pearl", "pebble", "pelican", "pencil", "pepper",
    "piano", "pillow", "pine", "planet", "plum", "pocket", "pony", "poppy", "potato", "pumpkin",
    "puzzle", "quartz", "quilt", "rabbit", "radish", "rainbow", "raven", "ribbon", "river",
    "robin", "rocket", "saddle", "salmon", "sapphire", "scarf", "seagull", "shell", "silver",
    "sparrow", "spider", "spoon", "squirrel", "star", "stone", "sunset", "swan", "teapot", "tiger",
    "tomato", "tractor", "trumpet", "tulip", "turtle", "umbrella", "valley", "velvet", "violin",
    "volcano", "wagon", "walnut", "whale", "willow", "window", "wizard", "yogurt", "zebra",
];
