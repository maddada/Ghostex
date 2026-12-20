//! Finding what to mask: the broad screen level of the one detector.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY:
//! One detector, two levels. The Send warning (`composer/secret_like.rs`) stays careful: only keys hold Send, and links, emails and IPs never do. The screen mask reuses its key rules and adds emails, IPv4 and IPv6, JWTs, `NAME=value` secrets, secret link parameters (only the value, never the link), `Bearer` tokens and the values Ghostex knows. A wrong hit on screen costs a few dots, a missed one leaks on stream, so this level leans broad. It is a hand-written scanner with no regular-expression engine, because terminals run it on every changed line.
//! SEE-ALSO: composer/secret_like.rs (the Send level and the shared key rules), apps/desktop/src/terminal_element.rs (terminal lines), transcript/presentation.rs (chat).

use std::ops::Range;

use super::known::{with_known_values, KnownKind, KnownValue};
use super::shell::{escaped, Kind as ShellKind, Part, Shell};
use super::span::{merge, MaskKind, MaskSpan};
use crate::composer::secret_like;

/// Where a code span (or a code block) opens and closes in the text the chat's Markdown reader
/// hands the detector (`screen_mask/markup.rs`): a value starting at the open runs to the close,
/// and nothing else crosses either.
pub(crate) const CODE_OPEN: u8 = 0x02;
pub(crate) const CODE_CLOSE: u8 = 0x03;

/// What to mask in `text`, with the values registered by [`super::set_known_values`].
pub fn screen_spans(text: &str) -> Vec<MaskSpan> {
    if text.is_empty() {
        return Vec::new();
    }
    // The clip reads cut-off text again under the same lock, so it runs after this read ends.
    let spans = with_known_values(|known| spans_with(text, known, true, &[]));
    super::markup::plain_spans(text, spans)
}

/// What to mask in `text`, with `known` as the private values, each mask held to one word as
/// prose reads it (`markup.rs` `shell_words`), as every other masking path is.
pub fn screen_spans_with(text: &str, known: &[KnownValue]) -> Vec<MaskSpan> {
    super::markup::plain_spans(text, spans_with(text, known, true, &[]))
}

/// What to mask in a reading of Markdown, unmerged, so each mask is clipped on its own before
/// they are joined (`markup.rs` `shell_words`): with `values`, `name=value` secrets too, and
/// `runnable` (ranges of `text`, in order) holding text a shell runs (shell fences, inline code, a
/// shell card's command), where shell-only rules apply (`API_KEY= curl …` assigns nothing).
pub(crate) fn reading_spans(text: &str, values: bool, runnable: &[Range<usize>]) -> Vec<MaskSpan> {
    if text.is_empty() {
        return Vec::new();
    }
    with_known_values(|known| spans_with(text, known, values, runnable))
}

/// What to mask in `url`, read whole as one link's address (an explicit `<https://…>` link,
/// which runs to its `>` whatever it holds).
pub(crate) fn link_spans(url: &str) -> Vec<MaskSpan> {
    let mut spans = Vec::new();
    if secret_like::is_url(url) {
        url_spans(0, url, &mut spans);
    }
    merge(spans)
}

/// What to mask in `text` that is a token on its own (keys, emails, IPs, links' secrets, known
/// values), without reading any `name=value`: for text whose runs were joined across Markdown
/// structure, where a value must not be read over a code span's end (`screen_mask/markup.rs`).
pub(crate) fn token_spans(text: &str) -> Vec<MaskSpan> {
    if text.is_empty() {
        return Vec::new();
    }
    with_known_values(|known| merge(spans_with(text, known, false, &[])))
}

fn spans_with(
    text: &str,
    known: &[KnownValue],
    values: bool,
    runnable: &[Range<usize>],
) -> Vec<MaskSpan> {
    let mut spans = Vec::new();
    private_key_blocks(text, &mut spans);
    known_values(text, known, &mut spans);
    // Runnable text as bash reads it, for every reader of it.
    let shells: Vec<Shell> = runnable
        .iter()
        .map(|range| Shell::new(text.as_bytes(), range.clone()))
        .collect();
    if values {
        bearer_tokens(text, &mut spans);
        secret_assignments(text, runnable, &shells, &mut spans);
    }
    for shell in &shells {
        shell_link_values(text.as_bytes(), shell, &mut spans);
    }
    let mut covered = 0;
    for (start, chunk, quoted) in chunks(text) {
        chunk_spans(start, chunk, quoted, &mut spans);
        if start >= covered {
            covered = query_value_tail(text, start, chunk, quoted, &mut spans).unwrap_or(covered);
        }
    }
    spans
}

/// A link that a chunk separator (`;`, `,`, `(`) cut: every secret query parameter from the
/// chunk's query (or the link's first `?` or `#` after the cut) to the link's end, each value to
/// its `&` or `#`. Returns where the link ends, so a chunk inside it is not scanned for this again.
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: chunks end at `;` and `,`, so `?token=abc;d123`, `?token=abc.,d123`, the `&sig=` or `&code=` after such a cut and `/callback;v=1?code=…` were drawn (phone and desktop reviews). Joining chunks inside links instead hid the second link's IP in `https://example.org/;https://10.20.30.40/` and rescanned the text once per `;`. The link ends before trailing sentence punctuation, so `….` keeps its period readable and outside the link.
/// Masks the value of the query `pair` starting at byte `at` when its name is secret. A secret
/// value keeps its `;` (`token=abc123;def456`); a pair whose name is not secret may hold the next
/// pair after a `;` (`mode=login;code=abc123`), which is read the same way.
fn secret_pairs(pair: &str, mut at: usize, spans: &mut Vec<MaskSpan>) {
    let mut rest = pair;
    loop {
        let Some(equals) = rest.find('=') else {
            return;
        };
        // A `;` before the `=` starts the pair: its name is after the last one.
        let name = &rest[rest[..equals].rfind(';').map_or(0, |at| at + 1)..equals];
        let value = &rest[equals + 1..];
        if !value.is_empty() && secret_parameter(name) {
            spans.push(MaskSpan::new(
                at + equals + 1,
                at + rest.len(),
                0,
                MaskKind::Value,
            ));
            return;
        }
        let Some(next) = value.find(';') else {
            return;
        };
        let skip = equals + 1 + next + 1;
        at += skip;
        rest = &rest[skip..];
    }
}

