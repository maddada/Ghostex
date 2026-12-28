//! Synthetic benchmark for W130: measures Claude JSONL transcript re-read
//! throughput (`rchar` MB/s), `read()` syscalls/s (`syscr`), and CPU cores
//! across 48 synthetic Claude sessions (large + medium, idle + growing, plus
//! oversized >16 MB record and same-size mtime bump edge cases).
//!
//! Run on a cloud box in `--release`:
//!   cd server && box-build --no-fallback cargo test --release --lib \
//!     server::tests::transcript_reread_bench::bench_claude_transcript_rereads_w130 \
//!     -- --ignored --nocapture

use super::*;
use crate::session_chat::SessionChatTranscriptAgent;
use crate::session_chat_tail::{read_session_chat_tail_page, SessionChatTailPage};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

#[derive(Clone, Copy, Default)]
struct ProcMetrics {
    rchar: u64,
    syscr: u64,
    cpu_secs: f64,
}

#[cfg(target_os = "linux")]
fn read_proc_io() -> (u64, u64) {
    let Ok(text) = std::fs::read_to_string("/proc/self/io") else {
        return (0, 0);
    };
    let mut rchar = 0u64;
    let mut syscr = 0u64;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("rchar:") {
            rchar = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("syscr:") {
            syscr = rest.trim().parse().unwrap_or(0);
        }
    }
    (rchar, syscr)
}

#[cfg(not(target_os = "linux"))]
fn read_proc_io() -> (u64, u64) {
    (0, 0)
}

#[cfg(unix)]
fn self_cpu_secs() -> f64 {
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut usage) != 0 {
            return 0.0;
        }
        let user = usage.ru_utime.tv_sec as f64 + usage.ru_utime.tv_usec as f64 / 1_000_000.0;
        let sys = usage.ru_stime.tv_sec as f64 + usage.ru_stime.tv_usec as f64 / 1_000_000.0;
        user + sys
    }
}

#[cfg(not(unix))]
fn self_cpu_secs() -> f64 {
    0.0
}

fn snap_metrics() -> ProcMetrics {
    let (rchar, syscr) = read_proc_io();
    ProcMetrics {
        rchar,
        syscr,
        cpu_secs: self_cpu_secs(),
    }
}

fn print_metrics(label: &str, before: ProcMetrics, wall: Duration) {
    let after = snap_metrics();
    let wall_s = wall.as_secs_f64().max(1e-6);
    let rchar_mb = after.rchar.saturating_sub(before.rchar) as f64 / (1024.0 * 1024.0);
    let syscr = after.syscr.saturating_sub(before.syscr);
    let cpu_s = (after.cpu_secs - before.cpu_secs).max(0.0);
    println!(
        "{label} wall_s={wall_s:.3} read_mb={rchar_mb:.2} read_mb_s={:.2} read_syscalls={syscr} read_syscalls_s={:.0} cpu_s={cpu_s:.3} cpu_cores={:.3}",
        rchar_mb / wall_s,
        syscr as f64 / wall_s,
        cpu_s / wall_s,
    );
}

struct SyntheticTranscript {
    project_id: String,
    session_id: String,
    session: Value,
    path: PathBuf,
    last_assistant_uuid: String,
    seq: u64,
    has_oversized: bool,
}

