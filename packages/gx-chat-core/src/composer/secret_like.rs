//! Whether chat box text looks like it holds a key or token, so Send asks once more before it goes
//! into the chat and the text is kept out of the saved draft. Passwords are not recognised: they
//! look like ordinary words.
//!
//! CDXC:Secrets 2026-11-19 DECISION:
//! User: "keep the chat box usable while a secret card is open. Typed text goes to the chat as normal; the secret is only ever taken from the card's own field. If the worry is someone pasting a secret into the chat box by mistake, a warning when the text looks like a key (e.g. lin_api_…, sk-…) would cover it without blocking." The chat box no longer locks while a private secret card is open; instead text that looks like a key (a known key prefix, a private key block, or a long random-looking token) shows a quiet warning above the chat box at the first Send, and only a second Send of the same text posts it. Ordinary text is never held, and word-shaped tokens (branch names, identifiers, ARNs, paths) are ordinary text.
//!
//! CDXC:Secrets 2026-12-07 DECISION:
//! User: "also in this case it wasn't a secret it was a link so we should detect if it's a link and not hold it" (after a claude.ai artifact share link with `?sk=…` was held as a key). URLs, including their paths, userinfo, query parameters (`?sk=…`, `?token=…`) and fragments, are skipped whole before splitting on `:` and `=`, so a link never holds Send or keeps a draft off gxserver. Supersedes the 2026-11-20 link-splitting rule; keys pasted on their own (or in a local path, outside a link) are still caught.
//! SEE-ALSO: apps/desktop/src/app/native_chat/secret_send_warning.rs (desktop and web), apps/mobile/app/src/chat/rust/secretLike.ts (the phone's copy of this rule, which must decide at Send without waiting on the core), tests/fixtures/secret_like.json (the strings both copies are checked against), `draft_sync.rs` (no draft save while this matches).

/// One known key or token prefix and what follows it in a real key.
pub(crate) struct Prefix {
    pub(crate) prefix: &'static str,
    /// The shortest body, so a word such as `sk-learn` is not one.
    pub(crate) body: usize,
    /// Whether the body may hold `-` and `_` (`npm_` and `hf_` bodies are letters and digits
    /// only, so `npm_package_…` variables are not keys).
    pub(crate) separators: bool,
    /// Whether ordinary words can follow the prefix (`sk-learn-…`, `npm_package_…`), so a body
    /// made of words is not a key. A prefix only keys carry skips that test: a random body
    /// sometimes looks word-shaped, and about one key in ten was missed with it.
    pub(crate) words: bool,
}

const fn prefix(prefix: &'static str, body: usize, separators: bool, words: bool) -> Prefix {
    Prefix {
        prefix,
        body,
        separators,
        words,
    }
}

/// Known key and token prefixes. `gxs_`, `gxo_` and `gxd_` are Ghostex's own session, owner and
/// device tokens (server/src/security/session_tokens.rs, server/src/auth.rs: 32 random bytes in
/// URL-safe base64).
pub(crate) const PREFIXES: &[Prefix] = &[
    prefix("sk-ant-", 20, true, false),
    prefix("sk-proj-", 20, true, false),
    prefix("sk-", 20, true, true),
    prefix("sk_live_", 16, true, false),
    prefix("sk_test_", 16, true, false),
    prefix("rk_live_", 16, true, false),
    prefix("lin_api_", 20, true, false),
    prefix("lin_oauth_", 20, true, false),
    prefix("ghp_", 20, true, false),
    prefix("gho_", 20, true, false),
    prefix("ghu_", 20, true, false),
    prefix("ghs_", 20, true, false),
    prefix("ghr_", 20, true, false),
    prefix("github_pat_", 20, true, false),
    prefix("glpat-", 16, true, false),
    prefix("xoxb-", 10, true, false),
    prefix("xoxp-", 10, true, false),
    prefix("xoxa-", 10, true, false),
    prefix("xoxr-", 10, true, false),
    prefix("xoxs-", 10, true, false),
    prefix("xapp-", 10, true, false),
    prefix("npm_", 30, false, true),
    prefix("hf_", 30, false, false),
    prefix("AIza", 30, true, false),
    prefix("gxs_", 20, true, false),
    prefix("gxo_", 20, true, false),
    prefix("gxd_", 20, true, false),
];