fn query_value_tail(
    text: &str,
    start: usize,
    chunk: &str,
    quoted: bool,
    spans: &mut Vec<MaskSpan>,
) -> Option<usize> {
    // A link given to a name or option is read from its scheme, so its code after the cut is still
    // found (`URL=https://example.org/callback;v=1?code=abc123`).
    let (start, chunk) = match embedded_url_start(chunk) {
        Some(scheme) => (start + scheme, &chunk[scheme..]),
        None => (start, chunk),
    };
    if secret_like::url_prefix_len_with(chunk, !quoted) != Some(chunk.len()) {
        return None;
    }
    let bytes = text.as_bytes();
    // The chunk dropped its trailing sentence punctuation: the cut comes after it.
    let mut end = start + chunk.len();
    while matches!(
        bytes.get(end),
        Some(b'.' | b':' | b'!' | b'?' | b'*' | b'_')
    ) {
        end += 1;
    }
    if !matches!(bytes.get(end), Some(b';' | b',' | b'(')) {
        return None;
    }
    let mut depth = 0usize;
    let link_end = end
        + text[end..]
            .char_indices()
            .find(|&(offset, c)| {
                // An unmatched `)` or `]` ends the link, as `url_prefix_len` reads it.
                let stop = c.is_whitespace()
                    || matches!(
                        c,
                        '"' | '\'' | '`' | '<' | '>' | '{' | '}' | '|' | '\u{2}' | '\u{3}'
                    )
                    || (!quoted && secret_like::wide_cut(text, end + offset, c))
                    || (matches!(c, ')' | ']') && depth == 0);
                match c {
                    '(' | '[' => depth += 1,
                    ')' | ']' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                stop
            })
            .map_or(text.len() - end, |(offset, _)| offset);
    // Only what follows the cut is trimmed: when that is all sentence punctuation
    // (`https://a.org/x.; next`), the separator ended the sentence, not a link, so nothing was cut.
    let after_cut =
        text[end..link_end].trim_end_matches(['.', ',', ':', ';', '!', '?', '*', '_', '~']);
    if after_cut.is_empty() {
        return None;
    }
    let link_end = end + after_cut.len();
    // Every pair from the chunk's last one (or the link's first after the cut) to the link's end.
    // The chunk's last pair: after its last `?`, `&` or `#`, also a query nested in a parameter
    // (`?redirect=/login?token=abc123;def456`).
    let mut offset = match chunk.find(['?', '#']) {
        Some(_) => start + chunk.rfind(['?', '&', '#']).map_or(0, |at| at + 1),
        None => match text[end..link_end].find(['?', '#']) {
            Some(query) => end + query + 1,
            None => return Some(link_end),
        },
    };
    for pair in text[offset..link_end].split(['&', '#', '?']) {
        secret_pairs(pair, offset, spans);
        offset += pair.len() + 1;
    }
    Some(link_end)
}

/// Bytes that end a chunk: whitespace, quotes and brackets. `@ . : / = ? &` stay inside, so an
/// email, an address with its port and a link are judged whole.
fn chunk_sep(c: char) -> bool {
    c.is_whitespace()
        || crate::transcript::markdown_links::ends_bare_link(c)
        || matches!(
            c,
            '\u{feff}'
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
                | ','
                | ';'
                | '|'
                | '•'
        )
}

/// The chunks of `text` with their byte offsets, trailing sentence punctuation dropped, and
/// whether each is a link that opens right after an ASCII quote (then wide punctuation is part of
/// it, as in a quoted command argument).
///
/// CDXC:ScreenshotMode 2026-12-19 WHY: wide punctuation (`…`, `，`) ends a chunk as it ends the chat's bare links, but cutting a link's sign-in there drew its password (`https://alice:orchid，lavender@example.org/`) and cutting a quoted link drew the rest of its token (`curl 'https://example.org/?token=orchid，lavender'`), both hidden on main (17 Dec review of #1771). Neither is cut now.
fn chunks(text: &str) -> impl Iterator<Item = (usize, &str, bool)> {
    let mut out = Vec::new();
    let mut start = None;
    // Inside a link's bracketed IPv6 host (`https://[2001:db8::1]/?code=…`), which a bracket
    // would otherwise cut from its link.
    let mut host = false;
    // The open chunk: a link a quote opened, where its authority starts while the chunk is still
    // in it, and the sign-in part read ahead from a wide punctuation mark (where it stops, its
    // last `@`).
    let mut quoted = false;
    let mut authority: Option<usize> = None;
    let mut ahead: Option<(usize, Option<usize>)> = None;
    for (index, c) in text.char_indices() {
        if host && !c.is_whitespace() {
            host = c != ']';
            continue;
        }
        host = false;
        if c == '[' && start.is_some() && text[..index].ends_with("://") {
            host = true;
            continue;
        }
        if authority.is_some_and(|from| index >= from) && matches!(c, '/' | '?' | '#') {
            authority = None;
        }
        // Every link in the chunk has its sign-in, a link given to a name or a parameter too
        // (`URL=https://…`, `?next=https://…`).
        if c == ':' && start.is_some() && text[index..].starts_with("://") {
            authority = Some(index + 3);
        }
        if chunk_sep(c) {
            let wide = !c.is_whitespace() && crate::transcript::markdown_links::ends_bare_link(c);
            // Wide punctuation with a letter or digit right after it is inside the word.
            if start.is_some() && wide && !secret_like::wide_cut(text, index, c) {
                continue;
            }
            if start.is_some() && wide {
                if quoted {
                    continue;
                }
                if authority.is_some() {
                    if ahead.is_none_or(|(stop, _)| index >= stop) {
                        ahead = Some(secret_like::sign_in_at(text, index));
                    }
                    if ahead.is_some_and(|(_, at)| at.is_some_and(|at| at > index)) {
                        continue;
                    }
                }
            }
            if let Some(begin) = start.take() {
                out.push((begin, &text[begin..index], quoted));
            }
        } else if start.is_none() {
            start = Some(index);
            authority = None;
            quoted = index > 0
                && matches!(text.as_bytes()[index - 1], b'"' | b'\'')
                && secret_like::authority_start(&text[index..]).is_some();
            ahead = None;
        }
    }
    if let Some(begin) = start {
        out.push((begin, &text[begin..], quoted));
    }
    out.into_iter().filter_map(|(start, chunk, quoted)| {
        let trimmed = chunk.trim_end_matches(['.', ':', '!', '?', '*', '_', '~']);
        (!trimmed.is_empty()).then_some((start, trimmed, quoted))
    })
}

fn chunk_spans(start: usize, chunk: &str, quoted: bool, spans: &mut Vec<MaskSpan>) {
    if secret_like::url_prefix_len_with(chunk, !quoted).is_some_and(|len| len == chunk.len()) {
        url_spans(start, chunk, spans);
        return;
    }
    // A link given to a name or option (`URL=https://…`, `--url=https://…`) is read as a link from
    // its scheme: its query is the link's, not a `name=value` of the text around it.
    if let Some(scheme) = embedded_url_start(chunk) {
        if secret_like::url_prefix_len(&chunk[scheme..])
            .is_some_and(|len| len == chunk.len() - scheme)
        {
            url_spans(start + scheme, &chunk[scheme..], spans);
            return;
        }
    }
    // Every `@`: `@bot:alice@example.com` holds its address after the first one.
    for (at, _) in chunk.match_indices('@') {
        address_spans(start, chunk, at, spans);
    }
    ip_spans(start, chunk, spans);
    jwt_spans(start, chunk, spans);
    key_spans(start, chunk, spans);
}

/// Where a link starts after `=` or `:` inside a chunk (`URL=https://…`): its scheme's first
/// letter, or `None`.
fn embedded_url_start(chunk: &str) -> Option<usize> {
    let marker = chunk.find("://")?;
    let scheme = chunk[..marker]
        .bytes()
        .rposition(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')))
        .map_or(0, |at| at + 1);
    (scheme > 0 && scheme < marker && matches!(chunk.as_bytes()[scheme - 1], b'=' | b':'))
        .then_some(scheme)
}

/// A link: the password of `user:pass@host`, an IP host, and the values of secret parameters.
/// The rest of the link stays readable (CDXC:Secrets 2026-12-07: links are never keys).
fn url_spans(start: usize, url: &str, spans: &mut Vec<MaskSpan>) {
    let authority_end = authority_spans(start, url, spans);
    // An email, a JWT or a key with a known prefix in the path (`/users/alice@example.com`), also
    // in a link inside a parameter. Other ids in a path stay, so the link still reads as the link
    // it is.
    let path = &url[authority_end..];
    for (at, _) in path.match_indices('@') {
        address_spans(start + authority_end, path, at, spans);
    }
    jwt_spans(start + authority_end, path, spans);
    let mut piece_start = 0;
    for piece in path.split(['/', '?', '&', '=', '#', ';']) {
        if let Some(keep) = known_prefix_len(piece) {
            let end = piece_start + keep + secret_like::body_run(&piece[keep..], true).len();
            spans.push(MaskSpan::new(
                start + authority_end + piece_start,
                start + authority_end + end,
                keep,
                MaskKind::Key,
            ));
        }
        piece_start += piece.len() + 1;
    }
    let Some(query) = url.find(['?', '#']) else {
        return;
    };
    // An address in the query (`&ip=10.20.30.40`).
    ip_spans(start + query + 1, &url[query + 1..], spans);
    // The query's pairs, in one pass: `?`, `&`, `#` and `;` each start one, so a query nested in
    // a parameter is read too (`?redirect=/login?token=…`, `?redirect=https://b.org/?token=…`),
    // and a link inside a parameter gives its sign-in and host. A secret value runs to its `&`,
    // `#` or `;`.
    //
    // CDXC:ScreenshotMode 2026-12-17 WHY: reading a nested link again for each parameter that held one overflowed the stack on `?a=` ten thousand times over and took seconds on long chains (twelfth review), so nothing here recurses or rereads: every byte of the query is read once.
    let mut at = query + 1;
    while at < url.len() {
        let pair_end = url[at..]
            .find(['?', '&', '#', ';'])
            .map_or(url.len(), |len| at + len);
        let Some((name, value)) = url[at..pair_end].split_once('=') else {
            at = pair_end + 1;
            continue;
        };
        let from = at + name.len() + 1;
        if secret_parameter(name) {
            let to = url[from..]
                .find(['&', '#', ';'])
                .map_or(url.len(), |len| from + len);
            if to > from {
                spans.push(MaskSpan::new(start + from, start + to, 0, MaskKind::Value));
            }
            at = to + 1;
            continue;
        }
        if value.contains("://") {
            authority_spans(start + from, value, spans);
        }
        at = pair_end + 1;
    }
}

/// A link's sign-in (`user:password@`, both masked) and IP host. Returns where its authority
/// ends.
fn authority_spans(start: usize, url: &str, spans: &mut Vec<MaskSpan>) -> usize {
    let after_scheme = url.find("://").map(|index| index + 3).unwrap_or(0);
    let authority_end = url[after_scheme..]
        .find(['/', '?', '#'])
        .map(|index| after_scheme + index)
        .unwrap_or(url.len());
    let authority = &url[after_scheme..authority_end];
    let host_start = match authority.rfind('@') {
        Some(at) => {
            spans.push(MaskSpan::new(
                start + after_scheme,
                start + after_scheme + at,
                0,
                MaskKind::Value,
            ));
            after_scheme + at + 1
        }
        None => after_scheme,
    };
    ip_spans(start + host_start, &url[host_start..authority_end], spans);
    authority_end
}

/// Link parameters whose value is a credential.
fn secret_parameter(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(
        name.as_str(),
        "sk" | "key"
            | "code"
            | "sig"
            | "signature"
            | "auth"
            | "pass"
            | "pwd"
            | "otp"
            | "ticket"
            | "x-amz-signature"
            | "x-amz-credential"
            | "x-amz-security-token"
    ) || name_parts(&name).iter().any(|part| secret_part(part))
}

/// `local@domain` (an email) or `user@host` (an SSH target) inside a chunk. `git@…`, `pkg@1.2.3`
/// and `@scope/name` are not addresses.
fn address_spans(start: usize, chunk: &str, at: usize, spans: &mut Vec<MaskSpan>) {
    let local_ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-');
    let local_start = chunk[..at]
        .char_indices()
        .rev()
        .find(|(_, c)| !local_ok(*c))
        .map(|(index, c)| index + c.len_utf8())
        .unwrap_or(0);
    let local = &chunk[local_start..at];
    if local.is_empty() || local == "git" || local.starts_with('.') {
        return;
    }
    let rest = &chunk[at + 1..];
    let domain_len = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-')))
        .unwrap_or(rest.len());
    let domain = rest[..domain_len].trim_end_matches(['.', '-']);
    if domain.is_empty() || !domain.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        return;
    }
    let dots = domain.matches('.').count();
    let numeric = domain.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    // `pkg@1.2.3` is a version; `user@10.0.0.4` is an address.
    if numeric && dots != 3 {
        return;
    }
    let kind = if dots > 0 && !numeric {
        MaskKind::Email
    } else {
        MaskKind::Target
    };
    spans.push(MaskSpan::new(
        start + local_start,
        start + at + 1 + domain.len(),
        0,
        kind,
    ));
}

/// IPv4 and IPv6 addresses inside a chunk. Loopback and `0.0.0.0` stay readable, as does a
/// dotted run that is part of a longer one (`1.2.3.4.5`, a version).
fn ip_spans(start: usize, chunk: &str, spans: &mut Vec<MaskSpan>) {
    let bytes = chunk.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit()
            || (index > 0 && (bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'.'))
        {
            index += 1;
            continue;
        }
        if let Some(len) = ipv4_len(&chunk[index..]) {
            let address = &chunk[index..index + len];
            if !address.starts_with("127.") && address != "0.0.0.0" {
                spans.push(MaskSpan::new(
                    start + index,
                    start + index + len,
                    0,
                    MaskKind::Ipv4,
                ));
            }
            index += len;
            continue;
        }
        index += 1;
    }
    ipv6_spans(start, chunk, spans);
}