fn write_synthetic_claude_transcript(
    path: &Path,
    session_idx: usize,
    target_bytes: usize,
    include_oversized_line: bool,
) -> (String, u64) {
    let mut file = std::io::BufWriter::with_capacity(
        256 * 1024,
        std::fs::File::create(path).expect("create transcript"),
    );
    let mut written = 0usize;
    let mut seq = 0u64;
    let payload_chunk = "x".repeat(48 * 1024);

    let first_uuid = format!("u-{session_idx}-0");
    let first_line = format!(
        "{{\"type\":\"user\",\"uuid\":\"{first_uuid}\",\"parentUuid\":null,\"timestamp\":\"2026-12-28T10:00:00.000Z\",\"message\":{{\"role\":\"user\",\"content\":\"Synthetic W130 benchmark prompt for session {session_idx}.\"}}}}\n"
    );
    file.write_all(first_line.as_bytes()).unwrap();
    written += first_line.len();
    let mut parent = first_uuid;
    seq += 1;

    // One completed background Bash command early in the file.
    let a0 = format!("a-{session_idx}-bg");
    let bg_call = format!(
        "{{\"type\":\"assistant\",\"uuid\":\"{a0}\",\"parentUuid\":\"{parent}\",\"timestamp\":\"2026-12-28T10:00:01.000Z\",\"message\":{{\"role\":\"assistant\",\"model\":\"claude-opus-4-6\",\"usage\":{{\"input_tokens\":1200,\"cache_creation\":{{\"ephemeral_1h_input_tokens\":40000}}}},\"content\":[{{\"type\":\"tool_use\",\"id\":\"toolu_{session_idx}_bg\",\"name\":\"Bash\",\"input\":{{\"command\":\"echo build\",\"description\":\"synthetic build\",\"run_in_background\":true}}}}]}}}}\n"
    );
    file.write_all(bg_call.as_bytes()).unwrap();
    written += bg_call.len();
    parent = a0;

    let r0 = format!("r-{session_idx}-bg");
    let bg_res = format!(
        "{{\"type\":\"user\",\"uuid\":\"{r0}\",\"parentUuid\":\"{parent}\",\"timestamp\":\"2026-12-28T10:00:02.000Z\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"toolu_{session_idx}_bg\",\"content\":\"started\"}}]}},\"toolUseResult\":{{\"backgroundTaskId\":\"task_{session_idx}_0\"}}}}\n"
    );
    file.write_all(bg_res.as_bytes()).unwrap();
    written += bg_res.len();
    parent = r0;

    let n0 = format!("n-{session_idx}-bg");
    let bg_done = format!(
        "{{\"type\":\"user\",\"uuid\":\"{n0}\",\"parentUuid\":\"{parent}\",\"timestamp\":\"2026-12-28T10:00:03.000Z\",\"origin\":{{\"kind\":\"task-notification\"}},\"message\":{{\"role\":\"user\",\"content\":\"<task-notification><task-id>task_{session_idx}_0</task-id><status>completed</status><summary>done</summary></task-notification>\"}}}}\n"
    );
    file.write_all(bg_done.as_bytes()).unwrap();
    written += bg_done.len();
    parent = n0;

    while written < target_bytes {
        let a_uuid = format!("a-{session_idx}-{seq}");
        let call_id = format!("toolu_{session_idx}_{seq}");
        let a_line = format!(
            "{{\"type\":\"assistant\",\"uuid\":\"{a_uuid}\",\"parentUuid\":\"{parent}\",\"timestamp\":\"2026-12-28T10:{:02}:{:02}.000Z\",\"message\":{{\"role\":\"assistant\",\"model\":\"claude-opus-4-6\",\"usage\":{{\"input_tokens\":1000,\"cache_read_input_tokens\":120000,\"cache_creation\":{{\"ephemeral_1h_input_tokens\":5000}}}},\"content\":[{{\"type\":\"tool_use\",\"id\":\"{call_id}\",\"name\":\"Read\",\"input\":{{\"file_path\":\"/tmp/synthetic_{seq}.rs\"}}}}]}}}}\n",
            (seq / 60) % 60,
            seq % 60,
        );
        file.write_all(a_line.as_bytes()).unwrap();
        written += a_line.len();
        parent = a_uuid;

        let r_uuid = format!("r-{session_idx}-{seq}");
        let r_line = format!(
            "{{\"type\":\"user\",\"uuid\":\"{r_uuid}\",\"parentUuid\":\"{parent}\",\"timestamp\":\"2026-12-28T10:{:02}:{:02}.200Z\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"{call_id}\",\"content\":\"{payload_chunk}\"}}]}}}}\n",
            (seq / 60) % 60,
            seq % 60,
        );
        file.write_all(r_line.as_bytes()).unwrap();
        written += r_line.len();
        parent = r_uuid;

        let p_uuid = format!("p-{session_idx}-{seq}");
        let p_line = format!(
            "{{\"type\":\"progress\",\"uuid\":\"{p_uuid}\",\"parentUuid\":\"{parent}\",\"timestamp\":\"2026-12-28T10:{:02}:{:02}.400Z\",\"data\":{{\"type\":\"hook_progress\",\"hookName\":\"PostToolUse\",\"output\":\"ok\"}}}}\n",
            (seq / 60) % 60,
            seq % 60,
        );
        file.write_all(p_line.as_bytes()).unwrap();
        written += p_line.len();
        seq += 1;
    }

    if include_oversized_line {
        // 16.5 MiB line (exceeds MAX_SESSION_CHAT_TRANSCRIPT_RECORD_BYTES = 16 MiB).
        let huge_prefix = format!(
            "{{\"type\":\"file-history-snapshot\",\"uuid\":\"snap-{session_idx}\",\"parentUuid\":\"{parent}\",\"timestamp\":\"2026-12-28T10:58:00.000Z\",\"blob\":\""
        );
        file.write_all(huge_prefix.as_bytes()).unwrap();
        let block = vec![b'A'; 64 * 1024];
        for _ in 0..264 {
            file.write_all(&block).unwrap();
        }
        file.write_all(b"\"}\n").unwrap();
    }

    // Final assistant text reply + custom-title + turn_duration.
    let final_a = format!("a-{session_idx}-final");
    let final_line = format!(
        "{{\"type\":\"assistant\",\"uuid\":\"{final_a}\",\"parentUuid\":\"{parent}\",\"timestamp\":\"2026-12-28T10:59:00.000Z\",\"message\":{{\"role\":\"assistant\",\"model\":\"claude-opus-4-6\",\"stop_reason\":\"end_turn\",\"usage\":{{\"input_tokens\":1000,\"cache_read_input_tokens\":140000,\"cache_creation\":{{\"ephemeral_1h_input_tokens\":1000}}}},\"content\":[{{\"type\":\"text\",\"text\":\"Synthetic reply {session_idx} finished cleanly.\"}}]}}}}\n"
    );
    file.write_all(final_line.as_bytes()).unwrap();
    let last_assistant = final_a.clone();

    let td_line = format!(
        "{{\"type\":\"system\",\"subtype\":\"turn_duration\",\"uuid\":\"td-{session_idx}-final\",\"parentUuid\":\"{final_a}\",\"timestamp\":\"2026-12-28T10:59:01.000Z\",\"durationMs\":4200}}\n"
    );
    file.write_all(td_line.as_bytes()).unwrap();

    let title_line = format!(
        "{{\"type\":\"custom-title\",\"customTitle\":\"Synthetic Bench Session {session_idx}\"}}\n"
    );
    file.write_all(title_line.as_bytes()).unwrap();
    file.flush().unwrap();

    (last_assistant, seq + 1)
}

