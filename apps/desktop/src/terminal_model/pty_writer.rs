//! The thread that writes into a terminal's PTY.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long what the user types waits at most for the attach client.
const CLIENT_READS_WITHIN: Duration = Duration::from_secs(20);
const LOOKS_AGAIN: Duration = Duration::from_millis(20);

pub(super) struct PtyWriteRequest {
    pub(super) bytes: Vec<u8>,
    /// The terminal's own answer to a question of the console or the program.
    pub(super) reply: bool,
}

/// Writes until the terminal is gone. With `client_reads`, input waits until that is true.
///
/// CDXC:Terminal 2027-01-01 WHY:
/// On Windows a viewer is a PowerShell that starts `wmx attach`. Until that reads the console, Ctrl+C ends the PowerShell and arrow keys are dropped, so what is typed waits. Answers don't: ConPTY asks where the cursor is before it starts anything, so holding that one back would hold up the start itself.
pub(super) fn write_requests(
    requests: &mpsc::Receiver<Option<PtyWriteRequest>>,
    client_reads: Option<Arc<AtomicBool>>,
    mut write: impl FnMut(&[u8]),
) {
    let mut gate = client_reads.map(|reads| (reads, Instant::now() + CLIENT_READS_WITHIN));
    let mut held: Vec<Vec<u8>> = Vec::new();
    loop {
        if gate
            .as_ref()
            .is_some_and(|(reads, until)| reads.load(Ordering::Acquire) || Instant::now() >= *until)
        {
            gate = None;
        }
        if gate.is_none() {
            for bytes in held.drain(..) {
                write(&bytes);
            }
        }
        let request = if held.is_empty() {
            requests.recv().ok()
        } else {
            match requests.recv_timeout(LOOKS_AGAIN) {
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                request => request.ok(),
            }
        };
        let Some(Some(request)) = request else {
            return;
        };
        if gate.is_some() && !request.reply {
            held.push(request.bytes);
        } else {
            write(&request.bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_waits_for_the_client_in_order_and_replies_do_not() {
        let (send, requests) = mpsc::channel();
        let (wrote, written) = mpsc::channel();
        let reads = Arc::new(AtomicBool::new(false));
        let client_reads = Some(Arc::clone(&reads));
        let writer = std::thread::spawn(move || {
            write_requests(&requests, client_reads, |bytes| {
                wrote.send(bytes.to_vec()).unwrap();
            });
        });
        let ask = |bytes: &[u8], reply| {
            let bytes = bytes.to_vec();
            send.send(Some(PtyWriteRequest { bytes, reply })).unwrap();
        };
        let next = || written.recv_timeout(Duration::from_secs(5)).unwrap();
        ask(b"l", false);
        ask(b"s", false);
        ask(b"cursor", true);
        assert_eq!(next(), b"cursor");
        assert!(written.try_recv().is_err());
        reads.store(true, Ordering::Release);
        ask(b"\r", false);
        assert_eq!([next(), next(), next()], [b"l", b"s", b"\r"]);
        send.send(None).unwrap();
        writer.join().unwrap();
        assert!(written.recv().is_err());
    }
}