/// The length of the dotted quad `rest` starts with, when it is one and nothing dotted follows.
fn ipv4_len(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut index = 0;
    for part in 0..4 {
        let digits = bytes[index..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if !(1..=3).contains(&digits) {
            return None;
        }
        let value: u32 = rest[index..index + digits].parse().ok()?;
        if value > 255 {
            return None;
        }
        index += digits;
        if part < 3 {
            if bytes.get(index) != Some(&b'.') {
                return None;
            }
            index += 1;
        }
    }
    let next = bytes.get(index);
    let continues = next.is_some_and(|b| b.is_ascii_alphanumeric())
        || (next == Some(&b'.') && bytes.get(index + 1).is_some_and(u8::is_ascii_digit));
    (!continues).then_some(index)
}

/// IPv6 addresses: runs of hex groups split by `:` with eight groups, or a `::` and at least
/// three groups, holding a digit (so `Foo::new` and `a::b` are code, not addresses). `::1` stays.
fn ipv6_spans(start: usize, chunk: &str, spans: &mut Vec<MaskSpan>) {
    let ipv6_char = |c: char| c.is_ascii_hexdigit() || c == ':';
    let mut index = 0;
    while index < chunk.len() {
        let Some(offset) = chunk[index..].find(ipv6_char) else {
            break;
        };
        let begin = index + offset;
        let len = chunk[begin..]
            .find(|c: char| !ipv6_char(c) && c != '.')
            .unwrap_or(chunk.len() - begin);
        let run = chunk[begin..begin + len].trim_end_matches([':', '.']);
        index = begin + len.max(1);
        let before_ok = begin == 0
            || !chunk[..begin]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        if !before_ok || run.len() < 6 {
            continue;
        }
        let groups: Vec<&str> = run.split(':').collect();
        let filled = groups.iter().filter(|group| !group.is_empty()).count();
        let double = run.contains("::");
        let shaped = groups.iter().all(|group| {
            group.len() <= 4 && group.chars().all(|c| c.is_ascii_hexdigit())
                || group.contains('.') && ipv4_len(group) == Some(group.len())
        });
        let enough = (groups.len() == 8 && filled == 8) || (double && filled >= 3);
        let digit = run.bytes().any(|b| b.is_ascii_digit());
        if shaped && enough && digit && !run.contains(":::") {
            spans.push(MaskSpan::new(
                start + begin,
                start + begin + run.len(),
                0,
                MaskKind::Ipv6,
            ));
        }
    }
}

/// `eyJ<header>.<payload>.<signature>`, at the start of the chunk or after `=` or `:`.
fn jwt_spans(start: usize, chunk: &str, spans: &mut Vec<MaskSpan>) {
    let mut search = 0;
    while let Some(offset) = chunk[search..].find("eyJ") {
        let begin = search + offset;
        search = begin + 3;
        if begin > 0 && !matches!(chunk.as_bytes()[begin - 1], b'=' | b':' | b'/') {
            continue;
        }
        let base64url = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        let len = chunk[begin..]
            .find(|c: char| !base64url(c))
            .unwrap_or(chunk.len() - begin);
        // A sentence's full stop after the signature is not part of it.
        let len = chunk[begin..begin + len].trim_end_matches('.').len();
        let token = &chunk[begin..begin + len];
        let parts: Vec<&str> = token.split('.').collect();
        if parts.len() == 3 && parts[0].len() >= 10 && parts[1].len() >= 4 {
            spans.push(MaskSpan::new(
                start + begin,
                start + begin + len,
                3,
                MaskKind::Jwt,
            ));
        }
    }
}

/// Keys by the Send warning's rules: a known prefix (kept readable), an AWS key id, a long random
/// token, or a piece of a local path that is one.
fn key_spans(start: usize, chunk: &str, spans: &mut Vec<MaskSpan>) {
    for token in secret_like::tokens(chunk) {
        let token_start = token.as_ptr() as usize - chunk.as_ptr() as usize;
        let mut piece_start = 0;
        let mut found = false;
        for piece in token.split(['/', '?', '&', '@']) {
            if let Some(keep) = known_prefix_len(piece) {
                let end = piece_start + keep + secret_like::body_run(&piece[keep..], true).len();
                spans.push(MaskSpan::new(
                    start + token_start + piece_start,
                    start + token_start + end,
                    keep,
                    MaskKind::Key,
                ));
                found = true;
            } else if secret_like::aws_key_id(piece) {
                spans.push(MaskSpan::new(
                    start + token_start + piece_start,
                    start + token_start + piece_start + piece.len(),
                    4,
                    MaskKind::Key,
                ));
                found = true;
            }
            piece_start += piece.len() + 1;
        }
        if !found && secret_like::random_token(token) {
            spans.push(MaskSpan::new(
                start + token_start,
                start + token_start + token.len(),
                0,
                MaskKind::Key,
            ));
        }
    }
}

/// The length of the known key prefix `piece` starts with, when the rest is a key's body.
fn known_prefix_len(piece: &str) -> Option<usize> {
    secret_like::known_prefix(piece)
        .then(|| {
            secret_like::PREFIXES
                .iter()
                .filter(|known| piece.starts_with(known.prefix))
                .map(|known| known.prefix.len())
                .max()
        })
        .flatten()
}

/// The body of each `-----BEGIN … PRIVATE KEY-----` block, to its `-----END` line or the end.
fn private_key_blocks(text: &str, spans: &mut Vec<MaskSpan>) {
    let mut search = 0;
    while let Some(offset) = text[search..].find("PRIVATE KEY-----") {
        let header_end = search + offset + "PRIVATE KEY-----".len();
        // A block's own `-----END … PRIVATE KEY-----` line starts nothing: read as a header, it
        // hid all the text after the block.
        let marker = text[..search + offset]
            .rfind("-----")
            .map_or(0, |at| at + 5);
        if text[marker..search + offset].starts_with("END") {
            search = header_end;
            continue;
        }
        let end = text[header_end..]
            .find("-----END")
            .map(|index| header_end + index)
            .unwrap_or(text.len());
        spans.push(MaskSpan::new(header_end, end, 0, MaskKind::PrivateKey));
        search = end.max(header_end);
        if search >= text.len() {
            break;
        }
        search += 1;
        while !text.is_char_boundary(search) {
            search += 1;
        }
    }
}

/// Each registered value wherever it shows: a word-bounded, case-insensitive match, and the home
/// folder at the start of a path (`/home/me/…`, not `/home/meg`).
fn known_values(text: &str, known: &[KnownValue], spans: &mut Vec<MaskSpan>) {
    if known.is_empty() {
        return;
    }
    let lower = text.to_ascii_lowercase();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    for value in known {
        let needle = value.text.to_ascii_lowercase();
        for (index, _) in lower.match_indices(&needle) {
            let end = index + needle.len();
            let before = text[..index].chars().next_back();
            let after = text[end..].chars().next();
            match value.kind {
                KnownKind::Value => {
                    let edge_word =
                        |edge: Option<char>, inner: Option<char>| word(edge) && word(inner);
                    if edge_word(before, needle.chars().next())
                        || edge_word(after, needle.chars().next_back())
                    {
                        continue;
                    }
                    spans.push(MaskSpan::new(index, end, 0, MaskKind::Known));
                }
                KnownKind::HomeFolder => {
                    if word(after) || after == Some('-') || after == Some('.') {
                        continue;
                    }
                    let keep = value.text.trim_end_matches(['/', '\\']).rfind(['/', '\\']);
                    spans.push(MaskSpan::new(
                        index,
                        end,
                        keep.map(|keep| keep + 1).unwrap_or(0),
                        MaskKind::HomeFolder,
                    ));
                }
            }
        }
    }
}

/// `Bearer <token>` and `Basic <credentials>`, as headers and curl lines print them.
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: a token needed twelve characters and a digit, only one space could follow the scheme, `~` was no token character and a sentence's full stop joined it, so `Authorization: Bearer abcdefghijklmnop`, `Bearer  abc123456789xyz`, `Bearer abc123456789~xyz` and short tokens showed (desktop and phone reviews). On an `Authorization` header line any token of three characters is the credential; elsewhere `Bearer`/`Basic` need a digit and six characters and `token` twelve, so prose (`Bearer authentication`, `token 5`) stays readable.
fn bearer_tokens(text: &str, spans: &mut Vec<MaskSpan>) {
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let headers: Vec<usize> = lower
        .match_indices("authorization")
        .map(|(at, _)| at)
        .collect();
    let lines: Vec<usize> = lower.match_indices('\n').map(|(at, _)| at).collect();
    for scheme in ["bearer ", "basic ", "token "] {
        for (index, _) in lower.match_indices(scheme) {
            if index > 0
                && text[..index]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric())
            {
                continue;
            }
            // A token may follow more spaces, and sit in a code span or quotes
            // (`Bearer `abc123…``).
            let mut from = index + scheme.len();
            while matches!(bytes.get(from), Some(b' ' | b'\t')) {
                from += 1;
            }
            if matches!(bytes.get(from), Some(&CODE_OPEN | b'"' | b'\'')) {
                from += 1;
            }
            let len = text[from..]
                .find(|c: char| {
                    c.is_whitespace()
                        || matches!(c, '"' | '\'' | '`' | ',' | ';' | '\u{2}' | '\u{3}')
                })
                .unwrap_or(text.len() - from);
            // A sentence's full stop is not part of it (`Bearer abcdefghijklmnop. Then retry.`).
            let len = text[from..from + len]
                .trim_end_matches(['.', ',', ':', '!', '?'])
                .len();
            let token = &text[from..from + len];
            let line_start = lines[..lines.partition_point(|at| *at < index)]
                .last()
                .map_or(0, |at| at + 1);
            let header = scheme != "token "
                && headers[..headers.partition_point(|at| *at < index)]
                    .last()
                    .is_some_and(|at| *at >= line_start);
            // On an `Authorization` line any token after the scheme is the credential; elsewhere
            // it needs a digit, and after `token` twelve characters (`token 5` is prose).
            let long = if scheme == "token " { 12 } else { 6 };
            let tokenish = token.len() >= if header { 3 } else { long }
                && token.chars().all(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(c, '-' | '_' | '.' | '~' | '/' | '+' | '=')
                })
                && (header || token.bytes().any(|b| b.is_ascii_digit()));
            if tokenish {
                spans.push(MaskSpan::new(from, from + len, 0, MaskKind::Value));
            }
        }
    }
}

