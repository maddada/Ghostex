use super::*;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

fn make_budget_kept(bytes: u64, used: Instant) -> Kept {
    Kept {
        version: TranscriptFileVersion {
            identity: "1:1".to_string(),
            size: 1000,
            mtime_ms: 10,
            ctime_ms: 10,
        },
        rewinds: 0,
        omp_sidecar_len: 0,
        limit: 20,
        pictures: DecodePictures::Skip,
        picture_gen: 0,
        page: std::sync::Arc::new(SessionChatTailPage::NotFound),
        bytes,
        growth: None,
        asked: 20,
        used,
    }
}

fn live_key(idx: usize) -> Key {
    Key {
        agent: std::mem::discriminant(&SessionChatTranscriptAgent::Claude),
        path: PathBuf::from(format!("/tmp/live-budget-{idx}.jsonl")),
        before_offset: None,
        codex_limit: None,
        pictures_resolved: false,
    }
}

fn historical_key(idx: usize, offset: u64) -> Key {
    Key {
        agent: std::mem::discriminant(&SessionChatTranscriptAgent::Claude),
        path: PathBuf::from(format!("/tmp/hist-budget-{idx}.jsonl")),
        before_offset: Some(offset),
        codex_limit: None,
        pictures_resolved: false,
    }
}

fn test_tail_page(
    path: &Path,
    limit: usize,
    before_offset: Option<u64>,
    read: impl FnOnce() -> std::io::Result<(SessionChatTailPage, Option<TailGrowth>)>,
) -> std::io::Result<std::sync::Arc<SessionChatTailPage>> {
    tail_page(
        SessionChatTranscriptAgent::Claude,
        path,
        limit,
        before_offset,
        DecodePictures::Skip,
        Location::caller(),
        read,
    )
}

fn empty_budget_page(has_more: bool, before_offset: u64) -> SessionChatTailPage {
    SessionChatTailPage::Page {
        codex_stats: None,
        messages: Vec::new(),
        lifecycle: None,
        has_more,
        before_offset,
    }
}