/// Only a complete, known key or private key block warrants an offer on paste.
pub fn private_paste(text: &str) -> bool {
    let token = text.trim();
    (token.starts_with("-----BEGIN ") && token.contains("PRIVATE KEY-----"))
        || (token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            && (known_prefix(token) || aws_key_id(token)))
}

pub fn looks_like_secret(text: &str) -> bool {
    if text.contains("PRIVATE KEY-----") {
        return true;
    }
    tokens(text).any(|token| known_key(token) || random_token(token))
}

/// The words of `text` (`tokens`), each with whether it is a piece of a path written with spaces in
/// it. Such a piece is not judged as what is left of a key (`random_fragment`, 16 characters); a
/// whole random token (`random_token`, 32) still counts in it, as do a key's prefix and an AWS key
/// id.
///
/// A path starts at a word that starts with `/` or `~` (a word that does is never judged random
/// either) and goes on through each word one space after the last that has a `/` and a folder
/// named as a word is (`Support/ClipBook`), and ends at a file name with its extension
/// (`Chrome_19-33-36@2x.png`).
///
/// CDXC:Secrets 2026-11-20 WHY:
/// The user, of a draft holding a picture pasted from the ClipBook clipboard app ("it's wrong, it
/// doesn't hold a key or token, pls fix"): its `[Image #1](/Users/…/Application Support/ClipBook
/// Rust/attachments/04170605…4d1c/2026-11-19_Google Chrome_19-33-36@2x.png)` reference split at its
/// spaces, and the piece `Rust/attachments/04170605…/2026-11-19_Google` read as a random token: the
/// 64-character content hash made the long run and `Rust` and `Google` the upper case. The chat
/// box then held its Send and kept the draft off other devices. The Send warning is fixed by the
/// long run needing both cases (`longest_random_run`), so a whole random token still counts in a
/// path's piece: a security review found that exempting it there let a base64 key typed one space
/// after a path or link (`cat /tmp/notes <key>`) go unwarned. Only the draft's 16-character
/// fragment check skips the piece, as `2026-11-19_Google` alone is long and mixed enough to be
/// one. Every reference Ghostex writes for an attachment starts with `/` or `~` (or a drive,
/// whose `\` no key holds), so this covers them and a path the user pastes alike.
fn judged_tokens(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut in_path = false;
    let mut previous_end = 0;
    tokens(text).map(move |token| {
        // `tokens` yields slices of `text`, so a token's place is its offset in it.
        let start = token.as_ptr() as usize - text.as_ptr() as usize;
        let joined = in_path && &text[previous_end..start] == " ";
        previous_end = start + token.len();
        if token.starts_with('/') || token.starts_with('~') {
            in_path = true;
            return (token, false);
        }
        if joined && token.contains('/') && token.split('/').any(word_shaped) {
            return (token, true);
        }
        in_path = false;
        (token, joined && file_name(token))
    })
}

/// A file name ending in an extension of one to five letters and digits (`2x.png`, `notes.md`).
fn file_name(token: &str) -> bool {
    token.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty()
            && (1..=5).contains(&extension.len())
            && extension.chars().all(|c| c.is_ascii_alphanumeric())
            && extension.chars().any(|c| c.is_ascii_alphabetic())
    })
}

/// Separators that end a word outside a URL: whitespace (U+FEFF and U+0085 included, as the
/// phone's copy splits), quotes, brackets and the `=`/`:` of `KEY=value`.
pub(crate) fn is_sep(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '\u{feff}'
                | '\u{85}'
                | '"'
                | '\''
                | '`'
                | '='
                | ':'
                | ','
                | ';'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
        )
}