/// The value of `NAME=value`, `NAME: value`, `"name": "value"` and `--name value` when the name
/// sounds like a secret (`API_KEY`, `password`, `clientSecret`, `GITHUB_TOKEN`). Placeholders,
/// variables, types and code (`$TOKEN`, `<key>`, `string`, `getToken()`) stay readable.
fn secret_assignments(
    text: &str,
    runnable: &[Range<usize>],
    shells: &[Shell],
    spans: &mut Vec<MaskSpan>,
) {
    let bytes = text.as_bytes();
    let ident = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.');
    // CDXC:ScreenshotMode 2026-12-17 WHY: a name had to start after a byte that is not part of a name, and `-` is one, so the `--name` branches below never ran and `--password=abc123`, `--password abc123` and `--token value` stayed readable (phone review). A name may also start right after a `--` that itself starts a word, as the phone's `screenSpans.ts` rule does.
    let flag_start =
        |at: usize| at >= 2 && &bytes[at - 2..at] == b"--" && (at == 2 || !ident(bytes[at - 3]));
    let mut index = 0;
    // Kept up to date as names are found left to right: whether the name sits inside a code span
    // or block (between `CODE_OPEN` and `CODE_CLOSE`), and which quotes are open on its line.
    let mut scanned = 0;
    let mut context = Context::default();
    let mut query_word: Option<QueryWord> = None;
    while index < bytes.len() {
        if !(bytes[index].is_ascii_alphabetic() || bytes[index] == b'_')
            || (index > 0 && ident(bytes[index - 1]) && !flag_start(index))
        {
            index += 1;
            continue;
        }
        let name_start = index;
        context.read(bytes, scanned, name_start);
        scanned = name_start;
        while index < bytes.len() && ident(bytes[index]) {
            index += 1;
        }
        // A name ends in a letter, digit or `_`: `Use --token. Then retry.` ends a sentence.
        while index > name_start && matches!(bytes[index - 1], b'.' | b'-') {
            index -= 1;
        }
        let name = &text[name_start..index];
        // Compared as bytes: a multi-byte character (`│`, `—`) can end right before the name.
        let flag = name_start >= 2 && &bytes[name_start - 2..name_start] == b"--";
        let secret = if flag {
            secret_flag(name)
        } else {
            secret_name(name)
        };
        if name.len() > 64 || !secret {
            continue;
        }
        // A link's query parameter is read by the link's rules (`url_spans`: each value to its
        // `&` or `#`), so `?token=abc123&force#confirm` keeps `&force#confirm`.
        // Only after a query's `?` or `&` (never `&&`, which starts the next command:
        // `https://a.org/&&API_KEY=abc123`).
        let query_mark = name_start > 0
            && (bytes[name_start - 1] == b'?'
                || (bytes[name_start - 1] == b'&'
                    && (name_start < 2 || bytes[name_start - 2] != b'&')));
        if query_mark {
            // The word read so far is kept, so a link with many parameters is read once instead
            // of back to its start for each one.
            let boundary = |b: &u8| {
                b.is_ascii_whitespace() || matches!(*b, b'"' | b'\'' | b'<' | b'(' | CODE_OPEN)
            };
            let word = match query_word {
                Some(word) if !bytes[word.read..name_start].iter().any(boundary) => word,
                _ => {
                    let start = bytes[..name_start]
                        .iter()
                        .rposition(boundary)
                        .map_or(0, |at| at + 1);
                    QueryWord {
                        read: start,
                        start,
                        scheme: None,
                        query: false,
                    }
                }
            };
            query_word = Some(word.read_to(bytes, name_start));
            if query_word.is_some_and(|word| word.query) {
                continue;
            }
        }
        let runnable_at = runnable.partition_point(|range| range.end <= name_start);
        let runnable_here = runnable
            .get(runnable_at)
            .is_some_and(|range| range.start <= name_start);
        // In an unquoted shell word, the value is the word's literal text after the separator.
        if runnable_here
            && shell_assignment(
                bytes,
                &shells[runnable_at],
                name_start,
                index,
                flag,
                name,
                spans,
            )
        {
            continue;
        }
        let mut cursor = index;
        let after_spaces = |mut at: usize| {
            while matches!(bytes.get(at), Some(b' ' | b'\t')) {
                at += 1;
            }
            at
        };
        // The quote or code span closing a quoted name (`"password":`, `` `API_KEY` = ``). A
        // flag's value never comes from another code span (`` `--password` `echo ok` `` are two
        // commands, `` `--token` instead `` is prose), unless `=` joins them into one word as
        // drawn (`` `--token`=`abc123` ``).
        let closer = matches!(bytes.get(cursor), Some(b'"' | b'\'' | b'`' | &CODE_CLOSE));
        if closer
            && (!flag || (bytes[cursor] == CODE_CLOSE && bytes.get(cursor + 1) == Some(&b'=')))
        {
            cursor += 1;
        }
        cursor = after_spaces(cursor);
        // A line continuation between the name and its `=` joins them, as the shell does
        // (`export API_KEY\↵=abc123`). Chat Markdown draws that backslash as a line break, so in
        // prose a line break right before the `=` joins them too.
        if !flag {
            let breaks: &[&[u8]] = if context.in_code {
                &[b"\\\n", b"\\\r\n"]
            } else {
                &[b"\\\n", b"\\\r\n", b"\n", b"\r\n"]
            };
            if let Some(joined) = breaks.iter().find(|joined| {
                bytes[cursor..].starts_with(joined)
                    && bytes.get(cursor + joined.len()) == Some(&b'=')
            }) {
                cursor += joined.len();
            }
        }
        let colon = bytes.get(cursor) == Some(&b':');
        let spaced = match bytes.get(cursor) {
            Some(b'=') if bytes.get(cursor + 1) != Some(&b'=') => false,
            Some(b':') if bytes.get(cursor + 1) != Some(&b':') => false,
            Some(b' ') | Some(b'\t') if flag => true,
            _ if flag && cursor > index => true,
            _ => continue,
        };
        if !spaced {
            // In text a shell runs, an empty assignment (`API_KEY= curl …`, `API_KEY=` at a
            // line's end, also in a shell body: `sh -c 'API_KEY= ./deploy'`) has no value: the
            // next word is the command it runs. Elsewhere (`password= secret123` in a config file
            // or a sentence, or quoted data: `echo 'password= secret123' > .env`) the value
            // follows.
            if runnable_here
                && (context.enclosing().is_none() || context.body)
                && bytes[cursor] == b'='
                && bytes[cursor - 1] != b' '
                && bytes[cursor - 1] != b'\t'
                && bytes.get(cursor + 1).is_none_or(u8::is_ascii_whitespace)
            {
                continue;
            }
            cursor += 1;
        }
        // In code a line continuation right after `=` joins the next line's word to the value
        // (`export API_KEY=\↵abc123`); with a space after it, the assignment is empty.
        if !spaced && context.in_code && bytes[cursor..].starts_with(b"\\\n") {
            match bytes.get(cursor + 2) {
                Some(next) if !next.is_ascii_whitespace() => cursor += 2,
                _ => continue,
            }
        }
        // The value after a code span that holds the name: right after it (`` `API_KEY=`abc123 ``)
        // or, after a label's `:`, past a space (`` `Password:` abc123 ``). An assignment's
        // code span followed by a space ends it (`` `export API_KEY=` to clear the key ``).
        if bytes.get(cursor) == Some(&CODE_CLOSE)
            && (colon
                || bytes
                    .get(cursor + 1)
                    .is_some_and(|next| !next.is_ascii_whitespace()))
        {
            cursor += 1;
        }
        cursor = after_spaces(cursor);
        // A flag's value continued on the next line (`--password \↵  abc123`).
        while spaced && bytes[cursor..].starts_with(b"\\\n") {
            cursor = after_spaces(cursor + 2);
        }
        // A flag's value is the argument after it, never the next flag (`--password --token
        // abc123`): that flag is read as a name of its own. `-abc123` is a value.
        if spaced && bytes[cursor..].starts_with(b"--") {
            continue;
        }
        let mut quotes = context;
        quotes.read(bytes, name_start, cursor);
        let in_code = context.in_code;
        // The shell's word rules hold in code; prose quotes and punctuates around a value, also a
        // flag's (`"… --password abc123","next":…` on a quote's second line).
        let shell = bytes.get(cursor) == Some(&CODE_OPEN) || in_code;
        let quote = bytes
            .get(cursor)
            .copied()
            .filter(|byte| matches!(*byte, b'"' | b'\'' | b'`' | CODE_OPEN));
        let word = Word {
            flag,
            shell,
            enclosing: quotes.enclosing(),
            multiline: in_code,
        };
        // The quote the name sits inside, closing right after the separator, ends an empty
        // assignment (`sh -c "export API_KEY=" && pwd`, `title="API_KEY="`).
        if word.enclosing.is_some() && bytes.get(cursor).copied() == word.enclosing {
            continue;
        }
        // A backtick starting a value in code is a command substitution (`API_KEY=`cat key``).
        if in_code && bytes.get(cursor) == Some(&b'`') {
            continue;
        }
        // An empty value (`API_KEY=""`), a quote that closes something before the name
        // (`…API_KEY=","next":…`), or a code span holding a command rather than a value
        // (`` API_KEY=` && pwd` ``): no value, and nothing after it is masked.
        if let (Some(&first), Some(&second)) = (bytes.get(cursor), bytes.get(cursor + 1)) {
            let quote = matches!(first, b'"' | b'\'');
            // A quoted part with no letter or digit (of any script) in it before such
            // punctuation closes something earlier (`","`); `';abc123'` and `";日本語"` are values.
            let closes_earlier = quote
                && matches!(second, b',' | b';' | b'}' | b')' | b']')
                && quote_end(bytes, cursor + 1, first, in_code).is_none_or(|close| {
                    !text[cursor + 1..close].chars().any(char::is_alphanumeric)
                });
            if (quote && second == first)
                || closes_earlier
                || (first == CODE_OPEN
                    && (second.is_ascii_whitespace()
                        || matches!(second, b';' | b'|' | b'&' | b',' | b')' | b']' | b'}')))
            {
                continue;
            }
        }
        let (value_start, value_end, end) = shell_value(bytes, cursor, word);
        let value = &text[value_start..value_end];
        let readable = flag
            && quote.is_none()
            && readable_argument(name, value, spaced && !in_code, &bytes[end..]);
        // A number is a secret after a name that ends in a secret word (`PIN`-like `password:
        // 12345`), not after one that only holds one (`token_count: 500`).
        let number = !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
        if !readable
            && !(number && !secret_flag(name))
            && secret_value(value, flag || quote.is_some(), quote)
        {
            // In prose a command substitution the value starts with stays drawn, as in code, and
            // the literal after it is the mask (`API_KEY=$(cat k)••••••••`): a mask holds one word.
            let mut mask_start = value_start;
            while !in_code && bytes[mask_start..value_end].starts_with(b"$(") {
                match prose_substitution_end(bytes, mask_start).filter(|end| *end < value_end) {
                    Some(end) => mask_start = end,
                    None => break,
                }
            }
            spans.push(MaskSpan::new(mask_start, value_end, 0, MaskKind::Value));
            // CDXC:ScreenshotMode 2026-12-17 WHY: rule 0 cuts every substitution out of a mask, so names inside one are read on their own; skipping past the value hid nothing of `export TOKEN="$(API_KEY="abc123" ./deploy)"` (random run).
            index = if in_code && (value.contains("$(") || value.contains('`')) {
                value_start
            } else {
                end
            };
        }
    }
}

/// The word before a query's `?` or `&` name, read so far: whether it is a link already in its
/// query, whose parameters the link's rules read (`url_spans`).
#[derive(Clone, Copy)]
struct QueryWord {
    start: usize,
    read: usize,
    /// Where its first `://` starts.
    scheme: Option<usize>,
    /// Whether a `?` or `#` follows that `://`.
    query: bool,
}

impl QueryWord {
    fn read_to(mut self, bytes: &[u8], end: usize) -> Self {
        if self.scheme.is_none() {
            // A `://` may straddle what was read before.
            let from = self.read.saturating_sub(2).max(self.start);
            self.scheme = bytes[from..end]
                .windows(3)
                .position(|window| window == b"://")
                .map(|at| from + at);
        }
        // Bytes before `read` were looked at already (and a `://` found now straddling it holds
        // no `?` or `#`).
        if let (Some(scheme), false) = (self.scheme, self.query) {
            self.query = bytes[scheme.max(self.read)..end]
                .iter()
                .any(|b| matches!(b, b'?' | b'#'));
        }
        self.read = end;
        self
    }
}

