# Release Playbook

`taarof` publishes Linux release tarballs from GitHub Actions when a `v*` tag is
pushed. The tarball is the supported Linux x86_64 install artifact and the
source artifact for downstream binary packages. Pull requests continue to validate
formatting, tests, builds, and local Linux packaging before release tags are cut.

## CI runners

The workflows are `ci.yml`, `release.yml` and `release-remote.yml`.

- **Pull requests from forks** run on a fresh GitHub-hosted runner (`ubuntu-latest`).
- **Pull requests from this repository and pushes to `kmux`** run on the self-hosted runner
  `onlyarag-taarof-x64`. The release jobs use the same runner. Issue #114 holds the
  decision about hosted runners for these pull requests.
- `ci.yml` has `contents: read` only. A pull request job must not use a custom secret or a
  write permission.
- `release.yml` and `release-remote.yml` start from a tag or by hand, never from a pull
  request. `pull_request_target` is not used and must never run on a persistent runner.

## Pre-release checks

Run these from the repository root:

```bash
cargo fmt --manifest-path taarof-app/Cargo.toml --all --check
cargo fmt --manifest-path wasm-sidebar/Cargo.toml --all --check
cargo test --manifest-path taarof-app/Cargo.toml
cargo build --release --features bundled-sqlite --manifest-path taarof-app/Cargo.toml
bash packaging/linux/emit-artifact-provenance.sh taarof-app/target/release/taarof-app
(cd taarof-web && npm ci && npm run build)
bash packaging/linux/release-bundle.sh
cargo build --manifest-path wasm-sidebar/Cargo.toml --target wasm32-wasip1
bash packaging/linux/validate-local-install.sh
```

The `validate-local-install.sh` script builds the release binary, installs it
into a temporary prefix with the checked-in desktop assets plus the built web
bundle, and verifies the launcher, icon, AppStream metadata, and installed
frontend files under `share/taarof/web`.

## Exact-head release rehearsal

Before creating a release tag, dispatch the `Release` workflow from the
release-candidate branch and supply its immutable full commit SHA as the
required `commit` input. The input must be a lowercase 40-hex SHA and, before
any build work, the workflow requires all three identities to be equal:
`commit` input, `GITHUB_SHA`, and checked-out `HEAD`.

```bash
candidate_sha="$(git rev-parse HEAD)"
gh workflow run Release --ref "$(git branch --show-current)" \
  -f commit="$candidate_sha"
```

This is a non-publishing rehearsal: it builds the web bundle and release
binary, creates and verifies the Linux tarball and checksum, attests and stages
provenance, then uploads the
`taarof-linux-x86_64` workflow artifact. It has no `contents: write` permission
and cannot create a tag or GitHub Release. Record the exact `candidate_sha`,
workflow-run URL and conclusion, and the artifact metadata (name, size, and
expiry) on the candidate PR or release sign-off. Do not download the artifact
merely to collect that metadata.

The tarball, checksum, and
`taarof-linux-x86_64.tar.gz.intoto.jsonl` provenance bundle are a single
required asset set. An unavailable attestation fails before artifact upload, and
a tag release cannot publish without all three files. This repository is public,
so GitHub-native attestation works. Do not replace it with another provenance
service without explicit approval.

Only a `push` of a `v*` tag in `kombiz/taarof`
unlocks the separate publication job. That job downloads the same named
artifact, re-verifies its checksum, and publishes its tarball, checksum, and the
required provenance bundle. Creating or pushing that tag remains a human
approval step.

### Latest runs

