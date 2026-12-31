# Performance measurement

Taarof has two complementary performance measurement paths. The deterministic
release harness is safe for headless contributor machines and CI. GTK/VTE
interaction measurements require a real desktop session and remain separate
from the source correctness gate.

## Deterministic release baseline

Run:

```bash
mise run performance
```

The task builds `performance_harness` in release mode, warms each workload once,
then records five measured repetitions at 200 iterations per repetition. It
writes `taarof-app/target/performance-baseline.json` by default. Set
`PERFORMANCE_BASELINE_OUTPUT` to keep a named artifact elsewhere. CI uploads
the record as `performance-baseline-<PR head or push SHA>` for 30 days. On a
pull request, `source_sha` remains the actual synthetic merge checkout tested;
the `ci` object separately records the durable PR head and base SHAs and labels
the merge context. The first clean workstation record is checked in at
[performance-baselines/70b14c4-workstation.md](performance-baselines/70b14c4-workstation.md).

The JSON record includes the source SHA and dirty-tree status, Rust toolchain,
OS/kernel/CPU details, fixture identifiers, iteration settings, warmups,
repetitions, elapsed times, semantic checksums, source reads, and semantic work
units. Only a record with `source_dirty: false` is publishable baseline evidence.
The workloads are:

| Workload | Fixture | Work per iteration |
| --- | --- | ---: |
| `runtime-probe` | 8 tabs x 4 panes x 12 processes | 384 process records |
| `session-restore` | 8 workspaces x 16 tabs x 4 panes | 648 saved nodes |

The recorder fails immediately if a fixture identifier, checksum, source-read
count, or work-unit count changes. Timing values are observational. There is no
elapsed-time threshold because a stable distribution has not yet been measured
on the CI runner.

To update the contract, submit the fixture/code change and the expected values
in the same pull request. The review must explain the semantic reason for every
checksum or work-count change. A timing threshold may be added only from a run
series on the same runner class that demonstrates its normal variance and gives
the proposed limit explicit headroom. Never copy a threshold from a developer
workstation to CI.

For an optimization, capture the baseline and candidate with identical source
fixtures, iterations, warmups, repetitions, build profile, toolchain, and host.
Keep both JSON files and compare every sample and summary; do not compare only
the fastest run. A source change that alters the fixture is not a before/after
performance comparison.

## Terminal buffering and recovery

The [first release series](performance-baselines/578c780-terminal.md) records
native throughput, checkpoint cost and observer recovery for the three sizes.

Run `mise run performance:terminal` from a clean Linux checkout with PTYs,
`/bin/sh`, `stty`, `cat` and the normal build dependencies. Allow 64 PTYs and
about 200 threads/processes. This opt-in task uses the same release example
and provenance recorder as the two CI workloads. It writes
`taarof-app/target/terminal-profile.json` (override with
`TERMINAL_PROFILE_OUTPUT`). For a single diagnostic run after building, use
`taarof-app/target/release/examples/performance_harness terminal-profile 8`.

Each size gets one warmup and five measured processes. The `pty-v1` fixture
uses one broker reader, one native subscriber and one raw echo child per
80×24 pane. The first heavy pane has one deliberately stalled WebSocket
observer. One sibling echoes eight short probes. All other panes sit idle
after a readiness line.

| Panes | Heavy | Probe | Idle | Checked heavy output |
| ---: | ---: | ---: | ---: | ---: |
| 8 | 1 | 1 | 6 | 5 MiB |
| 32 | 4 | 1 | 27 | 20 MiB |
| 64 | 8 | 1 | 55 | 40 MiB |

Each of 640 rounds sends 8 KiB per heavy pane (128 numbered 64-byte lines
with SGR and CRLF), then drains and compares every native byte. The target
period is 8 ms, or 1,024,000 B/s per heavy pane for 5.12 s. A late round
does not skip work. Divide `native_bytes` by the actual `elapsed_ns` in
seconds for aggregate throughput. The digest covers the checked blocks in
round then pane order. Setup, the sibling probes and post-gap replay are
excluded from that byte count.

The observer uses the application's PTY WebSocket route over a private
4 KiB in-memory duplex stream. No port is opened. After the initial checkpoint
the client stops reading. The fixture requires continued native delivery,
observer release while the client remains open, and actual replay eviction.
It retries with the stale cursor, decodes the new checkpoint and compares
its screen, attributes, modes, cursor and state hash against the generated
stream. A second retry requests 73,759 bytes emitted after that checkpoint,
spanning multiple replay batches. Sequence, length, exact content and final
projection must match. The recorder pins the fixture, digest and final hash.
No timing threshold is inferred from these runs.