/// A secret's value in an unquoted shell word of runnable text, read with the shell tokenizer
/// (`shell.rs`): after `NAME=` or `--name=`, the rest of that word; after `--name` or `NAME:` ending
/// a word, the next word of its command. The value is every literal part of that word (unquoted,
/// quoted, escaped, a parameter), never a command substitution, which runs. Returns whether the
/// name was such a word's (whether a mask was found or not); a name inside quotes is quoted data,
/// read as before.
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: the value reader found a value's end with rules of its own and kept disagreeing with bash: a quoted `)` inside `$(…)` ended it early and hid `--force` while showing `xyz456` (`"abc123$(./deploy --format '%s)' --force)xyz456"`), and literal parts after a substitution showed (`"$(cat "my key")xyz456"`, `` `cat key`xyz456 ``, `$(cat key)"xyz456"`) (thirteenth review). Reading the word the tokenizer gives makes every part agree with bash. A value that is only substitutions and parameters, or one followed by a path (`$HOME/t`, `$(cat t)/x`), is a placeholder; a word right before `(` is a call (`TOKEN=getToken()`).
fn shell_assignment(
    bytes: &[u8],
    shell: &Shell,
    name_start: usize,
    name_end: usize,
    flag: bool,
    name: &str,
    spans: &mut Vec<MaskSpan>,
) -> bool {
    let Some(word) = shell.word_at(name_start) else {
        return false;
    };
    let Some(part) = shell
        .parts_of(word)
        .iter()
        .find(|part| part.range.start <= name_start && name_start < part.range.end)
    else {
        return false;
    };
    if part.kind != ShellKind::Plain || name_end > part.range.end {
        return false;
    }
    // A value that would start past the code span the name is in (`` `API_KEY=`abc123 ``,
    // `` `--token`=`abc123` ``, `` `Password:` abc123 ``) is read as before, across the span's end.
    let past_code = |at: usize| matches!(bytes.get(at), None | Some(&CODE_CLOSE));
    let (value_word, from) = match bytes.get(name_end) {
        Some(b'=') if bytes.get(name_end + 1) != Some(&b'=') && name_end < part.range.end => {
            if past_code(name_end + 1) {
                return false;
            }
            (word, name_end + 1)
        }
        Some(b':') if !flag && name_end < part.range.end => {
            if name_end + 1 < word.range.end {
                (word, name_end + 1)
            } else {
                match shell.next_word(word) {
                    Some(next) => (next, next.range.start),
                    None if past_code(name_end + 1) => return false,
                    None => return true,
                }
            }
        }
        _ if flag && name_end == word.range.end => match shell.next_word(word) {
            Some(next) => (next, next.range.start),
            None if past_code(name_end) => return false,
            None => return true,
        },
        _ => return false,
    };
    let parts: Vec<Part> = shell
        .parts_of(value_word)
        .iter()
        .filter(|part| part.range.end > from)
        .map(|part| Part {
            range: part.range.start.max(from)..part.range.end,
            kind: part.kind,
        })
        .collect();
    // An empty assignment: the next word is the command it runs (`API_KEY= ./deploy`).
    if parts.is_empty() {
        return true;
    }
    // A quote that never closes is no shell word bash would read (it is a syntax error): the value
    // is read as before, which stops at that quote.
    if parts.iter().any(|part| {
        part.kind == ShellKind::Mark && shell.unclosed.binary_search(&part.range.start).is_ok()
    }) {
        return false;
    }
    let literal_kind = |kind: ShellKind| {
        matches!(
            kind,
            ShellKind::Plain | ShellKind::Single | ShellKind::Double | ShellKind::Escape
        )
    };
    let Some(first_text) = parts.iter().position(|part| literal_kind(part.kind)) else {
        // Only variables and what commands print: a placeholder.
        return true;
    };
    // A flag's value is never the next flag (`--password --token abc123`).
    if from == value_word.range.start && bytes[from..].starts_with(b"--") {
        return true;
    }
    // A variable followed by a path or punctuation (`$HOME/t`, `$(cat t)/x`, `${T}.`). A `.`, `:`
    // or `,` with a letter or digit right after it starts literal text of the value
    // (`$(cat k).abc123`, [`placeholder_end`]).
    let first = parts.iter().position(|part| part.kind != ShellKind::Mark);
    if first.is_some_and(|first| {
        first < first_text
            && matches!(parts[first].kind, ShellKind::Sub(_) | ShellKind::Param)
            && placeholder_end(bytes, parts[first_text].range.start)
    }) {
        return true;
    }
    // A call (`TOKEN=getToken()`).
    if !flag && bytes.get(value_word.range.end) == Some(&b'(') {
        return true;
    }
    let mut literal = Vec::new();
    for part in &parts {
        if literal_kind(part.kind) || part.kind == ShellKind::Param {
            literal.extend_from_slice(&bytes[part.range.clone()]);
        }
    }
    let literal = String::from_utf8_lossy(&literal);
    let quote = match parts[first_text].kind {
        ShellKind::Single => Some(b'\''),
        ShellKind::Double => Some(b'"'),
        _ => None,
    };
    let readable = flag
        && quote.is_none()
        && readable_argument(name, &literal, false, &bytes[value_word.range.end..]);
    let number = !literal.is_empty() && literal.bytes().all(|b| b.is_ascii_digit());
    if readable
        || (number && !secret_flag(name))
        || !secret_value(&literal, flag || quote.is_some(), quote)
    {
        return true;
    }
    for piece in value_pieces(bytes, &parts) {
        spans.push(MaskSpan::new(piece.start, piece.end, 0, MaskKind::Value));
    }
    true
}

/// The masks of a value made of `parts` of one shell word: the whole value (the inside of one
/// quoted string), or, when a substitution, a line continuation or a hard boundary (`;`, `&`, `|`,
/// `<`, `>`, a line end, also quoted or escaped) cuts it, every literal piece between them, its
/// quote marks left drawn (`"••••••••$(date)••••••••"`, `'••••••••↵••••••••'`).
fn value_pieces(bytes: &[u8], parts: &[Part]) -> Vec<Range<usize>> {
    let operator = |b: u8| matches!(b, b';' | b'&' | b'|' | b'<' | b'>' | b'\n' | b'\r');
    // A curly quote is text to a shell, but it closes the prose around a command, so it ends a
    // value (`“API_KEY=abc123”`), unless it is an apostrophe inside a word.
    let curly = |at: usize| secret_like::curly_quote_at(bytes, at);
    let split = parts.iter().any(|part| match part.kind {
        ShellKind::Sub(_) | ShellKind::Continuation => true,
        ShellKind::Param => bytes[part.range.clone()]
            .iter()
            .any(|b| b.is_ascii_whitespace() || *b == b'\\'),
        ShellKind::Plain => part.range.clone().any(curly),
        ShellKind::Single | ShellKind::Double => {
            bytes[part.range.clone()].iter().any(|b| operator(*b)) || part.range.clone().any(curly)
        }
        ShellKind::Escape => operator(bytes[escaped(bytes, &part.range).start]),
        _ => false,
    });
    if !split {
        let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
            return Vec::new();
        };
        let one_quote = parts.len() >= 3
            && first.kind == ShellKind::Mark
            && last.kind == ShellKind::Mark
            && first.range.len() == 1
            && last.range.len() == 1
            && bytes[first.range.start] == bytes[last.range.start]
            && parts[1..parts.len() - 1]
                .iter()
                .all(|part| part.kind != ShellKind::Mark);
        if one_quote {
            return vec![first.range.end..last.range.start];
        }
        let start = first.range.start;
        let mut end = last.range.end;
        // A sentence's punctuation after an unquoted value (`--token abc123.`).
        if last.kind == ShellKind::Plain {
            while end > start + 1 && matches!(bytes[end - 1], b'.' | b',' | b':' | b'!' | b'?') {
                end -= 1;
            }
        }
        return vec![start..end];
    }
    let mut pieces: Vec<Range<usize>> = Vec::new();
    let mut current: Option<Range<usize>> = None;
    let flush = |current: &mut Option<Range<usize>>, pieces: &mut Vec<Range<usize>>| {
        if let Some(piece) = current.take() {
            let slice = &bytes[piece.clone()];
            if let (Some(start), Some(end)) = (
                slice.iter().position(|b| !b.is_ascii_whitespace()),
                slice.iter().rposition(|b| !b.is_ascii_whitespace()),
            ) {
                pieces.push(piece.start + start..piece.start + end + 1);
            }
        }
    };
    let extend = |current: &mut Option<Range<usize>>,
                  pieces: &mut Vec<Range<usize>>,
                  range: Range<usize>| {
        match current {
            Some(piece) if piece.end == range.start => piece.end = range.end,
            _ => {
                flush(current, pieces);
                *current = Some(range);
            }
        }
    };
    for part in parts {
        match part.kind {
            ShellKind::Plain | ShellKind::Single | ShellKind::Double => {
                let mut at = part.range.start;
                while at < part.range.end {
                    if curly(at) {
                        flush(&mut current, &mut pieces);
                        at += 3;
                        continue;
                    }
                    if operator(bytes[at]) {
                        flush(&mut current, &mut pieces);
                    } else {
                        extend(&mut current, &mut pieces, at..at + 1);
                    }
                    at += 1;
                }
            }
            ShellKind::Escape => {
                if operator(bytes[escaped(bytes, &part.range).start]) {
                    flush(&mut current, &mut pieces);
                } else {
                    extend(&mut current, &mut pieces, part.range.clone());
                }
            }
            // A parameter holding a blank or a line end (`$[1 + 2]`, `$abc\↵def`) is cut like a
            // substitution.
            ShellKind::Param
                if !bytes[part.range.clone()]
                    .iter()
                    .any(|b| b.is_ascii_whitespace() || *b == b'\\') =>
            {
                extend(&mut current, &mut pieces, part.range.clone())
            }
            _ => flush(&mut current, &mut pieces),
        }
    }
    flush(&mut current, &mut pieces);
    pieces
}

/// A secret query parameter's value in a link inside one shell word of runnable text, read with
/// the shell tokenizer: from `=` to the next literal `&` or `#` in the word, through quotes and
/// substitutions, so a quoted `;` belongs to the value (`"https://a.org/?token=abc123;def456&…"`)
/// and a literal after a substitution is the value's (`?token=$(cat key)xyz456`). The masks are
/// its literal pieces (`value_pieces`).
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: the link reader cut a quoted link at `;` and at a substitution, so `?token=abc123;def456&force=true` and `?token=$(cat key)xyz456` in a quoted `curl` link showed their second piece (thirteenth review).
fn shell_link_values(bytes: &[u8], shell: &Shell, spans: &mut Vec<MaskSpan>) {
    enum Item {
        Byte(Range<usize>, u8),
        Var(Range<usize>),
        Cut,
    }
    for word in &shell.words {
        if shell.levels[word.level].data
            || !bytes[word.range.clone()].windows(3).any(|w| w == b"://")
            || shell.handed(word)
        {
            continue;
        }
        let mut items: Vec<Item> = Vec::new();
        for part in shell.parts_of(word) {
            match part.kind {
                ShellKind::Plain | ShellKind::Single | ShellKind::Double => {
                    // One item per character, so a piece never ends inside one.
                    let mut at = part.range.start;
                    while at < part.range.end {
                        let mut end = at + 1;
                        while end < part.range.end && (bytes[end] & 0xC0) == 0x80 {
                            end += 1;
                        }
                        items.push(Item::Byte(at..end, bytes[at]));
                        at = end;
                    }
                }
                ShellKind::Escape => {
                    let char = escaped(bytes, &part.range);
                    items.push(Item::Byte(part.range.clone(), bytes[char.start]));
                }
                ShellKind::Param
                    if !bytes[part.range.clone()]
                        .iter()
                        .any(|b| b.is_ascii_whitespace() || *b == b'\\') =>
                {
                    items.push(Item::Var(part.range.clone()))
                }
                ShellKind::Param => items.push(Item::Cut),
                ShellKind::Mark => {}
                ShellKind::Sub(_) | ShellKind::Continuation => items.push(Item::Cut),
            }
        }
        let byte = |at: usize| match items.get(at) {
            Some(Item::Byte(_, b)) => Some(*b),
            _ => None,
        };
        let Some(scheme) = (0..items.len()).find(|&at| {
            byte(at) == Some(b':') && byte(at + 1) == Some(b'/') && byte(at + 2) == Some(b'/')
        }) else {
            continue;
        };
        let Some(query) = (scheme..items.len()).find(|&at| matches!(byte(at), Some(b'?' | b'#')))
        else {
            continue;
        };
        let mut at = query + 1;
        while at < items.len() {
            let name_start = at;
            while byte(at)
                .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            {
                at += 1;
            }
            let name: Vec<u8> = (name_start..at).filter_map(byte).collect();
            if at > name_start && byte(at) == Some(b'=') {
                at += 1;
                let value_start = at;
                let secret = secret_parameter(&String::from_utf8_lossy(&name));
                // A link holds no blank, also inside quotes: it ends there. A secret value keeps
                // its `;` (`token=abc123;def456`); after another pair, a `;` may start the next one
                // (`mode=login;code=abc123`), as `secret_pairs` reads it.
                let stops: &[u8] = if secret {
                    b"&# \t\n\r<>"
                } else {
                    b"?&#; \t\n\r<>"
                };
                while at < items.len() && !byte(at).is_some_and(|b| stops.contains(&b)) {
                    at += 1;
                }
                // Past a blank, `<` or `>` the link has ended: no pair after it is its own.
                let ended =
                    byte(at).is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'<' | b'>'));
                if secret {
                    let value = &items[value_start..at];
                    let text_at = value.iter().position(|item| matches!(item, Item::Byte(..)));
                    let path = text_at.is_some_and(|text_at| {
                        text_at > 0 && matches!(value[text_at], Item::Byte(_, b'/'))
                    });
                    if text_at.is_some() && !path {
                        let mut parts = Vec::new();
                        for item in value {
                            match item {
                                Item::Byte(range, _) | Item::Var(range) => parts.push(Part {
                                    range: range.clone(),
                                    kind: ShellKind::Plain,
                                }),
                                Item::Cut => parts.push(Part {
                                    range: 0..0,
                                    kind: ShellKind::Continuation,
                                }),
                            }
                        }
                        // Always cut: a piece per run of literal text.
                        parts.push(Part {
                            range: 0..0,
                            kind: ShellKind::Continuation,
                        });
                        for piece in value_pieces(bytes, &parts) {
                            spans.push(MaskSpan::new(piece.start, piece.end, 0, MaskKind::Value));
                        }
                    }
                }
                if ended {
                    break;
                }
            } else {
                while at < items.len() && !byte(at).is_some_and(|b| b"?&#".contains(&b)) {
                    at += 1;
                }
            }
            at += 1;
        }
    }
}

