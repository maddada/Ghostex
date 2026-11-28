//! Security pass for text shown on approval surfaces (commands, file paths, tool arguments,
//! titles and reasons).
//!
//! Replaces invisible, direction-changing, control, unusual-space, and terminal escape characters
//! with explicit visible markers (such as `⟨U+202E RLO⟩` or `⟨ESC[31m⟩`), and shortens very long
//! commands to their start plus end with an explicit `… N characters hidden …` gap so the user
//! sees both ends of what they approve and can expand the full text in place.
//!
//! Approve/deny RPC payloads and clipboard copy always use the untouched original text from
//! `ChatState`; this module produces display projections only.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Ordinary visible text inside an approval display.
pub const SPAN_TEXT: &str = "text";
/// A labelled marker replacing an invisible, bidi, control, or escape character/sequence.
pub const SPAN_MARKER: &str = "marker";
/// The `… N characters hidden …` gap between the start and end of a shortened command.
pub const SPAN_GAP: &str = "gap";

/// Commands longer than this many characters (or more than [`SHORTEN_MAX_LINES`] lines) are
/// shortened to start + gap + end in their default preview.
const SHORTEN_MAX_CHARS: usize = 280;
const SHORTEN_MAX_LINES: usize = 6;
/// Maximum original characters kept at the start and end of a shortened command.
const HEAD_CHARS: usize = 120;
const TAIL_CHARS: usize = 120;
/// Maximum lines kept at the start and end when shortening a multi-line command.
const HEAD_LINES: usize = 3;
const TAIL_LINES: usize = 2;
/// Avoid replacing a tiny middle (shorter than the gap label itself) on single-line commands.
const MIN_OMITTED_CHARS: usize = 24;
/// Upper bound on CSI / OSC sequence length collapsed into a single marker, so unterminated or
/// overlong sequences never swallow subsequent command text.
const MAX_ESCAPE_SEQ_CHARS: usize = 32;

fn is_zero(value: &usize) -> bool {
    *value == 0
}

/// One styled run of approval display text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalTextSpan {
    /// `"text"`, `"marker"`, or `"gap"`.
    pub kind: String,
    pub text: String,
}

/// Processed display representation of one approval field (command, path, arguments, reason, etc.).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalDisplay {
    /// Start + gap + end spans when shortened; absent when the full text is shown directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short: Option<Vec<ApprovalTextSpan>>,
    /// Full text with every hidden/bidi/control/escape character replaced by a `"marker"` span.
    pub full: Vec<ApprovalTextSpan>,
    /// True when at least one hidden/bidi/control/escape character or sequence was replaced.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_hidden: bool,
    /// Number of markers present in `full`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub hidden_count: usize,
    /// Number of original characters omitted in `short` (`0` when not shortened).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted_chars: usize,
    /// Plain-text flattening of `short` (or `full` when not shortened), for tooltips/a11y/fallback.
    pub preview_text: String,
    /// Plain-text flattening of `full`, for expanded fallbacks and modal Markdown.
    pub full_text: String,
}

/// Display projections for a hook approval card (`prompt.kind == "approval"`), carried on
/// `questionCard.approvalDisplay` while `prompt.summary` keeps the exact original text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalCardDisplay {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<ApprovalDisplay>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<ApprovalDisplay>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ApprovalDisplay>,
}

struct Token {
    display: String,
    orig_chars: usize,
    is_marker: bool,
    is_newline: bool,
}

/// Inspects `raw` approval text, replacing every hidden, bidi, control, unusual-space, and
/// terminal escape character/sequence with a labelled marker, and optionally shortening very long
/// text to start + `… N characters hidden …` + end.
pub fn inspect(raw: &str, shorten: bool) -> ApprovalDisplay {
    let tokens = tokenize(raw);
    let hidden_count = tokens.iter().filter(|t| t.is_marker).count();
    let has_hidden = hidden_count > 0;
    let full = merge_tokens(&tokens);
    let full_text = flatten_spans(&full);

    let (short, omitted_chars) = if shorten {
        shorten_tokens(&tokens, raw.chars().count())
    } else {
        (None, 0)
    };
    let preview_text = short
        .as_deref()
        .map(flatten_spans)
        .unwrap_or_else(|| full_text.clone());

    ApprovalDisplay {
        short,
        full,
        has_hidden,
        hidden_count,
        omitted_chars,
        preview_text,
        full_text,
    }
}