/// The words of `text` outside URLs, split at [`is_sep`].
///
/// URLs are skipped whole before splitting on `:` and `=`, so a link and its query parameters
/// (`?sk=…`, `?token=…`) never count as a key (CDXC:Secrets 2026-12-07). Every slice points into
/// `text`, so `mask_key_fragments` and `judged_tokens` keep exact byte offsets.
pub(crate) fn tokens(text: &str) -> impl Iterator<Item = &str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let Some(first) = rest.chars().next() else {
            break;
        };
        if is_sep(first) {
            i += first.len_utf8();
            continue;
        }
        if let Some(len) = url_prefix_len(rest) {
            i += len;
            continue;
        }
        let end = rest.find(is_sep).unwrap_or(rest.len());
        out.push(&rest[..end]);
        i += end;
    }
    out.into_iter()
}

/// If `rest` starts with a URL, its byte length; otherwise `None`.
pub(crate) fn url_prefix_len(rest: &str) -> Option<usize> {
    url_prefix_len_with(rest, true)
}

/// [`url_prefix_len`]; with `wide_cuts` false, wide punctuation never ends the link (one that
/// opens right after a quote, which runs to its closing quote as a command argument does).
pub(crate) fn url_prefix_len_with(rest: &str, wide_cuts: bool) -> Option<usize> {
    let end = url_end(rest, wide_cuts);
    (end > 0 && is_url(&rest[..end])).then_some(end)
}

/// Whether the character `c` at byte `at` of `text` is wide punctuation (`…`, `，`) that ends a
/// link, a link's secret or, in prose, a value: one the chat's bare links end at
/// (`transcript::markdown_links::ends_bare_link`), unless what follows keeps the value going
/// (`continues_value`).
///
/// CDXC:ScreenshotMode 2026-12-19 WHY: cutting at every wide mark drew `lavender` in `?token=orchid，lavender`, `PASSWORD=orchid…lavender` and `?token=abc123，étoile`, which main hid (17 Dec review of #1771 and CodeRabbit). A Chinese, Japanese or Korean sentence after a link (`?token=abc123，然后`) or a closing `…` still ends it, so the sentence stays readable.
pub(crate) fn wide_cut(text: &str, at: usize, c: char) -> bool {
    crate::transcript::markdown_links::ends_bare_link(c)
        && !continues_value(text[at + c.len_utf8()..].chars().next())
        && (c != '\u{2019}' || curly_quote_at(text.as_bytes(), at))
}

/// Whether a curly quote (`“`, `”`, `‘`, `’` and the rest of U+2018 to U+201F) starts at `at`. An
/// apostrophe between letters or digits, of any script (`orchid’spring`, `orchid’été`), is part
/// of the word.
///
/// CDXC:ScreenshotMode 2026-12-19 WHY: every curly quote ended a value, so `PASSWORD=orchid’spring` drew `’spring`, which main hid (CodeRabbit reviews of #1771).
pub(crate) fn curly_quote_at(bytes: &[u8], at: usize) -> bool {
    match bytes.get(at..at + 3) {
        Some([0xE2, 0x80, 0x99]) => {
            let before = (at.saturating_sub(4)..at)
                .find_map(|start| std::str::from_utf8(&bytes[start..at]).ok())
                .and_then(|text| text.chars().next_back());
            let after = bytes
                .get(at + 3..(at + 7).min(bytes.len()))
                .and_then(|rest| match std::str::from_utf8(rest) {
                    Ok(text) => text.chars().next(),
                    Err(error) => std::str::from_utf8(&rest[..error.valid_up_to()])
                        .ok()
                        .and_then(|text| text.chars().next()),
                });
            !(before.is_some_and(char::is_alphanumeric) && after.is_some_and(char::is_alphanumeric))
        }
        Some([0xE2, 0x80, 0x98..=0x9F]) => true,
        _ => false,
    }
}

/// Whether the character after wide punctuation keeps a value going: a letter or digit, unless it
/// starts a sentence in Chinese, Japanese or Korean, which use that punctuation (`，然后`).
pub(crate) fn continues_value(next: Option<char>) -> bool {
    next.is_some_and(|c| {
        c.is_alphanumeric()
            && !matches!(c as u32,
                0x1100..=0x11FF
                    | 0x2E80..=0x2FDF
                    | 0x3000..=0x31FF
                    | 0x3400..=0x4DBF
                    | 0x4E00..=0x9FFF
                    | 0xA960..=0xA97F
                    | 0xAC00..=0xD7FF
                    | 0xF900..=0xFAFF
                    | 0xFF66..=0xFF9F
                    | 0x20000..=0x3FFFF)
    })
}

