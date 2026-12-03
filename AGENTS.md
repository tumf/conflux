<!-- OPENSPEC:START -->
# OpenSpec Instructions

These instructions are for AI assistants working in this project.

Always open `@/openspec/AGENTS.md` when the request:
- Mentions planning or proposals (words like proposal, spec, change, plan)
- Introduces new capabilities, breaking changes, architecture shifts, or big performance/security work
- Sounds ambiguous and you need the authoritative spec before coding

Use `@/openspec/AGENTS.md` to learn:
- How to create and apply change proposals
- Spec format and conventions
- Project structure and guidelines

Keep this managed block so 'openspec update' can refresh the instructions.

<!-- OPENSPEC:END -->

# AGENTS.md - Conflux

Essential information for AI coding agents working on this Rust codebase.

## Project Overview

Conflux(cflx) automates the OpenSpec change workflow (list → dependency analysis → apply → acceptance → archive → resolve → merged). It orchestrates `openspec` and AI coding agent tools to process changes autonomously.

## Self-hosted Development

* Find cflx logs: `~/.local/state/cflx/logs/conflux-{slug}/YYYY-MM-DD.log`

## Frontends
Conflux has the following frontends:

* TUI
* WebUI (local `--web` monitoring)

## Delegating to an existing owner

`cflx client` hands work to the Conflux process that already owns this
repository. It is a **client**, not an owner: no lock, no listener, no run, no
workspace write. `cflx run` *is* an owner and will contend for the lock with the
process you meant to talk to. **Full contract: `docs/client-delegation.md` —
read it before scripting any verb below.**

```bash
cflx client status --json                 # read the owner; mutates nothing
cflx client mark add-my-change --json     # select it; unrelated marks are preserved
cflx client unmark add-my-change --json
cflx client start --json                  # F5 equivalent over the authoritative marks
cflx client stop --json                   # graceful; force-stop for the immediate one
cflx client force-stop-change add-my-change --json   # SIGKILL exactly one proposal
cflx client refresh-proposal add-my-change --source-ref develop --dry-run --json
cflx client wait add-my-change --json     # no deadline unless --timeout D
I=$(cflx client status --json | jq -r .instance_id)
cflx client subscribe set add-my-change --instance-id "$I" --json -- /absolute/callback --flag v
cflx client subscribe get add-my-change --instance-id "$I" --json
cflx client subscribe clear add-my-change --instance-id "$I" --json
cflx client mcp                           # same controls over stdio MCP
cflx client --project-dir /absolute/path/to/repo status --json   # another project
```

- **Routing.** `--project-dir ABSOLUTE_PATH` is the normal explicit route (owner
  socket and completion evidence both derive from that project);
  `--unix-socket PATH` is the low-level override. Passing both is a usage error
  at parse time. `--auth-token-env NAME` names a variable; a token value never
  goes in argv.
- **Read `outcome`, not prose.** `--json` prints one envelope; each outcome has
  a stable exit status. Success is only `observed`, `marked`, `unmarked`,
  `unchanged`, `stopped`, `accepted`, `subscribed`, `cleared`, `completed`,
  `previewed`, `refreshed`. Everything else is a non-zero refusal.
- **Mark ≠ start ≠ admission.** A mark records selection and admits nothing;
  `start` consumes the owner's authoritative mark set; queue intent is the
  owner's own settlement and no client path constructs it.
- **`wait` observes, never repairs.** It returns `completed` only on repository
  evidence, and releases with `change_requires_action` (exit `27`) on `error`,
  `merge wait`, `stopped`, `stalled`, or an `external` blocker. It submits no
  command on the way out.
- **Prerequisite.** The owner must be running and command-capable. A headless
  `cflx run` answers reads and `wait` but refuses `mark`/`start` with
  `owner_not_command_capable`.