/// Flattens `raw` with every hidden/bidi/control/escape marker made visible (no shortening).
pub fn plain_visible(raw: &str) -> String {
    inspect(raw, false).full_text
}

/// Convenience wrapper returning [`inspect`] serialized as JSON.
pub fn inspect_value(raw: &str, shorten: bool) -> Value {
    json!(inspect(raw, shorten))
}

fn flatten_spans(spans: &[ApprovalTextSpan]) -> String {
    let mut out = String::new();
    for span in spans {
        out.push_str(&span.text);
    }
    out
}

fn merge_tokens(tokens: &[Token]) -> Vec<ApprovalTextSpan> {
    let mut spans: Vec<ApprovalTextSpan> = Vec::new();
    for token in tokens {
        let kind = if token.is_marker {
            SPAN_MARKER
        } else {
            SPAN_TEXT
        };
        if !token.is_marker {
            if let Some(last) = spans.last_mut().filter(|s| s.kind == SPAN_TEXT) {
                last.text.push_str(&token.display);
                continue;
            }
        }
        spans.push(ApprovalTextSpan {
            kind: kind.to_string(),
            text: token.display.clone(),
        });
    }
    spans
}

fn push_text_span(spans: &mut Vec<ApprovalTextSpan>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut().filter(|s| s.kind == SPAN_TEXT) {
        last.text.push_str(text);
    } else {
        spans.push(ApprovalTextSpan {
            kind: SPAN_TEXT.to_string(),
            text: text.to_string(),
        });
    }
}

fn shorten_tokens(tokens: &[Token], total_chars: usize) -> (Option<Vec<ApprovalTextSpan>>, usize) {
    let total_lines = tokens.iter().filter(|t| t.is_newline).count() + 1;
    if total_chars <= SHORTEN_MAX_CHARS && total_lines <= SHORTEN_MAX_LINES {
        return (None, 0);
    }
    if tokens.len() < 3 {
        return (None, 0);
    }

    let multiline_cut = total_lines > SHORTEN_MAX_LINES;

    // Select start prefix within HEAD_CHARS (and HEAD_LINES when multi-line).
    let mut head_end = 0usize;
    let mut head_chars = 0usize;
    let mut head_lines = 1usize;
    let mut head_cut_at_line = false;
    while head_end < tokens.len() {
        let token = &tokens[head_end];
        if multiline_cut && token.is_newline && head_lines >= HEAD_LINES {
            head_cut_at_line = true;
            break;
        }
        if head_end > 0 && head_chars + token.orig_chars > HEAD_CHARS {
            break;
        }
        head_chars += token.orig_chars;
        if token.is_newline {
            head_lines += 1;
        }
        head_end += 1;
    }
    if head_end == 0 {
        head_end = 1;
    }

    // Select end suffix within TAIL_CHARS (and TAIL_LINES when multi-line).
    let mut tail_start = tokens.len();
    let mut tail_chars = 0usize;
    let mut tail_lines = 1usize;
    let mut tail_cut_at_line = false;
    while tail_start > head_end {
        let token = &tokens[tail_start - 1];
        if multiline_cut && token.is_newline && tail_lines >= TAIL_LINES {
            tail_cut_at_line = true;
            break;
        }
        if tail_start < tokens.len() && tail_chars + token.orig_chars > TAIL_CHARS {
            break;
        }
        tail_chars += token.orig_chars;
        if token.is_newline {
            tail_lines += 1;
        }
        tail_start -= 1;
    }
    if tail_start <= head_end {
        return (None, 0);
    }

    let omitted = &tokens[head_end..tail_start];
    let omitted_chars: usize = omitted.iter().map(|t| t.orig_chars).sum();
    if omitted_chars == 0 || (!multiline_cut && omitted_chars < MIN_OMITTED_CHARS) {
        return (None, 0);
    }
    let omitted_markers = omitted.iter().filter(|t| t.is_marker).count();
    let chars_word = if omitted_chars == 1 {
        "character"
    } else {
        "characters"
    };
    let gap_label = if omitted_markers > 0 {
        format!(
            "\u{2026} {omitted_chars} {chars_word} hidden ({omitted_markers} invisible/control) \u{2026}"
        )
    } else {
        format!("\u{2026} {omitted_chars} {chars_word} hidden \u{2026}")
    };

    let own_line_gap = head_cut_at_line || tail_cut_at_line;
    let mut spans = merge_tokens(&tokens[..head_end]);
    if own_line_gap {
        // Ensure the gap sits on its own line without introducing double blank lines.
        if let Some(last) = spans.last_mut().filter(|s| s.kind == SPAN_TEXT) {
            while last.text.ends_with('\n') {
                last.text.pop();
            }
        }
        push_text_span(&mut spans, "\n");
        spans.push(ApprovalTextSpan {
            kind: SPAN_GAP.to_string(),
            text: gap_label,
        });
        push_text_span(&mut spans, "\n");
    } else {
        push_text_span(&mut spans, " ");
        spans.push(ApprovalTextSpan {
            kind: SPAN_GAP.to_string(),
            text: gap_label,
        });
        push_text_span(&mut spans, " ");
    }

    let mut tail_spans = merge_tokens(&tokens[tail_start..]);
    if own_line_gap {
        if let Some(first) = tail_spans.first_mut().filter(|s| s.kind == SPAN_TEXT) {
            let trimmed = first.text.trim_start_matches('\n');
            if trimmed.len() != first.text.len() {
                first.text = trimmed.to_string();
            }
        }
    }
    for span in tail_spans {
        if span.kind == SPAN_TEXT {
            push_text_span(&mut spans, &span.text);
        } else {
            spans.push(span);
        }
    }

    (Some(spans), omitted_chars)
}

