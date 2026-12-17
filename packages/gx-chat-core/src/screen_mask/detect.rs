//! Finding what to mask: the broad screen level of the one detector.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY:
//! One detector, two levels. The Send warning (`composer/secret_like.rs`) stays careful: only keys hold Send, and links, emails and IPs never do. The screen mask reuses its key rules and adds emails, IPv4 and IPv6, JWTs, `NAME=value` secrets, secret link parameters (only the value, never the link), `Bearer` tokens and the values Ghostex knows. A wrong hit on screen costs a few dots, a missed one leaks on stream, so this level leans broad. It is a hand-written scanner with no regular-expression engine, because terminals run it on every changed line.
//! SEE-ALSO: composer/secret_like.rs (the Send level and the shared key rules), apps/desktop/src/terminal_element.rs (terminal lines), transcript/presentation.rs (chat).

use super::known::{with_known_values, KnownKind, KnownValue};
use super::span::{merge, MaskKind, MaskSpan};
use crate::composer::secret_like;

/// What to mask in `text`, with the values registered by [`super::set_known_values`].
pub fn screen_spans(text: &str) -> Vec<MaskSpan> {
    if text.is_empty() {
        return Vec::new();
    }
    with_known_values(|known| screen_spans_with(text, known))
}

/// What to mask in `text`, with `known` as the private values.
pub fn screen_spans_with(text: &str, known: &[KnownValue]) -> Vec<MaskSpan> {
    let mut spans = Vec::new();
    private_key_blocks(text, &mut spans);
    known_values(text, known, &mut spans);
    bearer_tokens(text, &mut spans);
    secret_assignments(text, &mut spans);
    for (start, chunk) in chunks(text) {
        chunk_spans(start, chunk, &mut spans);
    }
    merge(spans)
}

/// Bytes that end a chunk: whitespace, quotes and brackets. `@ . : / = ? &` stay inside, so an
/// email, an address with its port and a link are judged whole.
fn chunk_sep(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '\u{feff}'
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

/// The chunks of `text` with their byte offsets, trailing sentence punctuation dropped.
fn chunks(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut out = Vec::new();
    let mut start = None;
    for (index, c) in text.char_indices() {
        // A `;` inside a link stays in it, so a query value runs to its `&` or `#` (`url_spans`).
        let in_link = |begin: usize| {
            c == ';'
                && secret_like::url_prefix_len(&text[begin..])
                    .is_some_and(|len| begin + len > index)
        };
        if chunk_sep(c) && !start.is_some_and(in_link) {
            if let Some(begin) = start.take() {
                out.push((begin, &text[begin..index]));
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if let Some(begin) = start {
        out.push((begin, &text[begin..]));
    }
    out.into_iter().filter_map(|(start, chunk)| {
        let trimmed = chunk.trim_end_matches(['.', ':', '!', '?', '*', '_']);
        (!trimmed.is_empty()).then_some((start, trimmed))
    })
}

fn chunk_spans(start: usize, chunk: &str, spans: &mut Vec<MaskSpan>) {
    if secret_like::url_prefix_len(chunk).is_some_and(|len| len == chunk.len()) {
        url_spans(start, chunk, spans);
        return;
    }
    // Every `@`: `@bot:alice@example.com` holds its address after the first one.
    for (at, _) in chunk.match_indices('@') {
        address_spans(start, chunk, at, spans);
    }
    ip_spans(start, chunk, spans);
    jwt_spans(start, chunk, spans);
    key_spans(start, chunk, spans);
}

/// A link: the password of `user:pass@host`, an IP host, and the values of secret parameters.
/// The rest of the link stays readable (CDXC:Secrets 2026-12-07: links are never keys).
fn url_spans(start: usize, url: &str, spans: &mut Vec<MaskSpan>) {
    let after_scheme = url.find("://").map(|index| index + 3).unwrap_or(0);
    let authority_end = url[after_scheme..]
        .find(['/', '?', '#'])
        .map(|index| after_scheme + index)
        .unwrap_or(url.len());
    let authority = &url[after_scheme..authority_end];
    let host_start = match authority.rfind('@') {
        // `user:password@`: both are a sign-in.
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
    // An email, a JWT or a key with a known prefix in the path (`/users/alice@example.com`). Other
    // ids in a path stay, so the link still reads as the link it is.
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
    ip_spans(start + host_start, &url[host_start..authority_end], spans);
    let Some(query) = url.find(['?', '#']) else {
        return;
    };
    let mut offset = query + 1;
    // CDXC:ScreenshotMode 2026-12-17 WHY: a value ends only at the next `&` or `#`. Ending it at `;` too drew the rest of `?token=abc;d123` (phone review).
    for pair in url[query + 1..].split(['&', '#']) {
        if let Some((name, value)) = pair.split_once('=') {
            if !value.is_empty() && secret_parameter(name) {
                let from = offset + name.len() + 1;
                spans.push(MaskSpan::new(
                    start + from,
                    start + from + value.len(),
                    0,
                    MaskKind::Value,
                ));
            }
        }
        offset += pair.len() + 1;
    }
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
fn bearer_tokens(text: &str, spans: &mut Vec<MaskSpan>) {
    let lower = text.to_ascii_lowercase();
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
            let from = index + scheme.len();
            let len = text[from..]
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ',' | ';'))
                .unwrap_or(text.len() - from);
            let token = &text[from..from + len];
            let tokenish = token.len() >= 12
                && token.chars().all(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '+' | '=')
                })
                && token.bytes().any(|b| b.is_ascii_digit());
            if tokenish {
                spans.push(MaskSpan::new(from, from + len, 0, MaskKind::Value));
            }
        }
    }
}