/// Regression test that fails under the old `KEPT_ANSWERS = 256` cap:
/// More than 256 live tails (300) plus an opened older history page (`before_offset: Some(_)`)
/// must stay cached while they fit in memory, so re-reading both the history page and earlier
/// live tails costs 0 disk reads.
#[test]
fn more_than_256_live_tails_and_opened_history_page_stay_cached_without_rereading() {
    for attempt in 0..4 {
        let done = with_isolated_cache(|| {
            let start_rewinds =
                crate::session_chat_rewind_state::session_chat_pending_rewind_generation();
            let dir = tempfile::tempdir().expect("tempdir");

            // Create a transcript with two turns so `before_offset` sits inside the file (< len).
            let hist_path = dir.path().join("opened-history.jsonl");
            let u1 = json!({
                "type": "user",
                "uuid": "u1",
                "parentUuid": null,
                "timestamp": "2026-12-30T00:00:00.000Z",
                "message": {"role": "user", "content": "older turn"}
            });
            let a1 = json!({
                "type": "assistant",
                "uuid": "a1",
                "parentUuid": "u1",
                "timestamp": "2026-12-30T00:00:01.000Z",
                "message": {"role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": "older answer"}]}
            });
            let u2 = json!({
                "type": "user",
                "uuid": "u2",
                "parentUuid": "a1",
                "timestamp": "2026-12-30T00:00:02.000Z",
                "message": {"role": "user", "content": "newer turn"}
            });
            std::fs::write(&hist_path, format!("{u1}\n{a1}\n{u2}\n")).unwrap();
            let hist_offset = std::fs::metadata(&hist_path).unwrap().len() / 2;

            // Read 300 distinct live tails (well past the old 256 cap).
            let mut live_paths = Vec::with_capacity(360);
            let live_reads = AtomicUsize::new(0);
            for idx in 0..300 {
                let path = dir.path().join(format!("chat-{idx}.jsonl"));
                std::fs::write(&path, format!("{u1}\n")).unwrap();
                let _ = test_tail_page(&path, 20, None, || {
                    live_reads.fetch_add(1, Ordering::SeqCst);
                    Ok((empty_budget_page(false, 0), None))
                })
                .unwrap();
                live_paths.push(path);
            }

            // Open an older history page while >256 live tails are already cached, then read it again.
            let hist_reads = AtomicUsize::new(0);
            let read_hist = || {
                test_tail_page(&hist_path, 10, Some(hist_offset), || {
                    hist_reads.fetch_add(1, Ordering::SeqCst);
                    Ok((empty_budget_page(true, hist_offset), None))
                })
                .unwrap()
            };
            let first_hist = read_hist();

            // Sweep another 60 live tails of unopened chats after opening the history page.
            for idx in 300..360 {
                let path = dir.path().join(format!("chat-{idx}.jsonl"));
                std::fs::write(&path, format!("{u1}\n")).unwrap();
                let _ = test_tail_page(&path, 20, None, || {
                    live_reads.fetch_add(1, Ordering::SeqCst);
                    Ok((empty_budget_page(false, 0), None))
                })
                .unwrap();
                live_paths.push(path);
            }

            // Re-reading the opened history page AND the earliest live tails must all hit cache.
            let second_hist = read_hist();
            let live_rereads = AtomicUsize::new(0);
            for path in &live_paths[..20] {
                let _ = test_tail_page(path, 20, None, || {
                    live_rereads.fetch_add(1, Ordering::SeqCst);
                    Ok((empty_budget_page(false, 0), None))
                })
                .unwrap();
            }

            if crate::session_chat_rewind_state::session_chat_pending_rewind_generation()
                != start_rewinds
                && attempt < 3
            {
                return false;
            }
            assert_eq!(live_reads.load(Ordering::SeqCst), 360);
            assert_eq!(
                hist_reads.load(Ordering::SeqCst),
                1,
                "second read of opened history page must hit cache even with 360 live tails"
            );
            assert!(std::sync::Arc::ptr_eq(&first_hist, &second_hist));
            assert_eq!(
                live_rereads.load(Ordering::SeqCst),
                0,
                "earliest live tails must remain cached past 256 chats while within LIVE_PAGES_BYTES"
            );
            true
        });
        if done {
            return;
        }
    }
}

#[test]
fn live_tails_overflowing_live_budget_never_evict_opened_historical_pages() {
    let mut map = HashMap::new();
    let base = Instant::now();

    // Insert 4 opened historical pages (8 MiB total <= 12 MiB HISTORICAL_PAGES_BYTES).
    let hist_keys: Vec<Key> = (0..4).map(|i| historical_key(i, 500)).collect();
    for (i, key) in hist_keys.iter().enumerate() {
        map.insert(
            key.clone(),
            make_budget_kept(2 * 1024 * 1024, base + Duration::from_secs(i as u64)),
        );
        trim(&mut map, key);
    }

    // Flood 500 live tails (500 * 128 KiB = 62.5 MiB > 36 MiB LIVE_PAGES_BYTES).
    for i in 0..500 {
        let key = live_key(i);
        map.insert(
            key.clone(),
            make_budget_kept(128 * 1024, base + Duration::from_secs(10 + i as u64)),
        );
        trim(&mut map, &key);
    }

    // Every opened historical page must survive; live tails must stay strictly within LIVE_PAGES_BYTES.
    for key in &hist_keys {
        assert!(
            map.contains_key(key),
            "live tails must never evict opened historical page {:?}",
            key.path
        );
    }
    let live_bytes: u64 = map
        .iter()
        .filter(|(k, _)| k.before_offset.is_none())
        .map(|(_, e)| e.bytes)
        .sum();
    let hist_bytes: u64 = map
        .iter()
        .filter(|(k, _)| k.before_offset.is_some())
        .map(|(_, e)| e.bytes)
        .sum();
    assert!(live_bytes <= LIVE_PAGES_BYTES);
    assert_eq!(hist_bytes, 8 * 1024 * 1024);
    assert!(live_bytes + hist_bytes <= KEPT_BYTES);
}