fn tokenize(raw: &str) -> Vec<Token> {
    let chars: Vec<char> = raw.chars().collect();
    let mut tokens = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        // 1. Terminal escape sequences (7-bit ESC and 8-bit CSI/OSC) before single-char controls.
        if ch == '\u{001B}' {
            let (consumed, label) = parse_esc_sequence(&chars, i);
            tokens.push(Token {
                display: label,
                orig_chars: consumed,
                is_marker: true,
                is_newline: false,
            });
            i += consumed;
            continue;
        }
        if ch == '\u{009B}' {
            let (consumed, label) = parse_csi_8bit(&chars, i);
            tokens.push(Token {
                display: label,
                orig_chars: consumed,
                is_marker: true,
                is_newline: false,
            });
            i += consumed;
            continue;
        }
        if ch == '\u{009D}' {
            let (consumed, label) = parse_osc_8bit(&chars, i);
            tokens.push(Token {
                display: label,
                orig_chars: consumed,
                is_marker: true,
                is_newline: false,
            });
            i += consumed;
            continue;
        }

        // 2. Single-character hidden / bidi / control / unusual-space / noncharacter check.
        if let Some(label) = special_char_marker(ch) {
            tokens.push(Token {
                display: label,
                orig_chars: 1,
                is_marker: true,
                is_newline: false,
            });
            i += 1;
            continue;
        }

        tokens.push(Token {
            display: ch.to_string(),
            orig_chars: 1,
            is_marker: false,
            is_newline: ch == '\n',
        });
        i += 1;
    }
    tokens
}

fn marker(inner: &str) -> String {
    format!("\u{27E8}{inner}\u{27E9}")
}

fn codepoint_marker(ch: char, name: &str) -> String {
    marker(&format!("U+{:04X} {name}", ch as u32))
}