/// Where the authority of the link `rest` starts with begins, just past its `scheme://`, read
/// from the front only (no search through the rest of the text).
pub(crate) fn authority_start(rest: &str) -> Option<usize> {
    let scheme = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        .count();
    (scheme > 0 && rest.as_bytes()[0].is_ascii_alphabetic() && rest[scheme..].starts_with("://"))
        .then_some(scheme + 3)
}

/// The last `@` of the sign-in part that starts at byte `from` of `text` (still inside a link's
/// authority), with where that part stops: at whitespace, a quote, a bracket, `<`, `>`, or the
/// `/`, `?` or `#` that ends the authority. Wide punctuation does not stop it.
pub(crate) fn sign_in_at(text: &str, from: usize) -> (usize, Option<usize>) {
    let mut last = None;
    for (index, c) in text[from..].char_indices() {
        if c.is_whitespace()
            || matches!(
                c,
                '\u{feff}'
                    | '\u{85}'
                    | '\u{2}'
                    | '\u{3}'
                    | '"'
                    | '\''
                    | '`'
                    | '<'
                    | '>'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '|'
                    | '/'
                    | '?'
                    | '#'
            )
        {
            return (from + index, last);
        }
        if c == '@' {
            last = Some(from + index);
        }
    }
    (text.len(), last)
}

/// Byte length of the URL-shaped run `rest` starts with: stops at whitespace, quotes, `<`/`>`,
/// `{`/`}`, and an unmatched `)` or `]` (so `[label](https://…)` and `[https://…]` end before
/// their closing bracket while balanced parens or an IPv6 `[::1]` stay inside the URL).
///
/// CDXC:ScreenshotMode 2026-12-19 WHY: the chat ends a bare address at wide punctuation (`…`, `，`, [`wide_cut`]), so a link's secret ends there too (`?token=abc123…`), except in its sign-in before the `@` (`https://alice:orchid，lavender@example.org/` drew `alice:orchid`, 17 Dec review of #1771) and, with `wide_cuts` off, in a link a quote opened.
fn url_end(rest: &str, wide_cuts: bool) -> usize {
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    // Past a `scheme://` and before the next `/`, `?` or `#`: an authority (the link's own, or
    // one given to a parameter, `?next=https://…`).
    let mut authority: Option<usize> = None;
    // The sign-in part read ahead from a wide punctuation mark: where it stops, its last `@`.
    let mut ahead: Option<(usize, Option<usize>)> = None;
    for (idx, c) in rest.char_indices() {
        if authority.is_some_and(|start| idx >= start) && matches!(c, '/' | '?' | '#') {
            authority = None;
        }
        if c == ':' && rest[idx..].starts_with("://") {
            authority = Some(idx + 3);
        }
        if wide_cuts && wide_cut(rest, idx, c) {
            let before_at = authority.is_some() && {
                if ahead.is_none_or(|(stop, _)| idx >= stop) {
                    ahead = Some(sign_in_at(rest, idx));
                }
                ahead.is_some_and(|(_, at)| at.is_some_and(|at| at > idx))
            };
            if !before_at {
                return idx;
            }
        }
        if c.is_whitespace()
            || matches!(
                c,
                '\u{feff}'
                    | '\u{85}'
                    | '"'
                    | '\''
                    | '`'
                    | '<'
                    | '>'
                    | '{'
                    | '}'
                    | '\u{2}'
                    | '\u{3}'
            )
        {
            return idx;
        }
        match c {
            '(' => paren_depth += 1,
            ')' => {
                if paren_depth == 0 {
                    return idx;
                }
                paren_depth -= 1;
            }
            '[' => bracket_depth += 1,
            ']' => {
                if bracket_depth == 0 {
                    return idx;
                }
                bracket_depth -= 1;
            }
            _ => {}
        }
    }
    rest.len()
}

