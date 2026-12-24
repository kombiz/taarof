# taarof

Linux-first terminal workspace for people and coding agents. The product is `taarof-app/` (Rust, GTK4,
libadwaita, VTE). It ships with the `taarof` CLI, the `agent` launcher and an optional loopback web client.

This repository is public. Keep private hostnames, people, clients and machine paths out of code, docs and PRs.

## Gate

- `mise run ci` is the full gate. Clippy treats warnings as errors. `rust-toolchain.toml` sets the Rust
  version for CI and rustup. Dependabot raises it monthly; fix new lints in that PR.
- GitHub CI does not run two suites. Run them yourself when you touch that code:
  - CLI: `python3 taarof-cli/test_taarof_cli.py`
  - remote helper: `cargo test --manifest-path taarof-remote/Cargo.toml`
- Use a short `TMPDIR` path for tests. A long path breaks the Unix socket fixtures.
- For container checks use `testing/kasm/container-run.sh`. Never `docker compose run` a build or test: it
  runs as root and leaves root-owned files in the checkout.

## Branches, installs and releases

- Branch from `origin/kmux` and target PRs to `kmux`, the default and development branch.
- `main` is the production channel. Promote `kmux` to `main` only with explicit owner approval.
- `mise run install` builds `origin/main`, and `mise run install kmux` builds `origin/kmux`. Neither one
  installs your checkout. Use `mise run dev` or `mise run install:checkout <prefix>` for that. The source
  rollback steps in `RUNBOOK.md` are out of date for the same reason.
- An install does not restart the app. Check the running version with `taarof --version` or
  `taarof-kmux --version`, not a binary on disk.
- Any pushed `v*` tag publishes a real release, whatever branch it points at. Tags need owner approval.
  `taarof-remote-v*` tags publish only the helper. Read `docs/release.md` first.

## Safety boundaries

- The Unix socket gives full same-user control. Keep the runtime directory owner and private-mode checks.
- HTTP is off by default, and read-only when on. Writes need `[http_control].enabled = true` and a real
  loopback bind. Do not widen the bind, and do not proxy the raw token or socket.
- HTTP control calls become the matching socket message and reuse its handler. Do not add a second one.
- UI code sends typed `Action` values (`taarof-app/src/keybindings.rs`), not raw `win.*` or `term.*` strings.
- Start child processes through `child_env.rs` and `child_process.rs`. They clean the environment and reap children.
- Keep GTK state on the main thread. Run slow work on a worker and return through a channel.
- A failed remote action must never fall back to a local one.

## Where to look

- Work and order: GitHub issues, `.plan/V1.md` and `.plan/BLOCKERS.md`.
- `taarof-cli/taarof` is the real CLI. `examples/taarof` and `wasm-sidebar/` are separate experiments.
- Changing a performance fixture, checksum or work count: `docs/performance.md`.
- Changing the remote stream: `docs/remote-helper.md`. Restore or resume: `docs/session-continuity.md`.
- Graft: the index is not committed. Run `graft build` once per checkout, then use `graft ask`.
