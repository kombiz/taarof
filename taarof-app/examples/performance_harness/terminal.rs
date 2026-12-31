//! Generated terminal traffic through real broker PTYs, native queues and the
//! browser WebSocket route. One process per sample keeps RSS peaks independent.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::StreamExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::{Duration, Instant};
use taarof_app::http::pty_profile::{self, ObserverServer, PIPE_BYTES};
use taarof_app::pty_broker::{
    replay::DEFAULT_REPLAY_MAX_BYTES, BrokeredPane, InputStatus, NativeSubscription, OutputSeq,
    PtyBroker, ReplayFrame, ResumeDecision, SpawnSpec, TerminalStateModel,
};
use tokio::io::DuplexStream;
use tokio::time::timeout;
use tokio_tungstenite::{client_async, WebSocketStream};

const COLS: u16 = 80;
const ROWS: u16 = 24;
const BLOCK: usize = 8192;
const ROUNDS: usize = 640;
const PERIOD: Duration = Duration::from_millis(8);
const CHECKPOINT_BYTES: usize = 256 * 1024;
const CHECKPOINT_PAUSE: Duration = Duration::from_millis(100);
const TIMEOUT: Duration = Duration::from_secs(5);
const READY: &[u8] = b"READY\r\n";
const MARKER: &[u8] = b"\x1b[1;32mreplayed after gap\x1b[0m\r\n";

struct Pane {
    broker: Arc<BrokeredPane>,
    native: NativeSubscription,
}

impl Pane {
    fn spawn() -> Self {
        let (broker, native) = PtyBroker::spawn_with_native(SpawnSpec {
            argv: vec![
                "/bin/sh".into(),
                "-c".into(),
                r"stty raw -echo && printf 'READY\r\n' && exec cat".into(),
            ],
            cwd: None,
            env: vec![],
            cols: COLS,
            rows: ROWS,
        })
        .unwrap();
        let pane = Self {
            broker: Arc::new(broker),
            native,
        };
        pane.expect_native(READY);
        pane
    }

    fn send(&self, bytes: &[u8]) {
        let result = self
            .broker
            .submit_input(bytes.to_vec(), Instant::now() + TIMEOUT, Arc::default())
            .unwrap()
            .wait_blocking();
        assert_eq!(result.status, InputStatus::Delivered);
        assert_eq!(result.written_bytes, bytes.len());
    }

    fn expect_native(&self, mut remaining: &[u8]) {
        while !remaining.is_empty() {
            let chunk = self
                .native
                .recv_timeout(TIMEOUT)
                .expect("native output stalled");
            remaining = remaining
                .strip_prefix(&chunk[..])
                .expect("native byte mismatch");
        }
    }
}

type Socket = WebSocketStream<DuplexStream>;

async fn attach(server: &ObserverServer, resume: &str) -> Socket {
    let client = timeout(TIMEOUT, server.connect()).await.unwrap();
    let url = format!("ws://localhost/api/v1/tabs/1/panes/1/pty/ws?token=secret{resume}");
    timeout(TIMEOUT, client_async(url, client))
        .await
        .unwrap()
        .unwrap()
        .0
}

async fn receive(socket: &mut Socket, pane: &BrokeredPane, kind: &str) -> Value {
    let message = timeout(TIMEOUT, socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let frame: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
    assert_eq!(frame["kind"], kind);
    assert_eq!(frame["epoch"], pane.epoch().to_string());
    frame
}

fn seq(frame: &Value) -> u64 {
    frame["output_seq"].as_str().unwrap().parse().unwrap()
}

fn rss_kib() -> (usize, usize) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let read = |field: &str| -> usize {
        status
            .lines()
            .find_map(|line| line.strip_prefix(field))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    (read("VmRSS:"), read("VmHWM:"))
}

fn cpu_ns() -> u128 {
    // SAFETY: the process CPU clock writes a single initialized timespec.
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) },
        0
    );
    ts.tv_sec as u128 * 1_000_000_000 + ts.tv_nsec as u128
}

fn block(index: usize, round: usize) -> Vec<u8> {
    let line = format!(
        "\x1b[34mpane {index:02} tick {round:04}\x1b[0m {:>35}\r\n",
        "generated text"
    );
    assert_eq!(line.len(), 64);
    line.repeat(BLOCK / line.len()).into_bytes()
}

pub fn run(count: usize) -> Value {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(profile(count))
}

