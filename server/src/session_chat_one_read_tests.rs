//! What nobody can see in the app: whether a second read of a chat runs beside the first, and
//! whether a read nobody waits for ends.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use super::*;

type Reads = OneRead<&'static str, usize>;

fn reads() -> &'static Reads {
    Box::leak(Box::new(OneRead::new()))
}

/// A read that goes on piece by piece until told to finish, and says how it ended.
struct Slow {
    started: AtomicUsize,
    finish: AtomicBool,
    ended: mpsc::Sender<&'static str>,
}

fn slow() -> (Arc<Slow>, mpsc::Receiver<&'static str>) {
    let (ended, heard) = mpsc::channel();
    let slow = Slow {
        started: AtomicUsize::new(0),
        finish: AtomicBool::new(false),
        ended,
    };
    (Arc::new(slow), heard)
}

fn read(slow: &Arc<Slow>) -> impl FnOnce() -> usize + Send + 'static {
    let slow = Arc::clone(slow);
    move || {
        let turn = slow.started.fetch_add(1, Ordering::SeqCst) + 1;
        loop {
            if keep_reading().is_err() {
                let _ = slow.ended.send("given up");
                return 0;
            }
            if slow.finish.load(Ordering::SeqCst) {
                let _ = slow.ended.send("finished");
                return turn;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

async fn begun(slow: &Slow, times: usize) {
    while slow.started.load(Ordering::SeqCst) < times {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

/// Makes it look as if nobody had waited for the read for `ago`.
fn left_alone_since(progress: &ReadProgress, ago: Duration) {
    *progress.waited() = Waited::NobodySince(now_epoch_ms() - ago.as_millis() as i64);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn everyone_who_asks_while_a_read_runs_gets_its_answer() {
    let (slow, _heard) = slow();
    let reads = reads();
    let first = reads.join_or_start("chat", read(&slow));
    begun(&slow, 1).await;
    let second = reads.join_or_start("chat", read(&slow));
    // Another chat has a read of its own.
    let other = reads.join_or_start("other", read(&slow));
    begun(&slow, 2).await;
    slow.finish.store(true, Ordering::SeqCst);
    let first = first.answer().await.unwrap();
    assert_eq!(*first, 1);
    assert!(Arc::ptr_eq(&first, &second.answer().await.unwrap()));
    assert_eq!(*other.answer().await.unwrap(), 2);
    assert_eq!(slow.started.load(Ordering::SeqCst), 2);
    // The file may have changed since: whoever asks after the answer gets a new read.
    let later = reads.join_or_start("chat", read(&slow));
    assert_eq!(*later.answer().await.unwrap(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whoever_asks_again_takes_up_the_read_that_was_left() {
    let (slow, _heard) = slow();
    let reads = reads();
    // What a follower that is ended, or an app that hangs up, leaves behind.
    let left = tokio::spawn(reads.join_or_start("chat", read(&slow)).answer());
    begun(&slow, 1).await;
    left.abort();
    assert!(left.await.is_err());
    let again = reads.join_or_start("chat", read(&slow));
    slow.finish.store(true, Ordering::SeqCst);
    assert_eq!(*again.answer().await.unwrap(), 1);
    assert_eq!(slow.started.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_nobody_waits_for_ends_and_is_not_joined() {
    let (slow, heard) = slow();
    let reads = reads();
    let left = reads.join_or_start("chat", read(&slow));
    begun(&slow, 1).await;
    let progress = left.progress();
    // Somebody waits, however long it takes.
    assert_eq!(*progress.waited(), Waited::By(1));
    drop(left);
    // Left a moment ago: it goes on, for the one who asks again, also after the longest pause of
    // an app (30 s).
    assert!(matches!(*progress.waited(), Waited::NobodySince(_)));
    left_alone_since(&progress, Duration::from_secs(31));
    assert!(heard.recv_timeout(Duration::from_millis(100)).is_err());
    left_alone_since(&progress, NOBODY_WAITS_FOR + Duration::from_secs(1));
    assert_eq!(
        heard.recv_timeout(Duration::from_secs(5)).unwrap(),
        "given up"
    );
    let next = reads.join_or_start("chat", read(&slow));
    slow.finish.store(true, Ordering::SeqCst);
    assert_eq!(*next.answer().await.unwrap(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stuck_read_still_answers_but_nobody_new_waits_for_it() {
    let (slow, _heard) = slow();
    let reads = reads();
    let (go_on, wait) = mpsc::channel::<()>();
    let stuck = reads.join_or_start("chat", move || {
        let _ = wait.recv();
        7
    });
    while stuck.progress().still_for_ms().is_none() {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    stuck.progress().moved_at_ms.store(
        now_epoch_ms() - STUCK_AFTER.as_millis() as i64 - 1_000,
        Ordering::SeqCst,
    );
    let fresh = reads.join_or_start("chat", read(&slow));
    begun(&slow, 1).await;
    go_on.send(()).unwrap();
    assert_eq!(*stuck.answer().await.unwrap(), 7);
    // The stuck one's end leaves the fresh one on the list.
    let joined = reads.join_or_start("chat", read(&slow));
    slow.finish.store(true, Ordering::SeqCst);
    assert!(Arc::ptr_eq(
        &fresh.answer().await.unwrap(),
        &joined.answer().await.unwrap()
    ));
}

/// Two wait for a read that was stuck and lost its place; one of them leaves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replaced_read_goes_on_for_the_one_who_still_waits() {
    let (slow, _heard) = slow();
    let reads = reads();
    let stays = reads.join_or_start("chat", read(&slow));
    let leaves = reads.join_or_start("chat", read(&slow));
    let progress = stays.progress();
    assert_eq!(*progress.waited(), Waited::By(2));
    reads.running().clear();
    let fresh = reads.join_or_start("chat", || 5);
    drop(leaves);
    assert_eq!(*progress.waited(), Waited::By(1));
    slow.finish.store(true, Ordering::SeqCst);
    assert_eq!(*stays.answer().await.unwrap(), 1);
    assert_eq!(*fresh.answer().await.unwrap(), 5);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panic_answers_nothing_and_the_next_one_reads_again() {
    let reads = reads();
    let failed = reads.join_or_start("chat", || panic!("a line it could not read"));
    assert!(failed.answer().await.is_none());
    let next = reads.join_or_start("chat", || 5);
    assert_eq!(*next.answer().await.unwrap(), 5);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_for_one_ends_with_the_one_who_asked() {
    let (slow, heard) = slow();
    let progress = Arc::new(ReadProgress::default());
    let asked = tokio::spawn(read_for_one(Arc::clone(&progress), read(&slow)));
    begun(&slow, 1).await;
    asked.abort();
    assert_eq!(
        heard.recv_timeout(Duration::from_secs(5)).unwrap(),
        "given up"
    );
}

/// The follower's side: a read that moves is progress, one that stopped is not.
#[test]
fn a_moving_read_keeps_its_follower_from_being_started_again() {
    let deadline = Duration::from_secs(45);
    let ago = |seconds: i64| now_epoch_ms() - seconds * 1_000;
    let heartbeat = crate::session_chat::SessionChatFollowerHeartbeat::new();
    let progress = Arc::new(ReadProgress {
        moved_at_ms: AtomicI64::new(ago(1)),
        ..ReadProgress::default()
    });
    heartbeat.reading(Arc::clone(&progress));
    heartbeat.stamp_for_test(ago(600));
    assert!(!heartbeat.is_wedged(deadline));
    progress.moved_at_ms.store(ago(60), Ordering::SeqCst);
    assert!(heartbeat.is_wedged(deadline));
    // An answered read says nothing about what the follower does next.
    progress.moved_at_ms.store(ago(1), Ordering::SeqCst);
    heartbeat.read_done();
    heartbeat.stamp_for_test(ago(60));
    assert!(heartbeat.is_wedged(deadline));
}

/// The transcript readers themselves stop at the next piece.
#[test]
fn the_transcript_reader_stops_when_nobody_waits() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("chat.jsonl");
    let row = |n: usize| {
        format!(
            "{{\"type\":\"user\",\"uuid\":\"u{n}\",\"message\":{{\"role\":\"user\",\"content\":\"{}\"}}}}\n",
            "word ".repeat(200)
        )
    };
    std::fs::write(&path, (0..400).map(row).collect::<String>()).unwrap();
    let tail = || {
        crate::session_chat_tail::read_session_chat_transcript_tail_file(
            &path,
            300,
            crate::session_chat::decode_claude_transcript_line,
            false,
            None,
            None,
            None,
        )
    };
    let progress = Arc::new(ReadProgress::default());
    assert!(!within(&progress, tail).unwrap().messages.is_empty());
    progress.give_up();
    assert!(within(&progress, tail).is_err());
    // Any other reader of the same thread afterwards is not affected.
    assert!(tail().is_ok());
}