/// Where a name sits: inside code or not, and the quotes open on its line before it.
#[derive(Clone, Copy, Default)]
struct Context {
    in_code: bool,
    double: bool,
    single: bool,
    escaped: bool,
    /// In a `#` comment in code, to its line's end: quotes there open nothing.
    comment: bool,
    /// The open quote holds a command an inner shell runs (`sh -c '…'`, `markup::shell_body`).
    body: bool,
    /// The inner shell's quote open inside such a body (`sh -c 'bash -c "…"'`).
    inner: Option<u8>,
    /// The open single quote is a word holding a space, which another program may run
    /// (`ssh host '…'`, as `markup::Words` reads it): its substitutions run, though its own text
    /// is data.
    may_run: bool,
    /// Inside a command substitution: the parentheses open in it, whether a backtick opened it,
    /// where its `$(` was, and the quote state around it, restored when it ends.
    parens: u16,
    tick: bool,
    opener: usize,
    depth: usize,
    levels: [Level; SUBSTITUTION_LEVELS],
}

/// How deep the quote state follows command substitutions inside each other.
const SUBSTITUTION_LEVELS: usize = 8;

/// The quote state around a command substitution.
#[derive(Clone, Copy, Default)]
struct Level {
    double: bool,
    single: bool,
    body: bool,
    may_run: bool,
    inner: Option<u8>,
    parens: u16,
    tick: bool,
}

impl Context {
    /// A command substitution starts: its command has quotes of its own, and an empty assignment
    /// in it runs the next word (`echo "$(API_KEY= ./deploy)"`, ``echo "`API_KEY= ./deploy`"``).
    fn open_substitution(&mut self, tick: bool) {
        if self.depth == SUBSTITUTION_LEVELS {
            return;
        }
        self.levels[self.depth] = Level {
            double: self.double,
            single: self.single,
            body: self.body,
            may_run: self.may_run,
            inner: self.inner,
            parens: self.parens,
            tick: self.tick,
        };
        self.depth += 1;
        self.double = false;
        self.single = false;
        self.inner = None;
        self.body = true;
        self.may_run = false;
        self.parens = 0;
        self.tick = tick;
    }

    /// A command substitution ends: the quote state around it comes back
    /// (`echo "$(date) password= secret123"`).
    fn close_substitution(&mut self) {
        self.depth -= 1;
        let level = self.levels[self.depth];
        self.double = level.double;
        self.single = level.single;
        self.body = level.body;
        self.may_run = level.may_run;
        self.inner = level.inner;
        self.parens = level.parens;
        self.tick = level.tick;
    }

    /// Steps over `bytes[from..to]`. A code span's end, or a line end outside code, closes every
    /// quote (in code a shell quote crosses lines); an apostrophe inside a word (`don't`) is no
    /// quote.
    fn read(&mut self, bytes: &[u8], from: usize, to: usize) {
        for at in from..to {
            let byte = bytes[at];
            if self.escaped {
                self.escaped = false;
                continue;
            }
            if self.comment {
                if matches!(byte, b'\n' | CODE_CLOSE) {
                    self.comment = false;
                } else {
                    continue;
                }
            }
            match byte {
                b'#' if self.in_code
                    && !self.double
                    && !self.single
                    && (at == 0
                        || bytes[at - 1].is_ascii_whitespace()
                        || matches!(bytes[at - 1], CODE_OPEN | b';' | b'|' | b'&')) =>
                {
                    self.comment = true;
                }
                b'\n' if self.in_code => {}
                CODE_OPEN | CODE_CLOSE | b'\n' => {
                    self.in_code = match byte {
                        CODE_OPEN => true,
                        CODE_CLOSE => false,
                        _ => self.in_code,
                    };
                    self.double = false;
                    self.single = false;
                    self.inner = None;
                    self.body = false;
                    self.may_run = false;
                    self.parens = 0;
                    self.tick = false;
                    self.depth = 0;
                }
                b'\\' => self.escaped = true,
                // A command substitution, unquoted, in double quotes or in a shell body. Also in
                // prose, to its line's end: a command quoted in a sentence keeps its quotes
                // (`Run echo "$(API_KEY="abc123" ./deploy)" now.`).
                b'$' if (!self.single || (self.in_code && (self.body || self.may_run)))
                    && bytes.get(at + 1) == Some(&b'(') =>
                {
                    self.open_substitution(false);
                    self.opener = at + 1;
                }
                b'(' if self.depth > 0 && !self.double && !self.single => {
                    if at != self.opener {
                        self.parens += 1;
                    }
                }
                b')' if self.depth > 0 && !self.double && !self.single => {
                    if self.parens > 0 {
                        self.parens -= 1;
                    } else if !self.tick {
                        self.close_substitution();
                    }
                }
                b'`' if self.in_code && (!self.single || self.body || self.may_run) => {
                    if self.depth > 0 && self.tick && !self.double && !self.single {
                        self.close_substitution();
                    } else {
                        self.open_substitution(true);
                    }
                }
                b'"' if !self.single => {
                    self.double = !self.double;
                    self.inner = None;
                    self.body = self.double && self.in_code && super::markup::shell_body(bytes, at);
                }
                b'\'' if !self.double => {
                    if self.single || !super::markup::apostrophe(bytes, at, 0) {
                        self.single = !self.single;
                        self.inner = None;
                        self.body =
                            self.single && self.in_code && super::markup::shell_body(bytes, at);
                        self.may_run = self.single
                            && self.in_code
                            && (at == 0
                                || bytes[at - 1].is_ascii_whitespace()
                                || matches!(bytes[at - 1], CODE_OPEN | b';' | b'|' | b'&' | b'('))
                            && bytes[at + 1..]
                                .iter()
                                .take_while(|b| **b != b'\'')
                                .any(u8::is_ascii_whitespace);
                    }
                }
                // Inside a shell body the other quote is the inner shell's.
                quote @ (b'"' | b'\'') if self.body => {
                    self.inner = match self.inner {
                        Some(open) if open == quote => None,
                        None => Some(quote),
                        open => open,
                    };
                }
                _ => {}
            }
        }
    }

    /// The quote a value read here sits inside, which ends it.
    fn enclosing(&self) -> Option<u8> {
        if self.inner.is_some() {
            self.inner
        } else if self.double {
            Some(b'"')
        } else if self.single {
            Some(b'\'')
        } else {
            None
        }
    }
}

/// How a value's shell word is read: for a flag, with a shell's rules (`shell`: in code and for
/// flags), inside an `enclosing` quote that ends it, and across line ends (`multiline`: in code).
#[derive(Clone, Copy)]
struct Word {
    flag: bool,
    shell: bool,
    enclosing: Option<u8>,
    multiline: bool,
}

/// A flag's unquoted argument that is not a secret: a help text's metavariable, upper-case words
/// from the flag's own name or a generic one (`--token TOKEN`, `[--api-key API_KEY]`,
/// `--password VALUE`), or, in prose (`prose`: a separate word outside code), a plain lower-case
/// word the sentence goes on after (`Pass --token instead of --password.`, `Use --token unless
/// you are signed in.`) or that joins two options (`Use --token with --user.`). `after` is the
/// text after the value.
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: reading every flag's next word as its secret hid `instead` in `Pass --token instead of --password.`, the `TOKEN` of `--token TOKEN  The access token` and `usage: tool [--token TOKEN] [--password PASSWORD]`; a long word list of prose let `unless` through, keeping every word readable showed `--password swordfish`, and treating a word before another option as a value hid `with` in `Use --token with --user.` while one before a host showed `--password swordfish registry.example.com` (desktop reviews). So a metavariable is an upper-case name holding a word of its flag's name, a secret word or a generic one (`TOKEN`, `ACCESS_TOKEN`, `PASSWD`; `--password SUNSHINE` is a value) or, in lower case, a generic word (`[--password arg]`), and in prose a plain word is read as prose only when the next word is a plain lower-case word too (the sentence goes on), or when it is a word that joins or conditions a clause or a preposition (`and`, `with`, `without`, `for`, `over`, `instead`, `unless`, `if`, `when` …), whatever follows (`Use --token with SSO.`, `Use --token unless API_KEY is set.`, `Do not pass --token over HTTP.`; eleventh and twelfth reviews). An all-caps argument in help's brackets (`[--token JWT]`), or in prose before more of the sentence (`Use --token ONLY over HTTPS.`), is readable too (thirteenth review). Before an argument (`registry.example.com`, a quote, a path) or at the end it is the value (`docker login --password SUNSHINE`). In code every word after a flag is its value, unless a metavariable in brackets.
fn readable_argument(name: &str, value: &str, prose: bool, after: &[u8]) -> bool {
    let bare = value.trim_matches(['[', ']', '<', '>', '(', ')']);
    let words: Vec<String> = name_parts(bare);
    let flag_words = name_parts(name);
    let metavariable = !words.is_empty()
        && bare
            .bytes()
            .all(|b| b.is_ascii_uppercase() || matches!(b, b'_' | b'-'))
        && words.iter().any(|word| {
            flag_words.contains(word)
                || secret_part(word)
                || word == "passwd"
                || matches!(
                    word.as_str(),
                    "value"
                        | "string"
                        | "str"
                        | "text"
                        | "secret"
                        | "pass"
                        | "pw"
                        | "pwd"
                        | "key"
                        | "file"
                        | "path"
                        | "name"
                        | "id"
                        | "arg"
                )
        });
    // A help text's lower-case placeholder (`login [--password arg]`): a generic word only, never
    // the flag's own (`--password password` may be the password).
    let placeholder = !words.is_empty()
        && bare
            .bytes()
            .all(|b| b.is_ascii_lowercase() || matches!(b, b'_' | b'-'))
        && words.iter().all(|word| {
            matches!(
                word.as_str(),
                "arg"
                    | "args"
                    | "argument"
                    | "value"
                    | "val"
                    | "string"
                    | "str"
                    | "text"
                    | "file"
                    | "path"
                    | "name"
                    | "id"
                    | "data"
            )
        });
    if metavariable || placeholder {
        return true;
    }
    // A word the sentence goes on after: the next word is plain lower-case prose.
    let goes_on = || {
        let line = after
            .iter()
            .position(|b| *b == b'\n')
            .map_or(after, |end| &after[..end]);
        let rest = line.trim_ascii_start();
        let next = rest
            .split(|b| b.is_ascii_whitespace())
            .next()
            .unwrap_or_default();
        let next = next
            .iter()
            .rposition(|b| !matches!(b, b'.' | b',' | b';' | b':' | b'!' | b'?'))
            .map_or(&next[..0], |last| &next[..=last]);
        rest.first().is_some_and(u8::is_ascii_lowercase)
            && !next.is_empty()
            && next.iter().all(u8::is_ascii_lowercase)
    };
    // An upper-case word in help's brackets (`[--token JWT]`), or in prose before more of the
    // sentence (`Use --token ONLY over HTTPS.`). At a sentence's end it is the value
    // (`docker login --password SUNSHINE`).
    let capitals = bare.bytes().any(|b| b.is_ascii_uppercase())
        && bare
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'));
    let bracketed = bare.len() != value.len() || matches!(after.first(), Some(b']' | b'>'));
    if capitals && (bracketed || (prose && goes_on())) {
        return true;
    }
    if !prose || value.is_empty() || !value.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    // A word that joins or conditions the sentence opens a clause whatever follows (`Use --token
    // unless API_KEY is set.`, `Use --token with SSO.`, `Use --token for CI.`).
    if matches!(
        value,
        "and"
            | "or"
            | "nor"
            | "with"
            | "without"
            | "plus"
            | "not"
            | "but"
            | "then"
            | "vs"
            | "instead"
            | "too"
            | "also"
            | "so"
            | "for"
            | "from"
            | "via"
            | "over"
            | "through"
            | "across"
            | "into"
            | "onto"
            | "than"
            | "per"
            | "under"
            | "inside"
            | "outside"
            | "within"
            | "about"
            | "against"
            | "between"
            | "during"
            | "except"
            | "like"
            | "since"
            | "toward"
            | "towards"
            | "upon"
            | "the"
            | "unless"
            | "if"
            | "when"
            | "whenever"
            | "where"
            | "while"
            | "until"
            | "once"
            | "before"
            | "after"
            | "because"
    ) {
        return true;
    }
    goes_on()
}