/// Whether `candidate` is a URL: a `scheme://…` link, a `www.<domain>` link, or a bare lowercase
/// `domain[:port]/…`, `domain[:port]?…`, `localhost[:port]/…` or `localhost[:port]?…` link.
pub(crate) fn is_url(candidate: &str) -> bool {
    if let Some((scheme, after)) = candidate.split_once("://") {
        if is_url_scheme(scheme) && !after.is_empty() {
            return true;
        }
    }
    is_bare_url(candidate)
}

/// An RFC 3986 scheme (`https`, `http`, `ws`, `vscode-insiders`, …): 2 to 20 ASCII characters
/// starting with a letter, holding only letters, digits, `+`, `-` and `.`.
fn is_url_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    (2..=20).contains(&scheme.len())
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// A scheme-less link: `www.<domain>` (even bare, or with `/`, `?`, `#`, `:port`), or a lowercase
/// `<domain>` / `localhost` followed by an optional `:port` and `/` or `?`.
fn is_bare_url(candidate: &str) -> bool {
    let host_end = candidate
        .find(['/', '?', '#', ':'])
        .unwrap_or(candidate.len());
    let host = &candidate[..host_end];
    let mut tail = &candidate[host_end..];
    let www = host
        .as_bytes()
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"www."));
    let valid_host = if www {
        is_domain(&host.to_ascii_lowercase())
    } else {
        host == "localhost" || is_domain(host)
    };
    if !valid_host {
        return false;
    }
    if let Some(after_colon) = tail.strip_prefix(':') {
        let digits = after_colon.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=5).contains(&digits) {
            return false;
        }
        tail = &after_colon[digits..];
    }
    tail.starts_with('/')
        || tail.starts_with('?')
        || (www && (tail.is_empty() || tail.starts_with('#')))
}

/// A lowercase dotted domain name whose TLD is 2 to 24 ASCII letters (`claude.ai`,
/// `www.example.com`).
fn is_domain(host: &str) -> bool {
    let mut labels = host.split('.');
    let Some(first) = labels.next() else {
        return false;
    };
    let valid_label = |label: &str| {
        !label.is_empty()
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    if !valid_label(first) {
        return false;
    }
    let mut last = None;
    for label in labels {
        if !valid_label(label) {
            return false;
        }
        last = Some(label);
    }
    last.is_some_and(|tld| {
        (2..=24).contains(&tld.len()) && tld.bytes().all(|b| b.is_ascii_lowercase())
    })
}

/// A known prefix's key or an AWS key id at the start of `token` or of one of its pieces of a
/// local path (`path_pieces`). URLs are already skipped by [`tokens`].
fn known_key(token: &str) -> bool {
    path_pieces(token).any(|piece| known_prefix(piece) || aws_key_id(piece))
}

/// `token` split at `/`, `?`, `&` and `@`, where a key sits inside a local path (`~/notes/<key>`)
/// or after `@` without starting the word. URLs never reach here (CDXC:Secrets 2026-12-07).
fn path_pieces(token: &str) -> impl Iterator<Item = &str> {
    token.split(['/', '?', '&', '@'])
}

pub(crate) fn known_prefix(token: &str) -> bool {
    PREFIXES.iter().any(|known| {
        token.strip_prefix(known.prefix).is_some_and(|rest| {
            let run = body_run(rest, known.separators);
            run.len() >= known.body && mixed(run) && !(known.words && word_shaped(run))
        })
    })
}

/// The key characters `rest` starts with: letters and digits, and `-` and `_` when `separators`.
pub(crate) fn body_run(rest: &str, separators: bool) -> &str {
    let len = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || (separators && matches!(c, '_' | '-'))))
        .unwrap_or(rest.len());
    &rest[..len]
}

/// What a saved draft holds in place of anything that could be part of a key.
pub const MASK: &str = "[key removed]";

/// Whether `text` holds anything that could be part of a key: a key, or what is left of one while
/// it is deleted a character at a time (`key_fragment`). A draft is not saved to gxserver while
/// this holds (draft_sync.rs).
pub fn has_key_fragment(text: &str) -> bool {
    text.contains("PRIVATE KEY")
        || judged_tokens(text).any(|(token, path)| key_fragment(token, path))
}