#[test]
fn historical_walks_stay_within_historical_budget_and_never_evict_live_tails() {
    let mut map = HashMap::new();
    let base = Instant::now();

    // Insert 400 small live tails (400 * 64 KiB = 25 MiB <= 36 MiB LIVE_PAGES_BYTES).
    let live_keys: Vec<Key> = (0..400).map(live_key).collect();
    for (i, key) in live_keys.iter().enumerate() {
        map.insert(
            key.clone(),
            make_budget_kept(64 * 1024, base + Duration::from_secs(i as u64)),
        );
        trim(&mut map, key);
    }

    // Walk 30 historical pages (30 * 1 MiB = 30 MiB > 12 MiB HISTORICAL_PAGES_BYTES).
    for i in 0..30 {
        let key = historical_key(i, 1000);
        map.insert(
            key.clone(),
            make_budget_kept(1024 * 1024, base + Duration::from_secs(500 + i as u64)),
        );
        trim(&mut map, &key);
    }

    // Zero live tails evicted; historical tier bounded strictly to 12 MiB.
    for key in &live_keys {
        assert!(
            map.contains_key(key),
            "historical pages must never evict live tail {:?}",
            key.path
        );
    }
    let hist_bytes: u64 = map
        .iter()
        .filter(|(k, _)| k.before_offset.is_some())
        .map(|(_, e)| e.bytes)
        .sum();
    assert!(hist_bytes <= HISTORICAL_PAGES_BYTES);
    assert!(map.contains_key(&historical_key(29, 1000)));
}

#[test]
fn large_live_pages_and_empty_not_found_pages_respect_memory_budgets() {
    let mut map = HashMap::new();
    let base = Instant::now();

    // Two >9 MiB large live pages (12 MiB each = 24 MiB <= 27 MiB LARGE_PAGES_BYTES) coexist.
    let large_a = live_key(1);
    let large_b = live_key(2);
    map.insert(
        large_a.clone(),
        make_budget_kept(12 * 1024 * 1024, base + Duration::from_secs(1)),
    );
    trim(&mut map, &large_a);
    map.insert(
        large_b.clone(),
        make_budget_kept(12 * 1024 * 1024, base + Duration::from_secs(2)),
    );
    trim(&mut map, &large_b);
    assert!(map.contains_key(&large_a));
    assert!(map.contains_key(&large_b));

    // A single 30 MiB large live page (>27 MiB LARGE_PAGES_BYTES, <=36 MiB LIVE_PAGES_BYTES)
    // evicts older large/small live pages down to <= LIVE_PAGES_BYTES and keeps itself.
    let small = live_key(3);
    map.insert(
        small.clone(),
        make_budget_kept(8 * 1024 * 1024, base + Duration::from_secs(3)),
    );
    trim(&mut map, &small);
    let huge = live_key(4);
    map.insert(
        huge.clone(),
        make_budget_kept(30 * 1024 * 1024, base + Duration::from_secs(4)),
    );
    trim(&mut map, &huge);
    assert!(map.contains_key(&huge));
    let live_bytes: u64 = map.values().map(|e| e.bytes).sum();
    assert!(live_bytes <= LIVE_PAGES_BYTES);

    // Even empty / NotFound pages charge >= ENTRY_OVERHEAD_BYTES so they cannot grow unboundedly.
    let not_found_bytes = entry_bytes(&live_key(99), &SessionChatTailPage::NotFound);
    assert!(not_found_bytes >= ENTRY_OVERHEAD_BYTES);
    assert_eq!(LIVE_PAGES_BYTES + HISTORICAL_PAGES_BYTES, KEPT_BYTES);
}