/// A value read as one shell word from `at`: the bytes to mask and where the word ends.
///
/// CDXC:ScreenshotMode 2026-12-17 WHY:
/// A secret's value is one argument, so it is read the way a shell reads one word, inside one code span or one plain run: chat Markdown's structure is resolved before it (`markup.rs`), which marks each code span's ends (`CODE_OPEN`, `CODE_CLOSE`). A value starting at a code span's open is the whole code span; a code span's close never starts one. A quote may enclose whole code spans (`Password: "`abc123`"`) but never crosses into or out of one; in code it may cross line ends (`'abc123\nxyz456'`). Quoted parts (`"`, `'` and a backtick, which is only ever text here) and backslash escapes join the word (`'abc'\''xyz'`, `abc\ xyz`, `"abc\"123"`, `'abc`x`y'`). In code and for flags, quotes and plain bytes join anywhere (`abc123"xyz456"`, `"abc123"-xyz456`); in prose a value's quotes start it and plain bytes after a closing quote join only when they do not start with punctuation (`'abc'.trim()`, `"abc".`). A word never swallows what follows it: inside an enclosing quote (`sh -c "docker login --password abc123" && echo ok`, `"cmd":"… --password abc123","API_KEY":…`) the enclosing quote ends it, and a quote opened after the word's start that does not close ends it before the quote; drawing past it hid the rest of a command that Run still executed (desktop review). Curly quotes (`“abc123”`, `‘abc123’`) quote a value in prose. A flag's unquoted part runs to whitespace or `; & | < > ( ) ]`; any other value in prose stops at `, ; } ) ] " '`, a backtick, a pipe or wide punctuation (`…`). Trailing sentence punctuation is not part of the word. The mask is the inside of a word that is one quoted string, otherwise the whole word, so a word joined from parts never shows one (desktop reviews).
fn shell_value(bytes: &[u8], at: usize, word: Word) -> (usize, usize, usize) {
    let Word {
        flag,
        shell,
        enclosing,
        multiline,
    } = word;
    // Curly quotes around a value in prose. An opening quote that never closes on its line is
    // stepped over; the line and each kind's closing quote are looked for once, so a run of them
    // costs one pass.
    let mut at = at;
    let mut line = None;
    let mut unclosed = [false; 2];
    'quotes: loop {
        for (kind, (open, close)) in [("“", "”"), ("‘", "’")].into_iter().enumerate() {
            if !bytes[at..].starts_with(open.as_bytes()) {
                continue;
            }
            let from = at + open.len();
            let line = *line.get_or_insert_with(|| {
                bytes[from..]
                    .iter()
                    .position(|b| matches!(*b, b'\n' | CODE_OPEN | CODE_CLOSE))
                    .map_or(bytes.len(), |len| from + len)
            });
            if !unclosed[kind] {
                // An apostrophe inside the value (`‘abc’def’`) does not close it.
                if let Some(len) = bytes[from..line].windows(close.len()).enumerate().position(
                    |(offset, window)| {
                        window == close.as_bytes()
                            && secret_like::curly_quote_at(bytes, from + offset)
                    },
                ) {
                    return (from, from + len, from + len + close.len());
                }
                unclosed[kind] = true;
            }
            at = from;
            continue 'quotes;
        }
        break;
    }
    let plain_end = |byte: u8| {
        byte.is_ascii_whitespace()
            || matches!(byte, b'|' | b';' | CODE_OPEN | CODE_CLOSE)
            || if flag {
                matches!(byte, b'&' | b'<' | b'>' | b'(' | b')' | b']')
                    || (!shell && matches!(byte, b'"' | b'\'' | b'`'))
            } else if shell {
                matches!(byte, b',' | b'}' | b')' | b']' | b'&' | b'<')
            } else {
                matches!(byte, b',' | b'}' | b')' | b']' | b'"' | b'\'' | b'`')
            }
            // The `>` closing `<API_KEY=abc123>`, or a redirect; `<value>` stays whole.
            || (byte == b'>' && bytes[at] != b'<')
    };
    // The next parameter of a query (`?token=abc123&mode=delete`): `&` and a name and `=`.
    let parameter_at = |at: usize| {
        bytes[at] == b'&' && {
            let name = bytes[at + 1..]
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(**b, b'_' | b'-' | b'.'))
                .count();
            name > 0 && bytes.get(at + 1 + name) == Some(&b'=')
        }
    };
    // Escaped quotes, inside the quote the word sits in (`sh -c "… --password \"red blue\""`,
    // also on that quote's second line in prose, where the enclosing quote is not known).
    if bytes[at..].starts_with(b"\\\"") {
        let mut cursor = at + 2;
        while cursor + 1 < bytes.len() && !matches!(bytes[cursor], b'"' | CODE_OPEN | CODE_CLOSE) {
            if bytes[cursor] == b'\\' {
                if bytes[cursor + 1] == b'"' {
                    return (at + 2, cursor, cursor + 2);
                }
                cursor += 1;
            }
            cursor += 1;
        }
    }
    let opened = matches!(bytes.get(at), Some(b'"' | b'\'' | b'`' | &CODE_OPEN));
    let mut cursor = at;
    let mut first_close = None;
    let mut last_close = None;
    let mut quote_seen = false;
    let mut just_closed = false;
    let mut last_quote = None;
    while let Some(&byte) = bytes.get(cursor) {
        match byte {
            b'\'' | b'"' | b'`' | CODE_OPEN
                if cursor == at || (byte != CODE_OPEN && (shell || quote_seen)) =>
            {
                // The quote this word sits inside ends it; in prose only a part in the same quote
                // joins a quoted part (`'abc'\''xyz'`, not `'abc 123'","next"`).
                if cursor > at
                    && (enclosing == Some(byte)
                        || (!shell && last_quote.is_some_and(|quote| quote != byte)))
                {
                    break;
                }
                last_quote = Some(byte);
                match quote_end(bytes, cursor + 1, byte, multiline) {
                    Some(close) => {
                        first_close.get_or_insert(close);
                        last_close = Some(close);
                        quote_seen = true;
                        just_closed = true;
                        cursor = close + 1;
                    }
                    // A quote after the word's start that never closes is not part of it.
                    None if cursor > at => break,
                    None => {
                        let stop = unclosed_end(bytes, cursor + 1);
                        return (if opened { at + 1 } else { at }, stop, stop);
                    }
                }
                if byte == CODE_OPEN {
                    break;
                }
            }
            // In code a command substitution is part of the word (`abc123$(date)xyz456`); rule 0
            // cuts the mask around it.
            b'$' if shell
                && multiline
                && bytes.get(cursor + 1) == Some(&b'(')
                && super::markup::substitution_end(bytes, cursor, bytes.len()).is_some() =>
            {
                just_closed = false;
                cursor = super::markup::substitution_end(bytes, cursor, bytes.len())
                    .unwrap_or(cursor + 2);
            }
            // In prose (a terminal line, a sentence) a command substitution closed on its line is
            // part of the word too, its spaces included, so the literal after it is read
            // (`API_KEY=$(cat k).abc123`, which ended at the space and read as a placeholder).
            b'$' if !multiline
                && bytes.get(cursor + 1) == Some(&b'(')
                && prose_substitution_end(bytes, cursor).is_some() =>
            {
                just_closed = false;
                cursor = prose_substitution_end(bytes, cursor).unwrap_or(cursor + 2);
            }
            // In code a line continuation inside a word joins the next line's text to it, as a
            // shell does (`API_KEY=abc123\↵xyz456`).
            b'\\'
                if shell
                    && multiline
                    && cursor > at
                    && bytes.get(cursor + 1) == Some(&b'\n')
                    && bytes.get(cursor + 2).is_some_and(|next| {
                        !next.is_ascii_whitespace() && !matches!(*next, CODE_OPEN | CODE_CLOSE)
                    }) =>
            {
                just_closed = false;
                cursor += 2;
            }
            // Inside a double quote an escaped `"` is the inner shell's quote, which ends the word
            // (`sh -c "echo \"--token=abc123\""`).
            b'\\'
                if enclosing == Some(b'"')
                    && bytes.get(cursor + 1) == Some(&b'"')
                    && bytes[at..cursor].iter().any(u8::is_ascii_alphanumeric) =>
            {
                break;
            }
            // A code span's end is never escaped (`` `abc\` ``).
            b'\\'
                if bytes
                    .get(cursor + 1)
                    .is_some_and(|next| !matches!(*next, b'\n' | CODE_OPEN | CODE_CLOSE)) =>
            {
                just_closed = false;
                cursor += 2;
                // The escaped byte may be the start of a multi-byte character.
                while bytes.get(cursor).is_some_and(|next| (*next & 0xC0) == 0x80) {
                    cursor += 1;
                }
            }
            _ if !plain_end(byte)
                && !parameter_at(cursor)
                && !(just_closed && !shell && byte.is_ascii_punctuation())
                && !(!shell && wide_punctuation_at(bytes, cursor))
                // A curly quote never belongs to a shell word: it closes the prose around it.
                && !secret_like::curly_quote_at(bytes, cursor) =>
            {
                just_closed = false;
                cursor += 1;
            }
            _ => break,
        }
    }
    // Trailing sentence punctuation after the last quote, unless escaped, ends the sentence.
    let mut end = cursor;
    while end > at
        && last_close.map_or(true, |close| end - 1 > close)
        && matches!(bytes[end - 1], b'.' | b',' | b':' | b'!' | b'?')
        && !(end >= 2 && bytes[end - 2] == b'\\')
    {
        end -= 1;
    }
    if opened && end > at && first_close == Some(end - 1) {
        (at + 1, end - 1, cursor)
    } else {
        (at, end, cursor)
    }
}

/// Where the command substitution starting at `at` (`$(`) ends when it closes on its line and
/// outside any code span (`markup::substitution_end`), past its `)`.
fn prose_substitution_end(bytes: &[u8], at: usize) -> Option<usize> {
    let line = bytes[at..]
        .iter()
        .position(|b| matches!(*b, b'\n' | b'\r' | CODE_OPEN | CODE_CLOSE))
        .map_or(bytes.len(), |len| at + len);
    super::markup::substitution_end(bytes, at, line)
}