fn append_synthetic_turn(item: &mut SyntheticTranscript, round: usize) {
    let seq = item.seq;
    item.seq += 1;
    let u_uuid = format!("u-{}-r{round}-{seq}", item.session_id);
    let a_uuid = format!("a-{}-r{round}-{seq}", item.session_id);
    let td_uuid = format!("td-{}-r{round}-{seq}", item.session_id);
    // Real Claude attaches the next user prompt to the previous assistant UUID even after a
    // `system` `turn_duration` row hung off that assistant UUID.
    let mut file = OpenOptions::new().append(true).open(&item.path).unwrap();
    let pad = "z".repeat(4 * 1024);
    let block = format!(
        "{{\"type\":\"user\",\"uuid\":\"{u_uuid}\",\"parentUuid\":\"{}\",\"timestamp\":\"2026-12-28T11:{:02}:{:02}.000Z\",\"message\":{{\"role\":\"user\",\"content\":\"Follow-up round {round} ({seq}).\"}}}}\n\
         {{\"type\":\"assistant\",\"uuid\":\"{a_uuid}\",\"parentUuid\":\"{u_uuid}\",\"timestamp\":\"2026-12-28T11:{:02}:{:02}.500Z\",\"message\":{{\"role\":\"assistant\",\"model\":\"claude-opus-4-6\",\"stop_reason\":\"end_turn\",\"usage\":{{\"input_tokens\":900,\"cache_read_input_tokens\":145000,\"cache_creation\":{{\"ephemeral_1h_input_tokens\":800}}}},\"content\":[{{\"type\":\"text\",\"text\":\"Completed synthetic round {round}: {pad}\"}}]}}}}\n\
         {{\"type\":\"system\",\"subtype\":\"turn_duration\",\"uuid\":\"{td_uuid}\",\"parentUuid\":\"{a_uuid}\",\"timestamp\":\"2026-12-28T11:{:02}:{:02}.800Z\",\"durationMs\":900}}\n",
        item.last_assistant_uuid,
        round % 60,
        seq % 60,
        round % 60,
        seq % 60,
        round % 60,
        seq % 60,
    );
    file.write_all(block.as_bytes()).unwrap();
    file.flush().unwrap();
    item.last_assistant_uuid = a_uuid;
}