/// The value of `NAME=value`, `NAME: value`, `"name": "value"` and `--name value` when the name
/// sounds like a secret (`API_KEY`, `password`, `clientSecret`, `GITHUB_TOKEN`). Placeholders,
/// variables, types and code (`$TOKEN`, `<key>`, `string`, `getToken()`) stay readable.
fn secret_assignments(text: &str, spans: &mut Vec<MaskSpan>) {
    let bytes = text.as_bytes();
    let ident = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.');
    // CDXC:ScreenshotMode 2026-12-17 WHY: a name had to start after a byte that is not part of a name, and `-` is one, so the `--name` branches below never ran and `--password=abc123`, `--password abc123` and `--token value` stayed readable (phone review). A name may also start right after a `--` that itself starts a word, as the phone's `screenSpans.ts` rule does.
    let flag_start =
        |at: usize| at >= 2 && &bytes[at - 2..at] == b"--" && (at == 2 || !ident(bytes[at - 3]));
    let mut index = 0;
    while index < bytes.len() {
        if !(bytes[index].is_ascii_alphabetic() || bytes[index] == b'_')
            || (index > 0 && ident(bytes[index - 1]) && !flag_start(index))
        {
            index += 1;
            continue;
        }
        let name_start = index;
        while index < bytes.len() && ident(bytes[index]) {
            index += 1;
        }
        let name = &text[name_start..index];
        if name.len() > 64 || !secret_name(name) {
            continue;
        }
        let mut cursor = index;
        if matches!(bytes.get(cursor), Some(b'"' | b'\'')) {
            cursor += 1;
        }
        while matches!(bytes.get(cursor), Some(b' ' | b'\t')) {
            cursor += 1;
        }
        // Compared as bytes: a multi-byte character (`│`, `—`) can end right before the name.
        let flag = name_start >= 2 && &bytes[name_start - 2..name_start] == b"--";
        match bytes.get(cursor) {
            Some(b'=') if bytes.get(cursor + 1) != Some(&b'=') => cursor += 1,
            Some(b':') if bytes.get(cursor + 1) != Some(&b':') => cursor += 1,
            Some(b' ') | Some(b'\t') if flag => {}
            _ if flag && cursor > index => {}
            _ => continue,
        }
        while matches!(bytes.get(cursor), Some(b' ' | b'\t')) {
            cursor += 1;
        }
        let quote = match bytes.get(cursor) {
            Some(quote @ (b'"' | b'\'' | b'`')) => {
                cursor += 1;
                Some(*quote)
            }
            _ => None,
        };
        let value_start = cursor;
        let value_len = match quote {
            Some(quote) => text[value_start..]
                .find(|c: char| c as u32 == quote as u32 || c == '\n')
                .unwrap_or(text.len() - value_start),
            // A backtick or a pipe ends it too: a mask must leave Markdown's code spans and table
            // cells as they are (transcript/screen_mask.rs `real_twin_key`).
            None => text[value_start..]
                .find(|c: char| {
                    c.is_whitespace()
                        || matches!(c, '`' | '|')
                        || (!flag && matches!(c, ',' | ';' | '}' | ')' | ']' | '"' | '\''))
                })
                .unwrap_or(text.len() - value_start),
        };
        let value = &text[value_start..value_start + value_len];
        // CDXC:ScreenshotMode 2026-12-17 WHY: a shell flag's value is one argument, so it runs to its closing quote or to whitespace and may hold `(` or `,`. Cut at the first `,` or rejected as a call, `--password pa,ss123` and `--password "abc(123)"` were drawn in full (phone review).
        if secret_value(value, flag) {
            spans.push(MaskSpan::new(
                value_start,
                value_start + value_len,
                0,
                MaskKind::Value,
            ));
            index = value_start + value_len;
        }
    }
}

/// A name whose value is a credential: one of its parts is a secret word, or `key` after `api`,
/// `access`, `private`, `secret`, `client`, `signing`, `encryption`, `master` or `license`.
fn secret_name(name: &str) -> bool {
    let parts = name_parts(name);
    parts.iter().any(|part| secret_part(part))
        || parts.windows(2).any(|pair| {
            matches!(pair[1].as_str(), "key" | "keys")
                && matches!(
                    pair[0].as_str(),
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
        })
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

/// A value worth masking: not empty, not a variable, placeholder, type, boolean, small number or
/// call (not for a shell `flag`'s value, which is one argument), and not already masked.
fn secret_value(value: &str, flag: bool) -> bool {
    let value = value.trim();
    if value.chars().count() < 3 {
        return false;
    }
    let first = value.chars().next().unwrap_or(' ');
    if matches!(
        first,
        '$' | '<' | '{' | '%' | '*' | '•' | '[' | '(' | '&' | '|' | '!'
    ) || (!flag && value.contains('('))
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
    !(value.bytes().all(|b| b.is_ascii_digit()) && value.len() < 6)
}