/// Whether the character at `at` is wide punctuation that ends a bare address in the chat (`…`,
/// `，`) that does not keep the value going (`secret_like::wide_cut`): in prose it ends
/// a value too.
fn wide_punctuation_at(bytes: &[u8], at: usize) -> bool {
    let len = match bytes.get(at) {
        Some(0xC0..=0xDF) => 2,
        Some(0xE0..=0xEF) => 3,
        Some(0xF0..=0xF7) => 4,
        _ => return false,
    };
    bytes
        .get(at..at + len)
        .and_then(|window| std::str::from_utf8(window).ok())
        .and_then(|window| window.chars().next())
        .is_some_and(|c| {
            crate::transcript::markdown_links::ends_bare_link(c)
                && !crate::composer::secret_like::continues_value(
                    bytes
                        .get(at + len..(at + len + 4).min(bytes.len()))
                        .and_then(|rest| match std::str::from_utf8(rest) {
                            Ok(text) => text.chars().next(),
                            Err(error) => std::str::from_utf8(&rest[..error.valid_up_to()])
                                .ok()
                                .and_then(|text| text.chars().next()),
                        }),
                )
                && (c != '\u{2019}' || secret_like::curly_quote_at(bytes, at))
        })
}

/// The closing `quote` from `from`: the code span's close for a code span, none in single quotes
/// is escaped, and a backslash escapes in double quotes. A quote steps over a whole code span
/// inside it and, when `multiline` (in code), over line ends. `None` at a line end otherwise, a
/// code span's close (the quote started inside it), or the end.
fn quote_end(bytes: &[u8], from: usize, quote: u8, multiline: bool) -> Option<usize> {
    let mut at = from;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            CODE_CLOSE if quote == CODE_OPEN => return Some(at),
            CODE_OPEN | CODE_CLOSE if quote == CODE_OPEN => return None,
            _ if quote == CODE_OPEN => at += 1,
            CODE_OPEN => {
                let close = bytes[at + 1..]
                    .iter()
                    .position(|b| matches!(*b, CODE_OPEN | CODE_CLOSE | b'\n'))?;
                if bytes[at + 1 + close] != CODE_CLOSE {
                    return None;
                }
                at += close + 2;
            }
            CODE_CLOSE => return None,
            b'\n' if !multiline => return None,
            _ if byte == quote => return Some(at),
            b'\\'
                if quote == b'"'
                    && !matches!(bytes.get(at + 1), Some(&CODE_OPEN | &CODE_CLOSE)) =>
            {
                at += 2
            }
            _ => at += 1,
        }
    }
    None
}

/// Where an unclosed quoted value stops: its line end, a code span's end, or the end of the text.
fn unclosed_end(bytes: &[u8], from: usize) -> usize {
    bytes[from.min(bytes.len())..]
        .iter()
        .position(|byte| {
            byte.is_ascii_whitespace()
                || matches!(
                    *byte,
                    CODE_OPEN
                        | CODE_CLOSE
                        | b';'
                        | b'|'
                        | b'&'
                        | b','
                        | b')'
                        | b']'
                        | b'}'
                        | b'"'
                        | b'\''
                        | b'`'
                )
        })
        .map_or(bytes.len(), |len| from + len)
}

/// A name whose value is a credential: one of its parts is a secret word, or `key` after `api`,
/// `access`, `private`, `secret`, `client`, `signing`, `encryption`, `master` or `license`.
fn secret_name(name: &str) -> bool {
    let parts = name_parts(name);
    let upper = !name.bytes().any(|b| b.is_ascii_lowercase());
    parts
        .iter()
        .any(|part| secret_part(part) || secret_suffix(part, upper))
        || parts.windows(2).any(|pair| key_pair(&pair[0], &pair[1]))
}

/// A name part ending in a secret word (`PGPASSWORD`, `GHTOKEN`, `clientsecret`), and, in an
/// upper-case name, in `KEY` (`APIKEY`, `MYKEY`; `monkey` and `hotkey` stay names).
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: only whole parts counted, so none of 312 `PGPASSWORD=` inputs in the phone's sweep were masked; an environment name often glues its prefix to the secret word.
fn secret_suffix(part: &str, upper: bool) -> bool {
    ["password", "passwd", "passphrase", "secret", "token"]
        .iter()
        .any(|word| part.len() > word.len() && part.ends_with(word))
        || (upper && part.len() > 3 && part.ends_with("key"))
}

/// Whether the quote at `at` opens the argument of a secret flag (`--password '…'`, also past a
/// line continuation): that quoted word is the secret, data to this command, so a `$(` inside a
/// single quote there is literal text, not a command another program runs (`ssh host '…'`).
///
/// CDXC:ScreenshotMode 2026-12-19 WHY: a single-quoted word holding a space was always read as a command another program may run, so `--password 'orchid $(lavender) meadow'` drew `$(lavender)`, which is part of the password (17 Dec review of #1771).
pub(crate) fn after_secret_flag(bytes: &[u8], at: usize) -> bool {
    let mut end = at;
    loop {
        while end > 0 && matches!(bytes[end - 1], b' ' | b'\t') {
            end -= 1;
        }
        if end >= 2 && bytes[end - 2] == b'\\' && bytes[end - 1] == b'\n' {
            end -= 2;
            continue;
        }
        break;
    }
    if end == at {
        return false;
    }
    let ident = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.');
    let mut start = end;
    while start > 0 && ident(bytes[start - 1]) {
        start -= 1;
    }
    let word = &bytes[start..end];
    let Some(name) = word.strip_prefix(b"--") else {
        return false;
    };
    (start == 0 || !ident(bytes[start - 1]))
        && !name.starts_with(b"-")
        && std::str::from_utf8(name).is_ok_and(secret_flag)
}

/// A flag that takes a secret: its name ends in the secret word (`--password`, `--api-key`,
/// `--github-token`).
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: `--password-stdin` and `--token-file` are switches or say where the secret comes from, so the word after them is prose or a path, not a secret: `Use --password-stdin with Docker.` drew `with` masked (desktop review).
fn secret_flag(name: &str) -> bool {
    let upper = !name.bytes().any(|b| b.is_ascii_lowercase());
    match name_parts(name).as_slice() {
        [.., before, last] if key_pair(before, last) => true,
        [.., last] => secret_part(last) || secret_suffix(last, upper),
        [] => false,
    }
}

fn key_pair(before: &str, last: &str) -> bool {
    matches!(last, "key" | "keys")
        && matches!(
            before,
            "api"
                | "access"
                | "private"
                | "secret"
                | "client"
                | "signing"
                | "encryption"
                | "master"
                | "license"
                | "openai"
                | "anthropic"
        )
}

fn secret_part(part: &str) -> bool {
    matches!(
        part,
        "password"
            | "passwd"
            | "pwd"
            | "passphrase"
            | "secret"
            | "token"
            | "apikey"
            | "credential"
            | "credentials"
            | "auth"
            | "dsn"
            | "cookie"
            | "pat"
            | "accesstoken"
            | "refreshtoken"
    )
}

/// `name` in lower-case parts, split at `_`, `-`, `.` and where camelCase starts a word.
fn name_parts(name: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for c in name.chars() {
        if matches!(c, '_' | '-' | '.') {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            previous_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && previous_lower && !current.is_empty() {
            parts.push(std::mem::take(&mut current));
        }
        previous_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        current.push(c.to_ascii_lowercase());
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// Whether the byte at `at`, right after a variable or a command substitution, ends it as a
/// placeholder: a path (`$HOME/t`), a closing bracket or quote, or sentence punctuation (`${T}.`).
/// A `.`, `:` or `,` with a letter or digit right after it starts literal text instead
/// (`API_KEY=$(cat k).abc123`).
fn placeholder_end(bytes: &[u8], at: usize) -> bool {
    match bytes.get(at) {
        Some(b'/' | b']' | b')' | b'"' | b'\'' | b'`') => true,
        Some(b':' | b'.' | b',') => !bytes.get(at + 1).is_some_and(u8::is_ascii_alphanumeric),
        _ => false,
    }
}

/// A value worth masking: not empty, not a variable, placeholder, type, boolean or call, and not
/// already masked. A `whole` value (a shell flag's argument or a quoted string) is
/// not read as code: only placeholders and variables stay.
fn secret_value(value: &str, whole: bool, quote: Option<u8>) -> bool {
    let value = value.trim();
    if value.chars().count() < 3 {
        return false;
    }
    let first = value.chars().next().unwrap_or(' ');
    // A `(` that opens a command substitution inside the value (`abc123"$(cat suffix)"`) does
    // not make it code: the literal around it is the value, and the substitution stays drawn.
    let code = !whole
        && (matches!(first, '*' | '[' | '(' | '&' | '|' | '!')
            || value
                .match_indices('(')
                .any(|(at, _)| at == 0 || value.as_bytes()[at - 1] != b'$'));
    // A placeholder, also inside help's brackets (`[<value>]`): a variable, `<name>`, `{{name}}`,
    // `%NAME%` or `%s`. `%abc123` and `_$abc123` are values. (Chat Markdown's emphasis is taken
    // out by its parser before the detector reads it, `screen_mask/markup.rs`, so `**%TOKEN%**`
    // reaches here as `%TOKEN%` and a `_` that is not emphasis stays.)
    // In single quotes `$` is a character, not a variable (`'$ecret!23'`).
    // `$` starts a variable only as one (`$TOKEN`, `${TOKEN}`, `$(cat t)`, `$HOME/t`):
    // `$ecret!23` is a value.
    let inner = value.trim_start_matches(['[', '(']);
    // `$(…)` and `${…}` are a variable only when nothing literal follows them (`$(cat t)/x` is a
    // path, `$(date)xyz456` a value whose literal part is masked around the substitution).
    let variable = inner.strip_prefix('$').is_some_and(|rest| {
        let bytes = rest.as_bytes();
        let name = match bytes.first() {
            Some(open @ (b'(' | b'{')) => {
                let close = if *open == b'(' { b')' } else { b'}' };
                let mut depth = 0usize;
                bytes
                    .iter()
                    .position(|b| {
                        if b == open {
                            depth += 1;
                        } else if *b == close {
                            depth = depth.saturating_sub(1);
                            return depth == 0;
                        }
                        false
                    })
                    .map_or(bytes.len(), |close| close + 1)
            }
            _ => bytes
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
                .count(),
        };
        name > 0 && (name == bytes.len() || placeholder_end(bytes, name))
    });
    let placeholder = (variable && quote != Some(b'\''))
        || inner.starts_with(['<', '{', '•'])
        || (inner.starts_with('%') && (inner.len() <= 3 || inner.ends_with('%')));
    if placeholder
        || code
        || value.starts_with("process.env")
        || value.starts_with("os.environ")
        || value.starts_with("env.")
        || value.starts_with("self.")
        || value.starts_with("this.")
    {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "true"
            | "false"
            | "null"
            | "nil"
            | "none"
            | "undefined"
            | "string"
            | "str"
            | "number"
            | "boolean"
            | "bool"
            | "int"
            | "required"
            | "optional"
            | "hidden"
            | "redacted"
            | "xxx"
            | "xxxx"
            | "changeme"
    ) || lower.starts_with("option<")
        || lower.starts_with("string,")
    {
        return false;
    }
    true
}