The paced interval includes input writes, echo, native verification, reference
model and sleeps. CPU covers the harness process and its threads, excluding
children. Linux VmRSS is sampled before and after paced output and VmHWM
after recovery. Queue maxima are samples of the observed pane before native
drain. Replay payload length, vector capacity and frame storage cover all
heavy panes just before recovery. Capacity includes live bytes, so do not
add the two. The standalone bounded checkpoint includes hashing. A **separate**
hash measures entry wait and work under the quiescent pane lock. Serialization
covers real frame construction, base64 and JSON with fixed synthetic identity.
Recovery and replay times include reattachment and client decoding as applicable.

These observations do not measure GTK paint, TCP buffering, browser rendering,
allocator-wide churn, concurrent checkpoint contention or a full desktop's RSS.
For the distinct paused-native case run
`cargo test --locked --manifest-path taarof-app/Cargo.toml --test pty_output_delivery`.
See [checkpoint scope and renderer checks](terminal-checkpoints.md) for limits
and differential coverage.

## Checkpoints during live output

A browser that connects again needs a checkpoint of the screen. The broker builds
it under the lock that the pane's output also needs. This workload measures the
cost while the pane prints:

```sh
cargo build --locked --release --manifest-path taarof-app/Cargo.toml --example performance_harness --features harness
for readers in 0 1 4 16; do
  taarof-app/target/release/examples/performance_harness checkpoint-contention "$readers"
done
```

One pane echoes 640 blocks of 8 KiB, one every 8 ms. Each reader takes a bounded
checkpoint every 100 ms. Sixteen is the limit for browsers on one pane. The fixture
compares every byte. `block_roundtrip_ns` is the time from sending a block to
reading its last byte. `checkpoint_ns` includes the wait for the lock. Compare
the run with 0 readers with the others from the same host.

## Memory over hours and days

`testing/record-app-memory.py` reads `/proc` once a minute and appends to a CSV
file. It never touches the app.

- **Your own window, for days:** `python3 testing/record-app-memory.py watch --pid PID --output memory.csv`.
  It stops when the app ends.
- **An isolated app, without a person:** the `soak` command starts the app with a private
  home, keeps eight panes busy, and opens and closes one tab for each sample. Start it with
  `env -u WAYLAND_DISPLAY dbus-run-session -- xvfb-run -a`. Without `env -u`, the window
  opens on your real Wayland desktop.
- **The curve:** `python3 testing/record-app-memory.py report memory.csv` prints a table and the
  growth in the second half. Report the table, not only the last number.

The [first five-hour record](performance-baselines/37745cd-memory-contention.md) shows growth
from closed tabs. It also holds the checkpoint numbers from the section above.

## Application runtime baseline

The current synthetic harness does not measure input-to-paint latency, GTK
main-thread callback duration, idle app CPU/RSS, web request counts, or remote
disconnect behavior. Physical input-to-paint and GTK presentation tracing
require a real GTK/VTE session. CPU/RSS, loopback request counts, and remote
disconnect behavior can be automated headlessly once CI has an isolated app,
HTTP, and disposable remote fixture; that capture is not implemented yet.

Until then, capture all six metrics on a separate named development session;
do not reuse a production or pinned acceptance instance.

Record the source SHA, installed binary identity, host/display details, session
name and config path, monitor refresh rate, warmup actions, repetition count,
and the exact fixture before measuring:

1. Start the isolated session with an unused socket and HTTP port, and open the
   fixed local shell/tmux fixture. Do not launch an authenticated provider.
2. Capture at least 20 identical keystrokes with a frame/presentation tracing
   tool and report median and worst input-to-paint latency.
3. Capture GTK main-loop callbacks for the same actions and report every
   callback over 16.7 ms, including its maximum duration.
4. Leave the fixture untouched for five minutes and report per-process CPU and
   RSS at one-second intervals, including median and maximum.
5. Count loopback HTTP requests by route while repeating the same UI actions.
   Record counts only; never record bearer tokens or request headers.
6. Disconnect the fixed remote fixture once, record time to visible disconnected
   state and recovery behavior, then restore the fixture.

Attach the raw trace or counter output and a table with these fields:

| Metric | Before | After | Capture status |
| --- | ---: | ---: | --- |
| Input-to-paint median / worst | — | — | Requires real GTK/VTE session |
| GTK callbacks over 16.7 ms / maximum | — | — | Requires GTK tracing |
| Idle CPU median / maximum | — | — | Current harness does not start an isolated app |
| Idle RSS median / maximum | — | — | Current harness does not start an isolated app |
| Web requests by route | — | — | Current harness has no HTTP fixture |
| Remote disconnect detection / recovery | — | — | Current harness has no disposable remote fixture |

An unavailable interactive metric stays explicitly unavailable. It does not
turn a headless checksum/work-count regression into a pass, and it does not
block unrelated correctness work.