/// `text` with everything that could be part of a key replaced by [`MASK`], or `None` when nothing
/// is: what this client stores as the draft, so a long message survives a restart without the key.
/// A private key block keeps its `BEGIN` and `END` lines and loses everything between them.
pub fn mask_key_fragments(text: &str) -> Option<String> {
    let (text, blocks) = mask_private_key_blocks(text);
    let mut masked = String::with_capacity(text.len());
    let mut copied = 0;
    let mut any = blocks;
    for (token, _) in judged_tokens(&text).filter(|(token, path)| key_fragment(token, *path)) {
        // `tokens` yields slices of `text`, so a token's place is its offset in it.
        let start = token.as_ptr() as usize - text.as_ptr() as usize;
        masked.push_str(&text[copied..start]);
        masked.push_str(MASK);
        copied = start + token.len();
        any = true;
    }
    any.then(|| {
        masked.push_str(&text[copied..]);
        masked
    })
}

/// `text` with the body of every private key block (from the end of its `-----BEGIN … PRIVATE
/// KEY-----` line to the start of its `-----END` line, or to the end of the text while the block
/// is still being pasted) replaced by [`MASK`], and whether there was one.
fn mask_private_key_blocks(text: &str) -> (String, bool) {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut found = false;
    while let Some(begin) = rest.find("-----BEGIN") {
        let header_end = rest[begin..]
            .find('\n')
            .map_or(rest.len(), |offset| begin + offset);
        if !rest[begin..header_end].contains("PRIVATE KEY") {
            out.push_str(&rest[..header_end]);
            rest = &rest[header_end..];
            continue;
        }
        found = true;
        out.push_str(&rest[..header_end]);
        let body = &rest[header_end..];
        match body.find("-----END") {
            Some(end) => {
                out.push_str("\n");
                out.push_str(MASK);
                out.push_str("\n");
                rest = &body[end..];
            }
            None => {
                out.push_str("\n");
                out.push_str(MASK);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    (out, found)
}

/// A key, or a piece of one left while it is deleted: a known prefix with at least 8 mixed key
/// characters after it (a body of words is not one, after a prefix ordinary words can follow),
/// `AKIA`/`ASIA` with at least 8 capitals or digits, or a random run of 16 characters or more.
/// Ordinary words, links and paths stay out (`not_a_fragment` in the fixture); a piece of a path
/// with spaces in it (`path`, `judged_tokens`) is not judged as a random fragment.
fn key_fragment(token: &str, path: bool) -> bool {
    if known_key(token) || random_token(token) {
        return true;
    }
    let prefixed = path_pieces(token).any(|piece| {
        PREFIXES.iter().any(|known| {
            piece.strip_prefix(known.prefix).is_some_and(|rest| {
                let run = body_run(rest, known.separators);
                run.len() >= 8 && mixed(run) && !(known.words && word_shaped(run))
            })
        })
    });
    let aws = path_pieces(token).any(|piece| {
        ["AKIA", "ASIA"].iter().any(|prefix| {
            piece.strip_prefix(prefix).is_some_and(|rest| {
                rest.chars()
                    .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                    .count()
                    >= 8
            })
        })
    });
    prefixed || aws || (!path && random_fragment(token))
}

/// What is left of a random token being deleted: 16 characters or more of key characters with
/// upper case, lower case and a digit, and not made of words. Links and paths are not: like
/// `random_token`, nothing with `//` or starting with `/` or `~`, and a run of 16 or more between
/// its `/` and `.` separators (`longest_random_run`).
fn random_fragment(token: &str) -> bool {
    let token = token.trim_end_matches(['.', '!', '?']);
    let longest_run = longest_random_run(token);
    token.len() >= 16
        && !token.contains("//")
        && !token.starts_with('/')
        && !token.starts_with('~')
        && longest_run >= 16
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '/' | '.'))
        && token.chars().any(|c| c.is_ascii_uppercase())
        && token.chars().any(|c| c.is_ascii_lowercase())
        && token.chars().any(|c| c.is_ascii_digit())
        && !word_shaped_from(token, 3)
}

/// Digits, or both upper and lower case: what a random body has and a word does not.
pub(crate) fn mixed(run: &str) -> bool {
    run.chars().any(|c| c.is_ascii_digit())
        || (run.chars().any(|c| c.is_ascii_uppercase())
            && run.chars().any(|c| c.is_ascii_lowercase()))
}

/// An AWS access key id: `AKIA` or `ASIA` and 16 upper-case letters or digits.
pub(crate) fn aws_key_id(token: &str) -> bool {
    ["AKIA", "ASIA"].iter().any(|prefix| {
        token.strip_prefix(prefix).is_some_and(|rest| {
            rest.len() >= 16
                && rest
                    .chars()
                    .take(16)
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        })
    })
}

/// A long run of letters, digits and `_-+/.` with upper case, lower case and digits mixed, little
/// repetition, and not made of words. Hex (commit ids, hashes, UUIDs) has one case only, even
/// inside a path, and paths have a `/` between words, so neither counts.
pub(crate) fn random_token(token: &str) -> bool {
    let token = token.trim_end_matches(['.', '!', '?']);
    if token.chars().count() < 32
        || token.contains("//")
        || token.starts_with('/')
        || token.starts_with('~')
        || !token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '/' | '.'))
    {
        return false;
    }
    let upper = token.chars().filter(char::is_ascii_uppercase).count();
    let lower = token.chars().filter(char::is_ascii_lowercase).count();
    let digits = token.chars().filter(char::is_ascii_digit).count();
    // A path or dotted name: words between separators, not one random run.
    let longest_run = longest_random_run(token);
    upper >= 2
        && lower >= 2
        && digits >= 1
        && longest_run >= 24
        && entropy(token) >= 4.0
        && !word_shaped(token)
}

