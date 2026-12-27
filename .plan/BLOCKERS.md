# Blockers

Checked 2026-12-24. GitHub issues are the task list. This file only lists what stops work.
The release scope is in `V1.md`.

## Outside this repo

| Blocker | Who or what must move | Link | Blocks | Cleared when |
| --- | --- | --- | --- | --- |
| Approval to promote `kmux` to `main` and push a `v*` tag | Owner | `docs/release.md`, "Release steps" | Release 0.2.0 | `main` equals the approved commit and the release has three assets |
| Runner choice for pull requests | Owner | #114 | #114 | The choice is written on #114 |
| Attended desktop pass | A person at a Linux desktop | `docs/release-test-checklist.md` | Release 0.2.0, #35 | The result, date and build revision are recorded |
| Gateway with a terminal-control route, and a paired client | Gateway and client source, both outside this repository | #1 | #1 | One authorized control test passes against a chosen session |

## Inside this repo: order of work

| Item | Needs first | Why |
| --- | --- | --- |
| #26 | GTK callback baseline from #23 | #26 asks for before and after numbers. The "before" does not exist yet. |
| #31 | #96 | #31 needs remote agent state and traffic counts. #96 produces both. |
| #21 | #23, #26, #30, #31, #32, #42 | It is the roadmap. It closes when its child issues close. |
| Release 0.2.0 | #114, #117, #118, #42, #35 | #114 protects the runner that publishes releases. The rest are the known fixes chosen for this release. |

Not blocked: #10, #23, #30, #32, #42, #44, #96, #117, #118, #119 and #122.

Suggested order, not a hard block:

- Update #114 first. #121 changed `ci.yml` on 2026-12-24, and #122 edits it too.
- Add the CLI suite to GitHub CI before #44 and #119. Without that, their tests run only on a contributor's
  machine.
- Rebase #44 before review. Its last CI run is from September, and one review comment is open.
