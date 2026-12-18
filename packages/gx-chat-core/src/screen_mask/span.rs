//! One masked stretch of text.

/// What a masked stretch held, which decides how its mask looks ("keep the kind, hide the body").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskKind {
    /// A key or token; `keep` bytes of its known prefix (`sk-ant-`) stay readable.
    Key,
    /// `local@domain.tld`.
    Email,
    /// `user@host` without a dot in the host (an SSH target).
    Target,
    Ipv4,
    Ipv6,
    /// A JSON Web Token (`eyJ…`).
    Jwt,
    /// This computer's home folder (`/home/<user>`): shown as `~`.
    HomeFolder,
    /// A value Ghostex knows is private (an account name, host, pairing code, passcode).
    Known,
    /// The value of `NAME=value` with a secret-sounding name, a secret link parameter, a
    /// password in a link, or what follows `Bearer`.
    Value,
    /// The body of a `-----BEGIN … PRIVATE KEY-----` block.
    PrivateKey,
    /// A reference link's label or identifier, or its definition's label, holding a mask: every
    /// label of one identifier draws the same, and each identifier (`group`) differently.
    Reference(u32),
}

/// A byte range of the text to mask, on char boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaskSpan {
    pub start: usize,
    pub end: usize,
    /// Bytes at the start that stay readable (a key's prefix, the folders above the user name).
    pub keep: usize,
    pub kind: MaskKind,
}

impl MaskSpan {
    pub(crate) fn new(start: usize, end: usize, keep: usize, kind: MaskKind) -> Self {
        Self {
            start,
            end,
            keep,
            kind,
        }
    }
}

/// `spans` sorted, with overlapping ones joined (the earlier one's kind and kept prefix win).
pub(crate) fn merge(mut spans: Vec<MaskSpan>) -> Vec<MaskSpan> {
    spans.retain(|span| span.end > span.start);
    // At one place, the longer stretch first; at the same length the more specific kind (a key's
    // prefix, a JWT) wins over a plain value, so `API_KEY=sk-ant-…` still shows `sk-ant-`.
    spans.sort_by_key(|span| {
        (
            span.start,
            std::cmp::Reverse(span.end),
            span.kind == MaskKind::Value,
        )
    });
    let mut out: Vec<MaskSpan> = Vec::with_capacity(spans.len());
    for span in spans {
        match out.last_mut() {
            Some(last) if span.start < last.end => {
                if span.end > last.end {
                    last.end = span.end;
                    // A longer stretch than its kind describes is drawn as a plain mask.
                    if last.kind != span.kind {
                        last.kind = MaskKind::Value;
                        last.keep = 0;
                    }
                }
            }
            _ => out.push(span),
        }
    }
    out
}