/// Parses a 7-bit ESC (`U+001B`) terminal escape sequence starting at `chars[start]`.
/// Never consumes past an unterminated or overlong sequence so subsequent command text cannot be
/// hidden inside a marker.
fn parse_esc_sequence(chars: &[char], start: usize) -> (usize, String) {
    let Some(&next) = chars.get(start + 1) else {
        return (1, codepoint_marker('\u{001B}', "ESC"));
    };
    match next {
        // CSI: ESC [ <params 0x30..=0x3F>* <intermediates 0x20..=0x2F>* <final 0x40..=0x7E>
        '[' => {
            if let Some((body_len, body)) = scan_csi_body(chars, start + 2) {
                return (2 + body_len, marker(&format!("ESC[{body}")));
            }
            (2, marker("ESC[ CSI"))
        }
        // OSC: ESC ] <printable ASCII>* (BEL | ESC \ | U+009C)
        ']' => {
            if let Some((body_and_term_len, payload, term)) = scan_osc_body(chars, start + 2) {
                return (
                    2 + body_and_term_len,
                    marker(&format!("ESC]{payload} {term}")),
                );
            }
            (2, marker("ESC] OSC"))
        }
        // Standard 2-byte Fe/Fp/Fs terminal escape controls (introducer only for string sequences).
        '\\' => (2, marker("ESC\\ ST")),
        'P' => (2, marker("ESC P DCS")),
        'X' => (2, marker("ESC X SOS")),
        '^' => (2, marker("ESC ^ PM")),
        '_' => (2, marker("ESC _ APC")),
        'c' => (2, marker("ESC c RIS")),
        '7' => (2, marker("ESC 7 DECSC")),
        '8' => (2, marker("ESC 8 DECRC")),
        'D' => (2, marker("ESC D IND")),
        'E' => (2, marker("ESC E NEL")),
        'H' => (2, marker("ESC H HTS")),
        'M' => (2, marker("ESC M RI")),
        'N' => (2, marker("ESC N SS2")),
        'O' => (2, marker("ESC O SS3")),
        '=' => (2, marker("ESC = DECKPAM")),
        '>' => (2, marker("ESC > DECKPNM")),
        // Character-set designation: ESC ( B, ESC ) 0, etc.
        '(' | ')' | '*' | '+' | '-' | '.' | '/' => {
            if let Some(&fin) = chars.get(start + 2) {
                let code = fin as u32;
                if (0x30..=0x7E).contains(&code) {
                    return (3, marker(&format!("ESC{next}{fin}")));
                }
            }
            (1, codepoint_marker('\u{001B}', "ESC"))
        }
        // Lone ESC before ordinary text (e.g. `\x1brm`): keep `rm` completely intact.
        _ => (1, codepoint_marker('\u{001B}', "ESC")),
    }
}

/// Parses an 8-bit CSI (`U+009B`) sequence.
fn parse_csi_8bit(chars: &[char], start: usize) -> (usize, String) {
    if let Some((body_len, body)) = scan_csi_body(chars, start + 1) {
        return (1 + body_len, marker(&format!("U+009B CSI {body}")));
    }
    (1, codepoint_marker('\u{009B}', "CSI"))
}

/// Parses an 8-bit OSC (`U+009D`) sequence.
fn parse_osc_8bit(chars: &[char], start: usize) -> (usize, String) {
    if let Some((body_and_term_len, payload, term)) = scan_osc_body(chars, start + 1) {
        return (
            1 + body_and_term_len,
            marker(&format!("U+009D OSC {payload} {term}")),
        );
    }
    (1, codepoint_marker('\u{009D}', "OSC"))
}

/// Scans CSI parameter + intermediate + final bytes starting at `chars[pos]`.
/// Returns `Some((consumed, text))` only when a valid final byte (`0x40..=0x7E`) is found within
/// [`MAX_ESCAPE_SEQ_CHARS`].
fn scan_csi_body(chars: &[char], pos: usize) -> Option<(usize, String)> {
    let mut i = pos;
    let limit = (pos + MAX_ESCAPE_SEQ_CHARS).min(chars.len());
    while i < limit && (0x30..=0x3F).contains(&(chars[i] as u32)) {
        i += 1;
    }
    while i < limit && (0x20..=0x2F).contains(&(chars[i] as u32)) {
        i += 1;
    }
    if i < limit && (0x40..=0x7E).contains(&(chars[i] as u32)) {
        let text: String = chars[pos..=i].iter().collect();
        return Some((i - pos + 1, text));
    }
    None
}

/// Scans a short, pure printable-ASCII OSC body up to BEL (`U+0007`), 7-bit ST (`ESC \`), or
/// 8-bit ST (`U+009C`). Returns `None` if unterminated, longer than [`MAX_ESCAPE_SEQ_CHARS`], or
/// containing any non-ASCII/control character, so the caller emits only the OSC introducer and
/// inspects every payload character individually.
fn scan_osc_body(chars: &[char], pos: usize) -> Option<(usize, String, &'static str)> {
    let limit = (pos + MAX_ESCAPE_SEQ_CHARS).min(chars.len());
    let mut i = pos;
    while i < limit {
        let ch = chars[i];
        if ch == '\u{0007}' {
            let payload: String = chars[pos..i].iter().collect();
            return Some((i - pos + 1, payload, "BEL"));
        }
        if ch == '\u{009C}' {
            let payload: String = chars[pos..i].iter().collect();
            return Some((i - pos + 1, payload, "ST"));
        }
        if ch == '\u{001B}' && chars.get(i + 1) == Some(&'\\') {
            let payload: String = chars[pos..i].iter().collect();
            return Some((i - pos + 2, payload, "ST"));
        }
        let code = ch as u32;
        if !(0x20..=0x7E).contains(&code) {
            return None;
        }
        i += 1;
    }
    None
}