fn bump_mtime_same_size(path: &Path, round: usize) {
    if let Ok(file) = OpenOptions::new().write(true).open(path) {
        let ts = UNIX_EPOCH + Duration::from_secs(1_798_450_000 + round as u64 * 10);
        let _ = file.set_modified(ts);
    }
}

#[cfg(unix)]
struct DetachedSleepGuard {
    child: std::process::Child,
}

#[cfg(unix)]
impl Drop for DetachedSleepGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
#[ignore]
fn bench_claude_transcript_rereads_w130() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let db = open_gxserver_database(&state.paths).unwrap();
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project_id = repo
        .create_project(
            json!({ "name": "W130Bench", "path": temp.path() })
                .as_object()
                .unwrap(),
        )
        .unwrap()["projectId"]
        .as_str()
        .unwrap()
        .to_string();

    // 48 synthetic Claude transcripts (~400 MB total, matching m7-arch's big-1538.txt profile):
    // - 0:     160 MB (plus a 16.5 MB oversized line)
    // - 1..4:   32 MB each (idx 1 also contains a 16.5 MB oversized line)
    // - 4..8:   16 MB each (idle, with same-size mtime bumps between rounds)
    // - 8..48:   2 MB each (exceeding CACHED_TRANSCRIPTS=24 and MAX_REMEMBERED=32)
    // Growing set: 0..4 (160 MB + 3x32 MB) + 8..12 (4x2 MB) = 8 growing transcripts.
    // Same-size mtime-bumped idle set: 4..8 (4x16 MB idle transcripts).
    let mut items: Vec<SyntheticTranscript> = Vec::with_capacity(48);
    let mut total_corpus_bytes = 0u64;
    for idx in 0..48usize {
        let conv_id = uuid::Uuid::new_v4().to_string();
        let path = temp.path().join(format!("claude-{idx:02}-{conv_id}.jsonl"));
        let target_bytes = if idx == 0 {
            160 * 1024 * 1024
        } else if idx < 4 {
            32 * 1024 * 1024
        } else if idx < 8 {
            16 * 1024 * 1024
        } else {
            2 * 1024 * 1024
        };
        let has_oversized = idx < 2;
        let (last_assistant_uuid, seq) =
            write_synthetic_claude_transcript(&path, idx, target_bytes, has_oversized);
        total_corpus_bytes += std::fs::metadata(&path).unwrap().len();
        let created = repo
            .create_session(
                json!({
                    "projectId": project_id,
                    "kind": "agent",
                    "agentId": "claude",
                    "title": format!("W130 Bench {idx}"),
                    "lifecycleState": "running",
                    "runtimeSettings": {
                        "agentName": "claude",
                        "agentActivity": { "activity": "idle" },
                        "nonCliMode": true,
                        "acpMode": true,
                        "acpFamily": "claude",
                        "agentSessionId": conv_id,
                        "agentSessionPath": path,
                        "firstPrompt": "synthetic benchmark",
                        "hasConversation": true,
                    },
                })
                .as_object()
                .unwrap(),
                false,
            )
            .unwrap();
        let session_id = created["sessionId"].as_str().unwrap().to_string();
        items.push(SyntheticTranscript {
            project_id: project_id.clone(),
            session_id,
            session: created,
            path,
            last_assistant_uuid,
            seq,
            has_oversized,
        });
    }
    println!(
        "BENCH_CORPUS transcripts={} total_mb={:.2} oversized={}",
        items.len(),
        total_corpus_bytes as f64 / (1024.0 * 1024.0),
        items.iter().filter(|i| i.has_oversized).count(),
    );

    // Spawn one harmless detached sleep process tagged with our synthetic session id so
    // `running_own_scripts` exercises its 8 MB transcript tail scan path cleanly.
    let own_script_session = format!("S1t-P1bench-G{}", std::process::id());
    #[cfg(unix)]
    let _sleep_guard = DetachedSleepGuard {
        child: std::process::Command::new("sleep")
            .arg("300")
            .env("GHOSTEX_SESSION_ID", &own_script_session)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn sleep"),
    };

    let mut link_full_reads = 64usize;
    let mut hist_offsets: Vec<u64> = Vec::with_capacity(8);

    // -------------------------------------------------------------------------
    // Warm-up round (round 0): populate all caches once, capture historical offsets.
    // -------------------------------------------------------------------------
    for (idx, item) in items.iter().enumerate() {
        let _ = crate::session_details::session_has_running_background_work(
            &state,
            &item.project_id,
            &item.session_id,
            &item.session,
        );
        let _ =
            crate::session_chat_claude_fleet::read_claude_background_tasks(&item.session, u64::MAX);
        let _ = crate::session_chat_agent_tasks_transcript::read_task_evidence(
            item.path.to_str().unwrap(),
        );
        let _ = crate::agents::read_claude_transcript_title(&item.path);
        if idx < 8 {
            let _ = crate::session_details::running_own_scripts(&own_script_session, &item.path);
            let _ = crate::coordinators::session_idle_reason(
                &item.session,
                Some("Finished."),
                false,
                &mut crate::coordinators::ThreadTranscriptPath::default(),
            );
            let _ = crate::carry_on_compaction::has_one_hour_cache(&repo, &item.session);
            let _ = crate::session_links::scan_transcript(
                &db,
                SessionChatTranscriptAgent::Claude,
                &item.path,
                &item.project_id,
                &item.session_id,
                &mut link_full_reads,
            );
            if let Ok(page) = read_session_chat_tail_page(
                SessionChatTranscriptAgent::Claude,
                &item.path,
                24,
                None,
            ) {
                if let SessionChatTailPage::Page { before_offset, .. } = *page {
                    hist_offsets.push(before_offset);
                    let _ = read_session_chat_tail_page(
                        SessionChatTranscriptAgent::Claude,
                        &item.path,
                        200,
                        Some(before_offset),
                    );
                }
            }
        }
    }

    // -------------------------------------------------------------------------
    // Steady-state measurement: 6 rounds per sub-benchmark + combined workload.
    // -------------------------------------------------------------------------
    const ROUNDS: usize = 4;
    let growing_indices = [0usize, 1, 2, 3, 8, 9, 10, 11];
    let mtime_bump_indices = [4usize, 5, 6, 7];

    // 1. session_details::scan (48 transcripts > CACHED_TRANSCRIPTS=24)
    let before = snap_metrics();
    let t0 = Instant::now();
    for round in 0..ROUNDS {
        for &idx in &growing_indices {
            append_synthetic_turn(&mut items[idx], round);
        }
        for item in &items {
            let _ = crate::session_details::session_has_running_background_work(
                &state,
                &item.project_id,
                &item.session_id,
                &item.session,
            );
        }
    }
    print_metrics("BENCH_SESSION_DETAILS_48x4", before, t0.elapsed());

    // 2. session_chat_claude_fleet::read_parent (48 transcripts incl. 2 oversized >16 MB + 4 mtime bumps)
    let before = snap_metrics();
    let t0 = Instant::now();
    for round in 0..ROUNDS {
        for &idx in &growing_indices {
            append_synthetic_turn(&mut items[idx], 100 + round);
        }
        for &idx in &mtime_bump_indices {
            bump_mtime_same_size(&items[idx].path, round);
        }
        for item in &items {
            let _ = crate::session_chat_claude_fleet::read_claude_background_tasks(
                &item.session,
                u64::MAX,
            );
            let _ = crate::session_chat_claude_fleet::read_claude_workflow_runs(&item.path);
        }
    }
    print_metrics("BENCH_CLAUDE_FLEET_PARENT_48x4", before, t0.elapsed());

    // 3. session_chat_agent_tasks_transcript (48 transcripts > MAX_REMEMBERED=32)
    let before = snap_metrics();
    let t0 = Instant::now();
    for round in 0..ROUNDS {
        for &idx in &growing_indices {
            append_synthetic_turn(&mut items[idx], 200 + round);
        }
        for item in &items {
            let _ = crate::session_chat_agent_tasks_transcript::read_task_evidence(
                item.path.to_str().unwrap(),
            );
        }
    }
    print_metrics("BENCH_AGENT_TASKS_48x4", before, t0.elapsed());

    // 4. title_reconcile::read_claude_transcript_title (48 transcripts)
    let before = snap_metrics();
    let t0 = Instant::now();
    for round in 0..ROUNDS {
        for &idx in &growing_indices {
            append_synthetic_turn(&mut items[idx], 300 + round);
        }
        for item in &items {
            let _ = crate::agents::read_claude_transcript_title(&item.path);
        }
    }
    print_metrics("BENCH_TITLE_RECONCILE_48x4", before, t0.elapsed());

    // 5. own_scripts + idle_wait queued_harness_rows + carry_on_compaction cache_life (8 large idle transcripts)
    let before = snap_metrics();
    let t0 = Instant::now();
    for _round in 0..ROUNDS {
        for item in &items[..8] {
            let _ = crate::session_details::running_own_scripts(&own_script_session, &item.path);
            let _ = crate::coordinators::session_idle_reason(
                &item.session,
                Some("Finished."),
                false,
                &mut crate::coordinators::ThreadTranscriptPath::default(),
            );
            let _ = crate::carry_on_compaction::has_one_hour_cache(&repo, &item.session);
        }
    }
    print_metrics("BENCH_IDLE_TAIL_READERS_8x4", before, t0.elapsed());

    // 6. session_links::scan_transcript + historical tail_page across 8 large growing transcripts
    let before = snap_metrics();
    let t0 = Instant::now();
    for round in 0..ROUNDS {
        for idx in 0..8usize {
            append_synthetic_turn(&mut items[idx], 400 + round);
            let mut budget = 4usize;
            let _ = crate::session_links::scan_transcript(
                &db,
                SessionChatTranscriptAgent::Claude,
                &items[idx].path,
                &items[idx].project_id,
                &items[idx].session_id,
                &mut budget,
            );
            let _ = read_session_chat_tail_page(
                SessionChatTranscriptAgent::Claude,
                &items[idx].path,
                24,
                None,
            );
            if let Some(&before_offset) = hist_offsets.get(idx) {
                let _ = read_session_chat_tail_page(
                    SessionChatTranscriptAgent::Claude,
                    &items[idx].path,
                    200,
                    Some(before_offset),
                );
            }
        }
    }
    print_metrics("BENCH_LINKS_AND_HISTORY_8x4", before, t0.elapsed());

    // 7. Combined steady-state sweep simulating all background loops together across 48 sessions.
    let before = snap_metrics();
    let t0 = Instant::now();
    for round in 0..ROUNDS {
        for &idx in &growing_indices {
            append_synthetic_turn(&mut items[idx], 500 + round);
        }
        for &idx in &mtime_bump_indices {
            bump_mtime_same_size(&items[idx].path, 100 + round);
        }
        for (idx, item) in items.iter().enumerate() {
            let _ = crate::session_details::session_has_running_background_work(
                &state,
                &item.project_id,
                &item.session_id,
                &item.session,
            );
            let _ = crate::session_chat_claude_fleet::read_claude_background_tasks(
                &item.session,
                u64::MAX,
            );
            let _ = crate::session_chat_agent_tasks_transcript::read_task_evidence(
                item.path.to_str().unwrap(),
            );
            let _ = crate::agents::read_claude_transcript_title(&item.path);
            if idx < 8 {
                let _ =
                    crate::session_details::running_own_scripts(&own_script_session, &item.path);
                let _ = crate::coordinators::session_idle_reason(
                    &item.session,
                    Some("Finished."),
                    false,
                    &mut crate::coordinators::ThreadTranscriptPath::default(),
                );
                let _ = crate::carry_on_compaction::has_one_hour_cache(&repo, &item.session);
                let mut budget = 4usize;
                let _ = crate::session_links::scan_transcript(
                    &db,
                    SessionChatTranscriptAgent::Claude,
                    &item.path,
                    &item.project_id,
                    &item.session_id,
                    &mut budget,
                );
                let _ = read_session_chat_tail_page(
                    SessionChatTranscriptAgent::Claude,
                    &item.path,
                    24,
                    None,
                );
                if let Some(&before_offset) = hist_offsets.get(idx) {
                    let _ = read_session_chat_tail_page(
                        SessionChatTranscriptAgent::Claude,
                        &item.path,
                        200,
                        Some(before_offset),
                    );
                }
            }
        }
    }
    print_metrics("BENCH_COMBINED_STEADY_STATE_48x4", before, t0.elapsed());
}