/// One pane with live output while `readers` threads take the same bounded
/// checkpoint that a reconnecting browser needs. Every reader waits 100 ms
/// between two checkpoints, which is far more often than real reconnects.
pub fn contention(readers: usize) -> Value {
    let pane = Pane::spawn();
    let running = std::sync::atomic::AtomicBool::new(true);
    let mut echo_ns = Vec::with_capacity(ROUNDS);
    let mut digest = Sha256::new();
    let mut elapsed_ns = 0;
    let mut checkpoint_ns: Vec<u128> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..readers)
            .map(|_| {
                scope.spawn(|| {
                    let mut taken = Vec::new();
                    while running.load(std::sync::atomic::Ordering::Relaxed) {
                        let start = Instant::now();
                        pane.broker.bounded_checkpoint(CHECKPOINT_BYTES).unwrap();
                        taken.push(start.elapsed().as_nanos());
                        std::thread::sleep(CHECKPOINT_PAUSE);
                    }
                    taken
                })
            })
            .collect();
        let start = Instant::now();
        for round in 0..ROUNDS {
            let bytes = block(0, round);
            let sent = Instant::now();
            pane.send(&bytes);
            pane.expect_native(&bytes);
            echo_ns.push(sent.elapsed().as_nanos());
            digest.update(&bytes);
            let due = start + PERIOD * (round as u32 + 1);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
        }
        elapsed_ns = start.elapsed().as_nanos();
        running.store(false, std::sync::atomic::Ordering::Relaxed);
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap())
            .collect()
    });
    echo_ns.sort_unstable();
    checkpoint_ns.sort_unstable();
    let at = |sorted: &[u128], percent: usize| {
        sorted
            .get((sorted.len() * percent / 100).min(sorted.len().saturating_sub(1)))
            .copied()
    };
    json!({
        "workload": "checkpoint-contention", "fixture": "pty-contention-v1", "readers": readers,
        "rounds": ROUNDS, "block_bytes": BLOCK, "period_ms": PERIOD.as_millis(),
        "pause_ms": CHECKPOINT_PAUSE.as_millis(), "elapsed_ns": elapsed_ns,
        "native_sha256": format!("{:x}", digest.finalize()),
        "block_roundtrip_ns": {"median": at(&echo_ns, 50), "p99": at(&echo_ns, 99), "max": echo_ns.last()},
        "checkpoints": checkpoint_ns.len(),
        "checkpoint_ns": {"median": at(&checkpoint_ns, 50), "p99": at(&checkpoint_ns, 99), "max": checkpoint_ns.last()},
    })
}

async fn profile(count: usize) -> Value {
    let panes: Vec<_> = (0..count).map(|_| Pane::spawn()).collect();
    let heavy = &panes[..count / 8];
    let sibling = panes.last().unwrap();
    let first = &panes[0];
    let pane = &first.broker;
    let server = pty_profile::serve(pane.clone());
    let mut stalled = attach(&server, "").await;
    let initial = receive(&mut stalled, pane, "checkpoint").await;
    let cursor = seq(&initial);
    assert_eq!(pane.subscriber_stats().web_observers, 1);
    let mut reference = TerminalStateModel::new(COLS.into(), ROWS.into());
    reference.feed(READY);
    let mut digest = Sha256::new();
    let mut probe_ns = Vec::new();
    let mut released_ns = None;
    let mut stalled_rounds = 0;
    let mut queued_bytes = 0;
    let mut queued_chunks = 0;
    let idle_rss = rss_kib().0;
    let cpu = cpu_ns();
    let start = Instant::now();
    for round in 0..ROUNDS {
        let blocks: Vec<_> = (0..heavy.len()).map(|i| block(i, round)).collect();
        for (active, bytes) in heavy.iter().zip(&blocks) {
            active.send(bytes);
        }
        if round % 80 == 0 {
            let sent = Instant::now();
            sibling.send(b"ping\r\n");
            sibling.expect_native(b"ping\r\n");
            probe_ns.push(sent.elapsed().as_nanos());
        }
        let stats = pane.subscriber_stats();
        queued_bytes = queued_bytes.max(stats.native_queued_bytes);
        queued_chunks = queued_chunks.max(stats.native_queued_chunks);
        assert_eq!(stats.native_waiting_writers, 0);
        for (active, bytes) in heavy.iter().zip(&blocks) {
            active.expect_native(bytes);
            digest.update(bytes);
        }
        reference.feed(&blocks[0]);
        if pane.subscriber_stats().web_observers == 0 {
            released_ns.get_or_insert(start.elapsed().as_nanos());
        } else {
            stalled_rounds += 1;
        }
        let due = start + PERIOD * (round as u32 + 1);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
    }
    let elapsed_ns = start.elapsed().as_nanos();
    let cpu_ns = cpu_ns() - cpu;
    let steady_rss = rss_kib().0;
    let released_ns = released_ns.expect("stalled observer still admitted");
    assert!(stalled_rounds > 0);
    drop(stalled);
    let (retained, capacity, metadata) = replay_storage(heavy);
    let cost = pty_profile::checkpoint_cost(pane);
    let recovery = recover(&server, first, cursor, reference).await;
    json!({
        "workload": "terminal-profile", "fixture": "pty-v1", "panes": count,
        "heavy": heavy.len(), "native_receivers": panes.len(), "stalled_observers": 1,
        "cols": COLS, "rows": ROWS, "rounds": ROUNDS, "block_bytes": BLOCK,
        "period_ms": PERIOD.as_millis(), "pipe_bytes": PIPE_BYTES,
        "elapsed_ns": elapsed_ns, "cpu_ns": cpu_ns, "sibling_roundtrip_ns": probe_ns,
        "native_bytes": BLOCK * ROUNDS * heavy.len(), "native_sha256": format!("{:x}", digest.finalize()),
        "stalled_rounds": stalled_rounds,
        "max_sampled_native_bytes": queued_bytes, "max_sampled_native_chunks": queued_chunks,
        "observer_released_ns": released_ns, "recovery_ns": recovery.checkpoint_ns, "replay_ns": recovery.replay_ns,
        "replay_suffix_bytes": recovery.suffix_bytes, "final_state_hash": recovery.final_hash,
        "idle_rss_kib": idle_rss, "steady_rss_kib": steady_rss, "peak_rss_kib": rss_kib().1,
        "retained_bytes": retained, "payload_capacity": capacity, "frame_storage_bytes": metadata,
        "checkpoint": cost,
    })
}