| Date | Kind | Commit | Result |
| --- | --- | --- | --- |
| 2026-11-07 | Rehearsal | `c3a159603645d581b559ef26ff72a2a06740d164` | [Passed](https://github.com/kombiz/taarof/actions/runs/42331206927). Nothing was published |
| 2026-08-21 | Release `v0.1.0` | `d78297d6c3107bd0c7a9338bc5d739e49dc5b9fb` | [Passed](https://github.com/kombiz/taarof/actions/runs/32505700492) with all three files |

A rehearsal skips `publish-github-release`. The action versions in that job were
pinned after `v0.1.0`, so they first run for real on the next tag. Watch that job.
If it fails, the checked files are still in the workflow artifact of the same run.
Fix the cause and re-run only the failed job. Do not move the tag.

## Release-readiness sign-off

Use this section to record what was validated for the release candidate. The
checks above prove the repo is buildable; this sign-off is the manual/runtime
layer that confirms the desktop app behaves correctly when launched.

Use [`docs/release-test-checklist.md`](release-test-checklist.md) as the
working checklist for manual release validation.

## Supported systems for this release

The shipped Linux tarball builds `taarof-app` with `bundled-sqlite`, so
OpenCode history does not require an external SQLite runtime package. Source
and distro builds use the system SQLite library by default.

Expected supported targets today:

- Linux only
- GTK4 desktop environments on Wayland or X11
- Distros where the required GTK4/libadwaita/VTE packages are readily
  available, with the README documenting:
  - Arch / Manjaro
  - Fedora 39+
  - Ubuntu 26.04+

Not currently expected to ship as supported targets:

- macOS
- Windows

### Sign-off for 0.2.0

| What | Result | Date and revision |
| --- | --- | --- |
| Oversized Codex history (#35), virtual display | [Passed](https://github.com/kombiz/taarof/actions/runs/52444252106). The control case showed the warning | 2026-12-29, 0.2.0 candidate `8f517554a9f4` |
| Rollback from the newest `main` to `v0.1.0`, real build | [Passed](https://github.com/kombiz/taarof/actions/runs/52444252106). The newer `agent` launcher was removed | 2026-12-29, installer from `8f517554a9f4` |
| Sitting at a real desktop | Not done | |
| Release rehearsal on the promoted commit | Not done | |

The last full manual pass was in April 2026. It does not count for this release.

## Release steps

1. After review and explicit authorization, promote the release-ready changes
   from `kmux` to `main` after the `CI` workflow is green.
2. Run the pre-release checks locally on a Linux machine.
3. Complete a manual release-readiness sign-off and update the section above
   with the current validation date, scope, and known issues.
4. Check the version. `taarof-app/Cargo.toml`, `CLI_VERSION` in `taarof-cli/taarof`
   and `taarof-web/package.json` change together. The crates `agent-launcher`,
   `agent-session-core`, `taarof-remote` and `wasm-sidebar` have their own versions.
5. Check out `main` at the promoted commit and create an annotated tag there,
   for example `git tag -a v0.2.0 -m "taarof v0.2.0"`. `release.yml` matches any
   `v*` tag regardless of the branch it points at, so a tag cut from `kmux` or a
   task branch publishes a real GitHub Release from unpromoted code.
6. Push the tag with `git push origin v0.2.0`.
7. Confirm the `Release` workflow creates the GitHub Release and uploads:
  - `taarof-linux-x86_64.tar.gz`
  - `taarof-linux-x86_64.tar.gz.sha256`
  - `taarof-linux-x86_64.tar.gz.intoto.jsonl`
8. Draft or refine the generated GitHub release notes from the merged changes.

## taarof-remote helper releases

The remote helper releases on its own tags, `taarof-remote-v<version>`, through
`.github/workflows/release-remote.yml`. These releases publish only the static
helper asset, as a pre-release that never becomes "Latest". The promotion and
sign-off steps above apply to the desktop app's `v*` releases, not to the
helper. See `docs/remote-helper.md` for the asset, the rehearsal, and the
mise pin.

## GitHub release tarball policy

- `.github/workflows/release.yml` permits non-publishing exact-commit rehearsals
  through `workflow_dispatch` in `kombiz/taarof`.
  Only a `v*` tag push in that repository unlocks the
  publication job.
- The workflow builds the `taarof-app` release binary, re-emits its exact
  artifact-provenance sidecar, builds the `taarof-web` bundle, and then runs
  `packaging/linux/release-bundle.sh`.
- The release asset is `taarof-linux-x86_64.tar.gz`; its checksum is published
  as `taarof-linux-x86_64.tar.gz.sha256`.
- The tarball extracts to `taarof-linux-x86_64/` and includes:
  - `bin/taarof-app`
  - `bin/taarof`
  - `share/taarof/web/`
  - desktop, metainfo, and icon assets
  - `install.sh`
  - repository license files
- Running `./install.sh` from the extracted tarball installs the binary, CLI,
  desktop launcher, icon, metainfo, and packaged web bundle under `~/.local` by
  default. Pass a prefix path as the first argument to install elsewhere.
- `packaging/linux/install-local.sh` remains the source-checkout installation
  path for local development.
- Runtime web-asset lookup prefers `TAAROF_WEB_DIST_DIR` when it points to a
  valid build. Installed binaries then prefer the packaged bundle under
  `share/taarof/web`, followed by the user data bundle and the repo-local
  `taarof-web/dist` path as a last-resort developer fallback. Source-checkout runs
  still prefer the repo-local `taarof-web/dist` bundle first.
- `wasm-sidebar` is validated as a buildable artifact in CI, but release
  packaging for it remains manual.

## Standalone launcher proof receipt

Run the automated installed-command smoke against an explicit installation and
its extracted release bundle. The harness never installs software, starts a real
provider, contacts an operator socket, or stops/restarts Taarof. Its launcher
commands use a fresh HOME, configuration root and runtime directory with only
synthetic histories and adapters.

```sh
bash testing/e2e-gui/run-agent-launcher-e2e.sh \
  --prefix /absolute/installed/prefix \
  --package-dir /absolute/extracted/taarof-linux-x86_64 \
  --package-archive /absolute/taarof-linux-x86_64.tar.gz \
  --source-sha FULL_REVIEWED_COMMIT_SHA \
  --receipt /absolute/new-agent-release-receipt.json
```

`--package-archive` additionally checks the archive's command bytes and records
its SHA-256. Without it the receipt identifies the extracted bundle by its
complete manifest hash. A complete `taarof.bundle.v1` manifest must bind agent,
Taarof CLI and app hashes to the requested clean source, app build ID and agent
build ID. The harness checks package/install equality and the installed agent's
own `--build-info`; a missing or mismatched binding fails rather than inheriting
the app's source claim. Existing receipt files are never overwritten.

Optionally add `--runtime-pid PID` to observe an explicitly selected own-user
`taarof-app` process. The harness checks executable hash and PID lifetime; it
reads no process arguments, environment, HTTP tokens or runtime socket state.
A different running hash is recorded as different, and no runtime PID means
`not_observed`. File parity never establishes attended application behavior.

The automated checks cover hostile metadata, quoted cwd/session IDs, private
fixture exclusion, external timeout isolation, manifest disabling and local
new/resume with an isolated empty Taarof runtime root. This last check proves
independence from Taarof; it does **not** claim the operator's desktop was stopped.
Real provider new/resume, live tmux attach, remote degradation, operator
stop/restart, independent exact-head review and external gate receipts remain
separate requirements. Even a passing smoke emits
`release_status: pending_attended_proof`.

`bash packaging/linux/validate-local-install.sh` runs this smoke for both the
source installer and the release-bundle installer. It checks each against the
same archive and clean source SHA. Set `TAAROF_LAUNCHER_RECEIPT_DIR` to a new
directory to keep the two receipts (`local.json` and `bundle.json`). CI retains
them as the `launcher-receipts` artifact, including failed receipts when present.
Archive proof rejects absolute paths, `..` traversal, links, duplicate members,
and commands outside the supported bundle root before claiming parity.

For proof of a reviewed PR head, dispatch the existing Release rehearsal with its
full commit SHA. It installs both routes without launching the desktop app and
uploads `exact-head-launcher-receipts`. PR CI uses GitHub's standard merge-ref
checkout; its receipts identify that merge-ref SHA, not the PR head. Neither
route changes the owner installation or supplies attended acceptance.

The synthetic launch PATH contains fixture executables only. A missing native
provider must report unavailable and fail its new/resume action while a healthy
adapter stays usable. Unknown provider names, including shell text and traversal
paths, fail selection. Spaces, quotes and shell metacharacters inside opaque
session IDs remain literal argv data; they are never evaluated as shell code.

For a graphical/container release rehearsal, prepare the candidate using the
supported `testing/kasm/container-run.sh` and packaging install scripts. Run this
harness inside that same prepared environment against the installed prefix.
Never use `docker compose run` to build the candidate.