- **Completion notifications are explicit.** Nothing is registered for you:
  use `cflx client subscribe` (or MCP `cflx_subscribe`). Each call names the
  expected `--instance-id`; a replaced owner is `owner_restarted`, and
  subscriptions do not survive an owner restart. Delivery only notifies — it
  does not resume an agent or session. The callback is argv (no shell), and the
  event file is untrusted input: revalidate the current owner and repository
  evidence before acting on it.
- MCP tools are `cflx_status`, `cflx_control`, `cflx_subscribe`; there is no
  wait tool. Register the server once and pass `project_dir` per call.

Related: `docs/client-submit-certainty.md` (`--command-evidence`),
`docs/client-command-result.md` (`cflx client command-result`).

## Local API socket

`cflx`, `cflx tui`, and `cflx run` serve `/api/v2` on
`${GIT_COMMON_DIR}/cflx-api.sock` (mode `0600`) by default; linked worktrees
resolve the same socket, but only the main worktree may own orchestration.
Prefer `cflx client`; `/api/v2` is the lower-level contract for what it does not
cover. **Full contract: `docs/local-api-socket.md`** — text edit, worktree
sessions, timing facts, completed-row retention, worktree merge and delete.

```bash
curl --unix-socket "$(git rev-parse --git-common-dir)/cflx-api.sock" \
  http://localhost/api/v2/state
```

**Before intervening in a live run**, read `GET /api/v2/execution-status`
(`has_active_work`, not `scheduler_running`). Never infer that Apply produced no
commit from `display_status: applying` or from a `stop_and_dequeue` that merely
returned success: read the settled command record's typed `result`
(`apply_commit.present: null` means *unknown*). A manual commit, archive, or
merge made on that guess is the failure this contract exists to prevent.

## Web UI

The WebUI is an optional local monitoring dashboard enabled with `--web` on
`cflx`, `cflx tui`, or `cflx run`. `--web` *adds* the TCP listener alongside the
Unix socket; it never replaces it, and both listeners serve the same router and
`WebState`. There is no standalone server daemon and no multi-project mode.

The operator console consists of `web/index.html`, `web/style.css`, and
`web/app.js`, embedded via `include_str!` in `src/web/mod.rs`. No build step and
no frontend framework: it is dependency-free HTML/CSS/JS and a first-class
`/api/v2` client. There is no legacy unversioned `/api/*` or `/ws` surface any
more. Browser tests live in `tests/web/` and run with `make web-test`; that
tooling is dev-only and must never become a production dependency.

## Directories

* `src/`: Main Rust source code
* `tests/`: Rust test code
* `web/`: Embedded static web assets used by the WebUI
* `skills/`: Source files for `cflx-*` skills that are embedded into the Rust binary
* `openspec/`: OpenSpec changes and specs
* `docs/`: Project documentation
* `scripts/`: Development and release helper scripts

## Serial or Parallel Mode

* Parallel mode: Mainly used
* Serial mode: Obsolete (to be removed)

## Constitution

* `openspec/CONSTITUTION.md` が存在する場合、proposal・spec・implementation より上位の規範として必ず従うこと。
* 憲法レベルの原則を変更する場合は、`openspec/CONSTITUTION.md` 自体を同じ change で明示的に更新すること。

## Skills

It also depends on `cflx-*` skills developed under the `skills/` directory.
The skill files are embedded into the Rust binary via `include_str!` at compile time.
**NEVER EDIT** `~/.agents/skills/cflx-*` skills. These will be overwritten by `cflx install-skills --global`.

## Unit Tests

Tests taking over 1 second must either be optimized to run in under 1 second or, if that is not practical, marked with `#[cfg_attr(not(feature = "heavy"), ignore)]`. Heavy tests must not run as part of the default test suite.

The one-second rule is a target for total test runtime, not permission to use short wall-clock thresholds as correctness assertions. Verify liveness, concurrency, and non-blocking behavior deterministically with event ordering, channels, barriers, or state transitions. Use timeouts only as generous safeguards against hangs, accounting for loaded CI and slow platforms; verify performance requirements in dedicated benchmarks.

Use `bd` for task tracking.