/// Returns a visible labelled marker for any single character that can hide, spoof, reorder, or
/// control approval text; returns `None` for ordinary visible characters, tab, and newline.
fn special_char_marker(ch: char) -> Option<String> {
    let cp = ch as u32;
    // Allow ordinary tab and newline; flag all other C0 controls, DEL, and C1 controls.
    if ch == '\t' || ch == '\n' {
        return None;
    }
    if cp <= 0x1F {
        let name = match cp {
            0x00 => "NUL",
            0x01 => "SOH",
            0x02 => "STX",
            0x03 => "ETX",
            0x04 => "EOT",
            0x05 => "ENQ",
            0x06 => "ACK",
            0x07 => "BEL",
            0x08 => "BS",
            0x0B => "VT",
            0x0C => "FF",
            0x0D => "CR",
            0x0E => "SO",
            0x0F => "SI",
            0x10 => "DLE",
            0x11 => "DC1",
            0x12 => "DC2",
            0x13 => "DC3",
            0x14 => "DC4",
            0x15 => "NAK",
            0x16 => "SYN",
            0x17 => "ETB",
            0x18 => "CAN",
            0x19 => "EM",
            0x1A => "SUB",
            0x1B => "ESC",
            0x1C => "FS",
            0x1D => "GS",
            0x1E => "RS",
            0x1F => "US",
            _ => unreachable!(),
        };
        return Some(codepoint_marker(ch, name));
    }
    if cp == 0x7F {
        return Some(codepoint_marker(ch, "DEL"));
    }
    if (0x80..=0x9F).contains(&cp) {
        let name = match cp {
            0x80 => "PAD",
            0x81 => "HOP",
            0x82 => "BPH",
            0x83 => "NBH",
            0x84 => "IND",
            0x85 => "NEL",
            0x86 => "SSA",
            0x87 => "ESA",
            0x88 => "HTS",
            0x89 => "HTJ",
            0x8A => "VTS",
            0x8B => "PLD",
            0x8C => "PLU",
            0x8D => "RI",
            0x8E => "SS2",
            0x8F => "SS3",
            0x90 => "DCS",
            0x91 => "PU1",
            0x92 => "PU2",
            0x93 => "STS",
            0x94 => "CCH",
            0x95 => "MW",
            0x96 => "SPA",
            0x97 => "EPA",
            0x98 => "SOS",
            0x99 => "SGCI",
            0x9A => "SCI",
            0x9B => "CSI",
            0x9C => "ST",
            0x9D => "OSC",
            0x9E => "PM",
            0x9F => "APC",
            _ => unreachable!(),
        };
        return Some(codepoint_marker(ch, name));
    }

    // Fast path for ordinary printable ASCII (`0x20..=0x7E`).
    if cp < 0xA0 {
        return None;
    }

    // Named bidi controls, zero-width/format chars, unusual spaces, and invisible fillers.
    let named = match cp {
        // Unusual / non-ASCII spaces and invisible line/paragraph separators.
        0x00A0 => Some("NBSP"),
        0x1680 => Some("OSPM"),
        0x2000 => Some("NQSP"),
        0x2001 => Some("MQSP"),
        0x2002 => Some("ENSP"),
        0x2003 => Some("EMSP"),
        0x2004 => Some("3/MSP"),
        0x2005 => Some("4/MSP"),
        0x2006 => Some("6/MSP"),
        0x2007 => Some("FSP"),
        0x2008 => Some("PSP"),
        0x2009 => Some("THSP"),
        0x200A => Some("HSP"),
        0x2028 => Some("LS"),
        0x2029 => Some("PS"),
        0x202F => Some("NNBSP"),
        0x205F => Some("MMSP"),
        0x2800 => Some("BRAILLE BLANK"),
        0x3000 => Some("IDSP"),

        // Bidirectional (direction-changing) format characters (Trojan Source / spoofing).
        0x061C => Some("ALM"),
        0x200E => Some("LRM"),
        0x200F => Some("RLM"),
        0x202A => Some("LRE"),
        0x202B => Some("RLE"),
        0x202C => Some("PDF"),
        0x202D => Some("LRO"),
        0x202E => Some("RLO"),
        0x2066 => Some("LRI"),
        0x2067 => Some("RLI"),
        0x2068 => Some("FSI"),
        0x2069 => Some("PDI"),

        // Zero-width, soft hyphen, BOM, joiners, fillers, and deprecated format controls.
        0x00AD => Some("SHY"),
        0x034F => Some("CGJ"),
        0x115F => Some("HCF"),
        0x1160 => Some("HJF"),
        0x17B4 => Some("KVAQ"),
        0x17B5 => Some("KVAA"),
        0x180B => Some("FVS1"),
        0x180C => Some("FVS2"),
        0x180D => Some("FVS3"),
        0x180E => Some("MVS"),
        0x180F => Some("FVS4"),
        0x200B => Some("ZWSP"),
        0x200C => Some("ZWNJ"),
        0x200D => Some("ZWJ"),
        0x2060 => Some("WJ"),
        0x2061 => Some("FA"),
        0x2062 => Some("IT"),
        0x2063 => Some("IS"),
        0x2064 => Some("IP"),
        0x206A => Some("ISS"),
        0x206B => Some("ASS"),
        0x206C => Some("IAFS"),
        0x206D => Some("AAFS"),
        0x206E => Some("NADS"),
        0x206F => Some("NODS"),
        0x3164 => Some("HF"),
        0xFEFF => Some("BOM"),
        0xFFA0 => Some("HWHF"),
        // Unassigned code points that fonts draw as nothing (Default_Ignorable_Code_Point).
        0x2065 | 0xFFF0..=0xFFF8 => Some("INVISIBLE"),
        0xFFF9 => Some("IAA"),
        0xFFFA => Some("IAS"),
        0xFFFB => Some("IAT"),
        0xFFFC => Some("OBJ"),

        // Remaining Unicode Format (Cf) characters across Arabic, Syriac, Kaithi, Egyptian,
        // Shorthand, and Musical blocks.
        0x0600..=0x0605
        | 0x06DD
        | 0x070F
        | 0x0890..=0x0891
        | 0x08E2
        | 0x110BD
        | 0x110CD
        | 0x13430..=0x1343F
        | 0x1BCA0..=0x1BCA3
        | 0x1D173..=0x1D17A => Some("CF"),

        // Unicode noncharacters.
        0xFDD0..=0xFDEF => Some("NONCHAR"),
        _ if (cp & 0xFFFE) == 0xFFFE => Some("NONCHAR"),
        _ => None,
    };
    if let Some(name) = named {
        return Some(codepoint_marker(ch, name));
    }

    // Variation selectors (U+FE00..=U+FE0F and U+E0100..=U+E01EF).
    if (0xFE00..=0xFE0F).contains(&cp) {
        return Some(codepoint_marker(ch, &format!("VS{}", cp - 0xFE00 + 1)));
    }
    if (0xE0100..=0xE01EF).contains(&cp) {
        return Some(codepoint_marker(ch, &format!("VS{}", cp - 0xE0100 + 17)));
    }

    // Unicode Tags block (U+E0000..=U+E007F): invisible ASCII tag smuggling.
    if (0xE0000..=0xE007F).contains(&cp) {
        if cp == 0xE0001 {
            return Some(codepoint_marker(ch, "LANG TAG"));
        }
        if cp == 0xE007F {
            return Some(codepoint_marker(ch, "CANCEL TAG"));
        }
        if (0xE0020..=0xE007E).contains(&cp) {
            let ascii = (cp - 0xE0000) as u8 as char;
            return Some(codepoint_marker(ch, &format!("TAG '{ascii}'")));
        }
        return Some(codepoint_marker(ch, "TAG"));
    }

    // The rest of U+E0000..=U+E0FFF: unassigned, and drawn as nothing by fonts
    // (Default_Ignorable_Code_Point), so 3,600 more invisible values that could carry data.
    if (0xE0000..=0xE0FFF).contains(&cp) {
        return Some(codepoint_marker(ch, "INVISIBLE"));
    }

    None
}