/// The length of the longest run of `token` between its `/` and `.` separators that has both upper
/// and lower case, as a random run has. Hex has one case only, so a content hash or commit id in a
/// path (`attachments/04170605…/Shot.png`) is not the long run, whatever case the folder names
/// around it are written in (CDXC:Secrets 2026-11-20 at `judged_tokens`).
///
/// A `/` splits the run only when one of the word's pieces between `/` is word-shaped, as a path's
/// folder is: standard base64 has `/` among its characters, and a 40-character key cut at it fell
/// under 24 and was missed about one time in six (security review, 2026-11-20).
fn longest_random_run(token: &str) -> usize {
    let path = token.split('/').any(word_shaped);
    token
        .split(|c: char| c == '.' || (path && c == '/'))
        .filter(|run| {
            run.chars().any(|c| c.is_ascii_uppercase())
                && run.chars().any(|c| c.is_ascii_lowercase())
        })
        .map(str::len)
        .max()
        .unwrap_or_default()
}

/// Whether at least half of `token`'s letters and digits sit in words: runs of four or more
/// letters written as a word is (`some`, `Branch`), split where camelCase starts a new word.
/// Random keys have few such runs; branch names, identifiers and ARNs are mostly words.
pub(crate) fn word_shaped(token: &str) -> bool {
    word_shaped_from(token, 4)
}

/// `word_shaped` counting words of `shortest` letters or more: a piece of a key is judged with
/// three-letter words too (`fix-tab-key-bug`), as only drafts hang on it.
fn word_shaped_from(token: &str, shortest: usize) -> bool {
    let alphanumeric = token.chars().filter(char::is_ascii_alphanumeric).count();
    if alphanumeric == 0 {
        return false;
    }
    let in_words: usize = token
        .split(|c: char| !c.is_ascii_alphabetic())
        .flat_map(camel_words)
        .filter(|word| word.len() >= shortest && word_cased(word))
        .map(str::len)
        .sum();
    in_words * 2 >= alphanumeric
}

