//! How a reply is written for its trip over an approved pair or mesh link.

use super::pairs::Reply;
use anyhow::{Context, Result};
use ghostex_pair_route::MESSAGE_LIMIT;
use serde::{Deserialize, Serialize};

/// Starts a reply whose body travels as it is. The older form is a JSON array and starts with `[`.
const AS_BYTES: &[u8; 4] = b"GXR2";

#[derive(Serialize, Deserialize)]
struct Head {
    status: u16,
    kind: Option<String>,
}

/// CDXC:RemotePairing 2026-12-24 WHY:
/// A reply used to travel as JSON, which writes every byte of its body as a number: 3.4 times the
/// size. A 6.6 MB chat list became 22.5 MB, over the link's 16 MiB limit, so the connection closed
/// without an answer and the other computer said this one was off. A caller that sets `bytes` in
/// its `Call` gets the body as it is; one from before this doesn't, and gets the JSON it can
/// read. A reply that still doesn't fit is answered with a refusal that says so.
pub(super) fn write(reply: &Reply, bytes: bool, computer: &str) -> Result<Vec<u8>> {
    let written = encode(reply, bytes)?;
    if written.len() <= MESSAGE_LIMIT {
        return Ok(written);
    }
    let fits_as_bytes = !bytes && encode(reply, true)?.len() <= MESSAGE_LIMIT;
    let next = if fits_as_bytes {
        "Update Ghostex on this computer and try again."
    } else {
        "Ask for less, such as one chat or only open ones."
    };
    let message = format!(
        "{computer} answered, but its answer ({} MB) is too big to send. {next}",
        reply.2.len().div_ceil(1_000_000)
    );
    let error = crate::protocol::rpc_error("answerTooBig", message, None);
    let refusal = (
        413,
        Some("application/json".into()),
        serde_json::to_vec(&error)?,
    );
    encode(&refusal, bytes)
}

fn encode(reply: &Reply, bytes: bool) -> Result<Vec<u8>> {
    if !bytes {
        return Ok(serde_json::to_vec(reply)?);
    }
    let (status, kind, body) = reply;
    let head = serde_json::to_vec(&Head {
        status: *status,
        kind: kind.clone(),
    })?;
    let mut out = Vec::with_capacity(AS_BYTES.len() + 4 + head.len() + body.len());
    out.extend_from_slice(AS_BYTES);
    out.extend_from_slice(&u32::try_from(head.len())?.to_be_bytes());
    out.extend_from_slice(&head);
    out.extend_from_slice(body);
    Ok(out)
}

/// Reads either form: a computer from before 2026-12-24 always answers with JSON.
pub(super) fn read(reply: &[u8]) -> Result<Reply> {
    let Some(rest) = reply.strip_prefix(AS_BYTES) else {
        return Ok(serde_json::from_slice(reply)?);
    };
    let (len, rest) = rest.split_first_chunk::<4>().context("Cut-off reply.")?;
    let (head, body) = rest
        .split_at_checked(u32::from_be_bytes(*len) as usize)
        .context("Cut-off reply.")?;
    let head: Head = serde_json::from_slice(head)?;
    Ok((head.status, head.kind, body.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(size: usize) -> Reply {
        (200, Some("application/json".into()), vec![b'x'; size])
    }

    #[test]
    fn a_busy_computers_chat_list_fits_and_an_older_caller_is_told_why_not() {
        // m7-arch's list on 2026-12-24: 630 chats in 513 projects.
        let reply = list(6_612_258);
        assert!(serde_json::to_vec(&reply).unwrap().len() > MESSAGE_LIMIT);
        let sent = write(&reply, true, "Desk").unwrap();
        assert!(sent.len() < reply.2.len() + 200);
        assert_eq!(read(&sent).unwrap(), reply);

        // What a caller from before this reads: `serde_json::from_slice::<Reply>`.
        let old = write(&reply, false, "Desk").unwrap();
        let (status, _, body): Reply = serde_json::from_slice(&old).unwrap();
        let body = String::from_utf8(body).unwrap();
        assert_eq!(status, 413);
        assert!(body.contains("Desk answered") && body.contains("Update Ghostex"));
        let small = list(10);
        let old = write(&small, false, "Desk").unwrap();
        assert_eq!(serde_json::from_slice::<Reply>(&old).unwrap(), small);
        assert_eq!(read(&old).unwrap(), small);
    }

    #[test]
    fn a_reply_that_never_fits_says_so_and_a_cut_off_one_is_refused() {
        let sent = write(&list(MESSAGE_LIMIT), true, "Desk").unwrap();
        let (status, _, body) = read(&sent).unwrap();
        assert_eq!(status, 413);
        assert!(String::from_utf8(body).unwrap().contains("Ask for less"));
        let sent = write(&list(3), true, "Desk").unwrap();
        for end in 4..sent.len() - 3 {
            assert!(read(&sent[..end]).is_err());
        }
    }
}