fn replay_storage(heavy: &[Pane]) -> (usize, usize, usize) {
    let mut retained = 0;
    let mut capacity = 0;
    let mut metadata = 0;
    for active in heavy {
        active.broker.with_replay(|window| {
            assert!(window.total_bytes() <= DEFAULT_REPLAY_MAX_BYTES);
            retained += window.total_bytes();
            capacity += window
                .frames()
                .iter()
                .map(|f| f.payload.capacity())
                .sum::<usize>();
            metadata += window.frames().capacity() * std::mem::size_of::<ReplayFrame>();
        });
    }
    (retained, capacity, metadata)
}

struct Recovery {
    checkpoint_ns: u128,
    replay_ns: u128,
    suffix_bytes: usize,
    final_hash: String,
}

async fn recover(
    server: &ObserverServer,
    first: &Pane,
    cursor: u64,
    mut reference: TerminalStateModel,
) -> Recovery {
    let pane = &first.broker;
    assert!(matches!(
        pane.with_replay(|w| w.resume(pane.epoch(), OutputSeq::new(cursor))),
        ResumeDecision::ReplayGap { .. }
    ));
    let resume = |seq| format!("&epoch={}&output_seq={seq}", pane.epoch());
    let start = Instant::now();
    let mut retry = attach(server, &resume(cursor)).await;
    let checkpoint = receive(&mut retry, pane, "checkpoint").await;
    let recovery_ns = start.elapsed().as_nanos();
    drop(retry);
    let mut last = seq(&checkpoint);
    assert_eq!(last, pane.with_replay(|w| w.latest_seq().get()));
    let payload = &checkpoint["checkpoint"];
    let ansi = STANDARD
        .decode(payload["ansi_base64"].as_str().unwrap())
        .unwrap();
    assert_eq!(payload["byte_count"], ansi.len());
    let mut restored = TerminalStateModel::new(COLS.into(), ROWS.into());
    restored.feed(&ansi);
    assert_eq!(
        restored.projection().unwrap(),
        reference.projection().unwrap()
    );
    assert_eq!(payload["state_hash"], reference.state_hash().unwrap());

    // Send while disconnected: only the retained suffix may follow the checkpoint.
    // Exceed one browser batch even if every PTY read fills its 8 KiB buffer.
    let mut suffix = Vec::new();
    for round in ROUNDS..ROUNDS + 9 {
        let bytes = block(0, round);
        first.send(&bytes);
        first.expect_native(&bytes);
        suffix.extend(bytes);
    }
    first.send(MARKER);
    first.expect_native(MARKER);
    suffix.extend(MARKER);
    let start = Instant::now();
    let mut replay = attach(server, &resume(last)).await;
    let mut remaining = suffix.as_slice();
    while !remaining.is_empty() {
        let frame = receive(&mut replay, pane, "output").await;
        last += 1;
        assert_eq!(seq(&frame), last);
        let bytes = STANDARD
            .decode(frame["payload_base64"].as_str().unwrap())
            .unwrap();
        assert!(!bytes.is_empty());
        assert_eq!(frame["byte_count"], bytes.len());
        remaining = remaining
            .strip_prefix(&bytes[..])
            .expect("wrong replay suffix");
        restored.feed(&bytes);
    }
    let replay_ns = start.elapsed().as_nanos();
    reference.feed(&suffix);
    assert_eq!(last, pane.with_replay(|w| w.latest_seq().get()));
    assert_eq!(
        restored.projection().unwrap(),
        reference.projection().unwrap()
    );
    assert_eq!(
        restored.projection().unwrap(),
        pane.with_model(|m| m.projection().unwrap())
    );
    Recovery {
        checkpoint_ns: recovery_ns,
        replay_ns,
        suffix_bytes: suffix.len(),
        final_hash: restored.state_hash().unwrap(),
    }
}