/// A run of ASCII letters split where a new camelCase word starts: before an upper-case letter
/// that follows a lower-case one, and before the last of several upper-case letters when a
/// lower-case one follows it (`HTTPServer` is `HTTP` and `Server`).
fn camel_words(run: &str) -> Vec<&str> {
    let bytes = run.as_bytes();
    let mut words = Vec::new();
    let mut start = 0;
    for i in 1..bytes.len() {
        let (before, at) = (bytes[i - 1], bytes[i]);
        let after = bytes.get(i + 1).copied();
        let lower_to_upper = before.is_ascii_lowercase() && at.is_ascii_uppercase();
        let acronym_end = before.is_ascii_uppercase()
            && at.is_ascii_uppercase()
            && after.is_some_and(|c| c.is_ascii_lowercase());
        if lower_to_upper || acronym_end {
            words.push(&run[start..i]);
            start = i;
        }
    }
    if start < run.len() {
        words.push(&run[start..]);
    }
    words
}

/// Written as a word is: all lower case, or one capital and then lower case; and pronounceable,
/// with a vowel and no four consonants in a row, which a run of random letters often is not.
fn word_cased(word: &str) -> bool {
    let mut chars = word.chars();
    let first = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    if !(first && chars.all(|c| c.is_ascii_lowercase())) {
        return false;
    }
    let vowel = |c: char| matches!(c.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u' | 'y');
    let mut consonants = 0;
    for c in word.chars() {
        consonants = if vowel(c) { 0 } else { consonants + 1 };
        if consonants >= 4 {
            return false;
        }
    }
    word.chars().any(vowel)
}

/// Shannon entropy of `token`'s characters, in bits per character.
fn entropy(token: &str) -> f64 {
    let mut counts = std::collections::HashMap::new();
    for c in token.chars() {
        *counts.entry(c).or_insert(0usize) += 1;
    }
    let len = token.chars().count() as f64;
    counts
        .values()
        .map(|count| {
            let p = *count as f64 / len;
            -p * p.log2()
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    /// The strings both copies of the rule are checked against; the phone's copy reads the same
    /// file (`tests/secret_like_phone_copy.test.ts`). A `{}` in a string splits a token so no
    /// whole one is written in the file.
    const FIXTURE: &str = include_str!("../../tests/fixtures/secret_like.json");

    fn fixture() -> Value {
        serde_json::from_str(FIXTURE).expect("fixture is JSON")
    }

    #[test]
    fn fixture_strings() {
        let fixture = fixture();
        for (key, expected) in [
            ("flagged", true),
            ("ordinary", false),
            ("not_a_fragment", false),
        ] {
            for text in fixture[key].as_array().expect("a list") {
                let text = text.as_str().expect("a string").replace("{}", "");
                assert_eq!(super::looks_like_secret(&text), expected, "{key}: {text:?}");
            }
        }
        // Draft text that is not even a piece of a key is saved as written.
        for key in ["ordinary", "not_a_fragment"] {
            for text in fixture[key].as_array().expect("a list") {
                let text = text.as_str().expect("a string").replace("{}", "");
                assert!(
                    !super::has_key_fragment(&text),
                    "{key} is a fragment: {text:?}"
                );
                assert_eq!(
                    super::mask_key_fragments(&text),
                    None,
                    "{key} masked: {text:?}"
                );
            }
        }
    }

    fn xorshift(state: &mut u32) -> u32 {
        let mut x = *state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *state = x;
        x
    }

    /// Random keys of each real format, built at test time (`generated` in the fixture): every
    /// one is flagged.
    #[test]
    fn generated_keys() {
        let fixture = fixture();
        let generated = &fixture["generated"];
        let mut state = generated["seed"].as_u64().expect("a seed") as u32;
        let count = generated["count"].as_u64().expect("a count");
        for format in generated["formats"].as_array().expect("formats") {
            for _ in 0..count {
                let mut key = String::new();
                for part in format.as_array().expect("parts") {
                    match part {
                        Value::String(literal) => key.push_str(&literal.replace("{}", "")),
                        part => {
                            let alphabet: Vec<char> = generated["alphabets"]
                                [part[0].as_str().expect("an alphabet")]
                            .as_str()
                            .expect("letters")
                            .chars()
                            .collect();
                            for _ in 0..part[1].as_u64().expect("a length") {
                                let index = xorshift(&mut state) as usize % alphabet.len();
                                key.push(alphabet[index]);
                            }
                        }
                    }
                }
                assert!(
                    super::looks_like_secret(&key),
                    "missed a generated key: {key}"
                );
            }
        }
    }
}
