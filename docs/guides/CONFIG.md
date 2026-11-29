# Conflux Configuration Reference

This guide documents the JSONC configuration files used by Conflux:

- Project config: `.cflx.jsonc`
- Global config: `~/.config/cflx/config.jsonc`

Both files use JSONC, so line comments, block comments, and trailing commas are allowed.

## Which File to Use

- Use `.cflx.jsonc` for repository-specific orchestration behavior.
- Use `~/.config/cflx/config.jsonc` for user-wide defaults shared across repositories.
- Use `cflx run --config /path/to/config.jsonc` when you want a one-off override file.

## Merge Priority

Configuration files are loaded and merged per key in this order, lowest to highest priority:

1. Platform default global config: `dirs::config_dir()/cflx/config.jsonc`
2. XDG default global config: `~/.config/cflx/config.jsonc`
3. XDG env global config: `$XDG_CONFIG_HOME/cflx/config.jsonc`
4. Project config: `.cflx.jsonc`
5. Custom config passed by `--config`

Higher-priority values override lower-priority values only for keys they define. Missing keys are inherited from lower-priority files.

`envs` is merged key-wise: lower-priority environment keys remain present unless a higher-priority config defines the same key.

## Minimal Example

```jsonc
{
  "apply_command": "my-agent apply '{prompt}'",
  "archive_command": "my-agent archive '{prompt}'",
  "analyze_command": "my-agent analyze --prompt '{prompt}'",
  "acceptance_command": "my-agent accept '{prompt}'",
  "resolve_command": "my-agent resolve --prompt '{prompt}'"
}
```

These five command keys are required after merge for normal orchestration:

- `apply_command`
- `archive_command`
- `analyze_command`
- `acceptance_command`
- `resolve_command`

## Example Split Between Global and Project Config

Global defaults in `~/.config/cflx/config.jsonc`:

```jsonc
{
  "archive_command": "my-agent archive '{prompt}'",
  "analyze_command": "my-agent analyze --prompt '{prompt}'",
  "acceptance_command": "my-agent accept '{prompt}'",
  "resolve_command": "my-agent resolve --prompt '{prompt}'"
}
```

Per-repo overrides in `.cflx.jsonc`:

```jsonc
{
  "apply_command": "my-agent apply '{prompt}'",
  "apply_skill": "cflx-apply",
  "accept_skill": "cflx-accept-with-speca",
  "hooks": {
    "on_start": "echo start",
    "post_apply": {
      "command": "cargo test -q",
      "continue_on_failure": false,
      "timeout": 120
    }
  }
}
```

## Placeholders

Command templates support these placeholders:

- `{change_id}`: change identifier
- `{prompt}`: generated prompt text
- `{proposal}`: proposal text for `propose_command`
- `{workspace_dir}`: worktree path for `worktree_command`
- `{repo_root}`: repository root for `worktree_command`

## Top-Level Keys

| Key | Type | Required | Default | Notes |
|---|---|---:|---|---|
| `apply_command` | string | Yes | none | Supports `{change_id}` and `{prompt}` |
| `apply_escalation_command` | string | No | unset | Used only for late empty-WIP retries |
| `apply_resume_command` | string | No | unset | Continues the previous Apply session; requires `{session_id}` and `{prompt}`. See [Apply Session Resume](#apply-session-resume) |
| `apply_stall_diagnose_command` | string | No | unset | Used only before final empty-WIP stall |
| `archive_command` | string | Yes | none | Supports `{change_id}` |
| `analyze_command` | string | Yes | none | Supports `{prompt}` |
| `acceptance_command` | string | Yes | none | Supports `{change_id}` and `{prompt}` |
| `acceptance_escalation_command` | string | No | unset | Alternate reviewer; used only by an Acceptance retry the invalid-result policy selected |
| `resolve_command` | string | Yes | none | Supports `{prompt}` |
| `apply_skill` | string | No | `cflx-apply` | Operation skill loaded for apply |
| `archive_skill` | string | No | `cflx-archive` | Operation skill loaded for archive |
| `analyze_skill` | string | No | `cflx-analyze` | Operation skill loaded for dependency analysis |
| `accept_skill` | string | No | `cflx-accept` | Operation skill loaded for acceptance |
| `rejecting_skill` | string | No | `cflx-rejecting` | Operation skill loaded for rejecting review |
| `cleanup_review_skill` | string | No | `cflx-cleanup-review` | Operation skill loaded for cleanup review |
| `resolve_skill` | string | No | `cflx-resolve` | Operation skill loaded for resolve |
| `apply_prompt` | string | No | built-in apply context | Appended to apply prompt |
| `acceptance_prompt` | string | No | `""` | Appended to acceptance prompt |
| `acceptance_prompt_mode` | `full` or `context_only` | No | `full` | `full` is deprecated and behaves like `context_only` |
| `archive_prompt` | string | No | `""` | Appended to archive prompt |
| `envs` | object<string,string> | No | `{}` | Extra env for Conflux-owned agent commands; key-wise merge |
| `hooks` | object | No | empty | Hook configuration with deep merge |
| `logging` | object | No | see below | Logging behavior |
| `stall_detection` | object | No | see below | Empty-WIP stall detection |
| `acceptance_escalation` | object | No | see below | Bounded Acceptance escalation policy |
| `error_circuit_breaker` | object | No | see below | Repeated-error breaker |
| `completion_check_delay_ms` | integer | No | implementation default | Delay between completion checks |
| `completion_check_max_retries` | integer | No | implementation default | Completion check retries |
| `max_iterations` | integer | No | `50` | `0` disables the limit |
| `max_concurrent_workspaces` | integer | No | `3` | Concurrent managed-workspace limit |
| `workspace_base_dir` | string | No | OS-specific data dir | Managed-worktree root. Empty string behaves as unset. See [Storage Roots](#storage-roots) |
| `state_base_dir` | string | No | `XDG_STATE_HOME`, else `~/.local/state` | Conflux-owned persistent state root (logs). Absolute path required; empty string behaves as unset. See [Storage Roots](#storage-roots) |
| `use_llm_analysis` | boolean | No | `true` | `false` skips dependency inference |
| `vcs_backend` | `auto` or `git` | No | `auto` | Worktree execution backend |
| `propose_command` | string | No | unset | Enables proposal creation command |
| `worktree_command` | string | No | unset | Enables proposal worktree command |
| `command_queue_stagger_delay_ms` | integer | No | `2000` | Delay between command starts |
| `command_queue_max_retries` | integer | No | `2` | Attempt limit for ordinary exits and signal terminations: attempts are numbered from 1 and another one starts only while the current number is below the limit. `0` and `1` disable these retries |
| `command_queue_retry_delay_ms` | integer | No | `5000` | Delay between command retries |
| `command_queue_retry_patterns` | string[] | No | built-in regex list | Regexes matched against stderr of a numerical nonzero exit. Omitted uses the built-in list; an explicit `[]` disables every retry of numerical exits, fast ones included. See [Command Retries](#command-retries) |
| `command_queue_retry_if_duration_under_secs` | integer | No | `5` | With a nonempty pattern list, also retry a numerical nonzero exit that took strictly less than this, matched or not. `0` disables the duration rule |
| `acceptance_max_continues` | integer | No | `10` | CONTINUE verdict retry cap |
| `command_inactivity_timeout_secs` | integer | No | `900` | `0` disables inactivity timeout |
| `command_inactivity_kill_grace_secs` | integer | No | `5` | Grace period before force kill |
| `command_inactivity_timeout_max_retries` | integer | No | `3` | `0` disables inactivity retries |
| `command_max_runtime_secs` | integer | No | `10800` | Absolute runtime limit per command invocation (3 hours), measured from child spawn; output never extends it; `0` disables it |
| `acceptance_max_runtime_secs` | integer | No | `1800` | Absolute runtime limit for one acceptance invocation (30 minutes), measured from child spawn; output never extends it. Accepts `300`–`10800`; `0` is rejected because acceptance cannot disable its guard. The floor bounds this key only: a positive `command_max_runtime_secs` still caps it (the shorter of the two wins, including below `300`); a disabled (`0`) one does not unbound it. Cleanup review and every other command class keep `command_max_runtime_secs` |
| `stream_json_textify` | boolean | No | `true` | Converts Claude Code NDJSON to readable text |
| `command_strict_process_cleanup` | boolean | No | `true` | Sweeps the full process group after completion and verifies that no members remain |
| `lifecycle_integration` | object | No | unset | External lifecycle adapter (observability only) |
| `judge_commands` | object | No | unset | Purpose-scoped judge commands (shadow observers only) |

### Apply Session Resume

`apply_resume_command` is an optional alternative to `apply_command` that continues the previous Apply agent session of the same change instead of starting a new one, which saves the agent re-exploring the repository on a repair iteration. It supports `{session_id}`, `{change_id}` and `{prompt}`; `{session_id}` and `{prompt}` are required.

```jsonc
"apply_resume_command": "claude --dangerously-skip-permissions --verbose --output-format stream-json --resume {session_id} -p '{prompt}'"
```

This is the template `apply_command` plus `--resume {session_id}`. The resume command must keep the same flags and model selection as `apply_command`: a missing permission flag can cause permission denials, and a missing `--output-format stream-json` yields no session id.

If apply_resume_command cannot continue a session, Conflux falls back to apply_command.

- A normal Apply dispatch resumes only when the previous one succeeded, had no permission denial, was not an empty-WIP iteration, and printed a session id (for a resumed dispatch, the same id it was given). The workspace path and `proposal.md` must also be unchanged. Otherwise the dispatch uses `apply_command` with the full prompt.
- Only Claude Code's stream-json `system`/`init` event is recognized as the session id today. Other harnesses never resume.
- A resume that fails is one ordinary Apply failure, and the change does not resume again until its retry reset. A resume that succeeds without an id stays a success; the next dispatch is fresh.
- Transport retries are conditional: a non-zero exit is retried only when it is fast (`retry_if_duration_under_secs`) or matches a retry pattern, as for every command.
- Resume runs at most three times in a row; the next dispatch is fresh.
- A malformed key (missing `{session_id}` or `{prompt}`) is ignored with a warning; it never stops startup or a run.
- Escalation and stall-diagnosis dispatches never resume, and Acceptance always starts a new session.
- Resume state lives only in memory and is never persisted, but the expanded command, including the session id, appears in command logs.

### Command Retries

A completed command that exits on its own is retried by one rule, whichever
caller ran it, while its attempt number (counted from 1) is below
`command_queue_max_retries`:

| How the child ended | Retried |
|---|---|
| Exit code `0` | Never |
| Numerical nonzero exit, effective pattern list nonempty | When a `command_queue_retry_patterns` regex matches stderr, or the attempt took strictly less than `command_queue_retry_if_duration_under_secs` |
| Numerical nonzero exit, `command_queue_retry_patterns: []` | Never, however fast it failed or whatever it printed |
| Genuine Unix signal termination | Yes, independently of the patterns and the threshold |

A shell-encoded `128 + signal` value such as `137` is a numerical exit, not a
signal. A stop, shutdown, or runtime limit is never retried as a signal, even
though it ends the process with one. An inactivity timeout follows
`command_inactivity_timeout_max_retries` only; the legacy queue streaming helper
does not retry an inactivity kill at all. The retry notice keeps its historical
`crash` label for every admitted non-inactivity retry.

## Storage Roots

Conflux keeps two large-on-disk things outside the repository, and each one has
its own key. They are independent: setting one never moves the other.

| Key | What lives there | Layout |
|---|---|---|
| `workspace_base_dir` | Managed Git worktrees | `<workspace_base_dir>/<change-id>/` |
| `state_base_dir` | Conflux-owned persistent state (logs) | `<state_base_dir>/cflx/logs/<project_slug>/<YYYY-MM-DD>.log` |

Putting both on an external volume:

```jsonc
{
  "workspace_base_dir": "/Volumes/BigDisk/cflx/worktrees",
  "state_base_dir": "/Volumes/BigDisk/cflx/state"
}
```

That writes logs to
`/Volumes/BigDisk/cflx/state/cflx/logs/<project_slug>/<YYYY-MM-DD>.log`.

### Precedence

For the Conflux state root: `state_base_dir`, then `XDG_STATE_HOME`, then the
platform default `~/.local/state`. An absent or empty `state_base_dir` preserves
the existing XDG and platform-default behavior exactly.

`state_base_dir` scopes **Conflux-owned paths only**. It is not a replacement for
`XDG_STATE_HOME`, and Conflux never sets, changes, or injects `XDG_STATE_HOME`
for the commands it starts: Apply, Acceptance, Archive, Resolve, and lifecycle
child processes keep the environment they inherited, so their own unrelated XDG
state does not move with Conflux logs. That is the whole reason this key exists
rather than "just export `XDG_STATE_HOME`".

Logging, retention cleanup, and `cflx logs` all resolve the same root, so a
reader can never point at a directory the writers abandoned. That holds only when
the reader is given the same configuration sources as the writer, so a
`state_base_dir` that lives in a custom file needs the same `--config` on both
sides:

```bash
cflx --config /path/to/custom.jsonc run --all
cflx --config /path/to/custom.jsonc logs --last 200
```

`--config` is a top-level option, so it goes before `logs`. Without it the viewer
merges only the global and project configuration files, exactly as the writers
would have.

### Fail-closed startup

A configured `state_base_dir` must be an **absolute** path. Relative paths, shell
expansion (`~`, `$VAR`), and unavailable volumes are not supported.

At startup — before the local API listener, the lifecycle adapter, and every AI
child process — Conflux creates `<state_base_dir>/cflx/` when it is missing and
probes it for write access. A root that is relative, unavailable, uncreatable, or
unwritable exits non-zero with a path diagnostic on stderr. Conflux never falls
back to the internal disk in that case, because a silent fallback is how logs end
up somewhere nobody looks.

Configuration is loaded and validated *before* logging is initialized, so
configuration and path diagnostics are stderr output rather than lines in a log
file Conflux may not be allowed to open.

### Migration is yours

Changing either root moves only *new* files. Conflux does not migrate existing
worktrees or logs, and it does not delete or clean up the old root — including
its retention sweep, which only ever touches the currently resolved root. Move or
remove old files yourself.

`cflx logs` lists projects from the currently resolved root only, so logs written
before the change stay where they were and stop appearing in the listing until
you move them.

## `hooks`

Available hook keys:

- `on_start`
- `on_finish`
- `on_error`
- `on_change_start`
- `pre_apply`
- `post_apply`
- `on_change_complete`
- `pre_archive`
- `post_archive`
- `on_change_end`
- `on_merged`
- `on_queue_add`
- `on_queue_remove`
- `index_lock_wait_secs`

Each hook may be configured either as a string shortcut or a full object.

String form:

```jsonc
{
  "hooks": {
    "on_start": "echo started"
  }
}
```

Object form:

```jsonc
{
  "hooks": {
    "post_apply": {
      "command": "cargo test -q",
      "continue_on_failure": false,
      "timeout": 120,
      "git_commit_no_verify": false,
      "max_retries": 1,
      "retry_delay_secs": 5
    }
  }
}
```

Hook object fields:

| Key | Type | Default | Notes |
|---|---|---|---|
| `command` | string | none | Required in object form |
| `continue_on_failure` | boolean | `true` | Stop orchestration when `false` |
| `timeout` | integer | `60` | Seconds |
| `git_commit_no_verify` | boolean | `false` | Skip downstream commit verification hooks |
| `max_retries` | integer | `0` | Retries on non-zero exit |
| `retry_delay_secs` | integer | `3` | Delay between retries |

Hook container fields:

| Key | Type | Default | Notes |
|---|---|---|---|
| `index_lock_wait_secs` | integer | `10` | Wait before `on_merged` when `.git/index.lock` exists |

## `logging`

```jsonc
{
  "logging": {
    "suppress_repetitive_debug": true,
    "summary_interval_secs": 60
  }
}
```

| Key | Type | Default | Notes |
|---|---|---|---|
| `suppress_repetitive_debug` | boolean | `true` | Reduce repeated unchanged debug lines |
| `summary_interval_secs` | integer | `60` | `0` disables periodic summaries |

## `stall_detection`

```jsonc
{
  "stall_detection": {
    "enabled": true,
    "threshold": 5,
    "apply_escalation_after_empty_wip": 3,
    "apply_escalation_max_uses_per_stall": 2
  }
}
```

| Key | Type | Default | Notes |
|---|---|---|---|
| `enabled` | boolean | `true` | Enables empty-WIP stall detection |
| `threshold` | integer | `5` | Consecutive empty WIP threshold |
| `apply_escalation_after_empty_wip` | integer | unset | Must be less than `threshold` |
| `apply_escalation_max_uses_per_stall` | integer | unset | Must be at least `1` when set |

If the optional escalation command keys are unset, Conflux silently skips escalation or diagnosis behavior instead of failing config validation.

## `acceptance_escalation`

Bounds when an Acceptance retry uses `acceptance_escalation_command` instead of `acceptance_command`.

```jsonc
{
  "acceptance_escalation_command": "opencode run '/cflx-accept {change_id} {prompt}'",
  "acceptance_escalation": {
    "after_invalid_results": 1,
    "max_uses_per_sequence": 1
  }
}
```

| Key | Type | Default | Notes |
|---|---|---|---|
| `after_invalid_results` | integer | `1` | Consecutive invalid Acceptance results before the next permitted Acceptance-only retry escalates. Must be at least `1` |
| `max_uses_per_sequence` | integer | `1` | Escalation-command uses allowed in one invalid-result sequence. Must be at least `1` |

An *invalid result* is a completed Acceptance invocation whose reviewer output could not be used: no canonical verdict, a `gated` token with no validated blocker, a FAIL whose structured finding did not validate, or a FAIL carrying no actionable finding at all. A canonical PASS, a FAIL with at least one actionable finding, CONTINUE, a validated external blocker, a permission hold, a command failure, a runtime-limit expiry, and a cancellation are never invalid results, and each keeps its existing routing — in particular a real defect report always returns to Apply and never escalates.

Escalation changes *which* reviewer command a retry runs; it never adds a retry beyond the existing per-result budget. The one exception is a FAIL with no actionable findings, which has no pre-existing Acceptance-only retry: its alternate review is bounded solely by `max_uses_per_sequence`, and below the threshold, once the cap is spent, or with no escalation command configured it follows the ordinary FAIL-to-Apply fallback instead.

Any completed non-invalid result, and any change of the workspace revision, ends the current invalid-result sequence and restores the full escalation budget. All of this accounting is in-memory for the active run only: nothing is written outside the worktree, so a restart runs ordinary Acceptance from workspace and Git evidence.

Unlike the `stall_detection` escalation keys, the two policy values carry positive defaults, because `acceptance_escalation_command` is itself the opt-in. Leaving that command unset keeps existing behavior with no warning and no validation failure. `0` is rejected for either key: omit the command to disable escalation.

## `error_circuit_breaker`

```jsonc
{
  "error_circuit_breaker": {
    "enabled": true,
    "threshold": 5
  }
}
```

| Key | Type | Default | Notes |
|---|---|---|---|
| `enabled` | boolean | `true` | Enables repeated-error detection |
| `threshold` | integer | `5` | Opens after the same error repeats this many times |

## `envs`

`envs` adds environment variables to Conflux-owned agent command subprocesses:

```jsonc
{
  "envs": {
    "OPENCODE_CONFIG": "$HOME/.config/opencode/opencode.json",
    "ANTHROPIC_API_KEY": "$ANTHROPIC_API_KEY",
    "MODEL_NAME": "${ANTHROPIC_MODEL}"
  }
}
```

Scope: `apply_command`, `apply_escalation_command`, `apply_resume_command`, `apply_stall_diagnose_command`, `archive_command`, `analyze_command`, `acceptance_command`, `acceptance_escalation_command`, `resolve_command`, and `worktree_command`.

Values expand at command-spawn time from the Conflux parent process environment. Supported forms are `$VAR` and `${VAR}`. Unset variables expand to an empty string. Conflux does not run a shell while expanding `envs`; command substitution, backticks, globbing, and shell parameter operators such as `${VAR:-default}` are not supported.

`envs` is not passed to hooks solely because it is configured.

Configured and expanded values are not included in command strings or routine logs. Use parent-env references for secrets, for example `"ANTHROPIC_API_KEY": "$ANTHROPIC_API_KEY"`.

## `lifecycle_integration`

This section lets an external tool observe the lifecycle of a normal `cflx` process without replacing, wrapping, or aliasing the `cflx` executable.

When configured, `cflx` starts the adapter as a child process and writes newline-delimited JSON lifecycle messages to its stdin. It is **observability only**: adapter output and exit status are ignored and can never change workflow routing.

```jsonc
{
  "lifecycle_integration": {
    "command": ["cflx-herdr-adapter"],
    "enabled": true,
    "queue_capacity": 64,
    "write_timeout_ms": 2000,
    "shutdown_timeout_ms": 2000
  }
}
```

| Key | Type | Default | Notes |
|---|---|---|---|
| `command` | string[] | `[]` | Adapter argv; first element is the executable |
| `enabled` | boolean | unset | Unset means "enabled when `command` is non-empty"; `false` always wins |
| `queue_capacity` | integer | `64` | Bounded pending-message queue; must be at least 1 |
| `write_timeout_ms` | integer | `2000` | Bounded per-message write timeout; must be at least 1 |
| `shutdown_timeout_ms` | integer | `2000` | Bounded shutdown deadline; must be at least 1 |

An enabled integration with an empty `command` is rejected at startup with an actionable diagnostic naming `lifecycle_integration.command`.

### Installation

The adapter is any executable on `PATH` (or an absolute path) that reads stdin. No plugin format, dynamic library, or `cflx` wrapper is involved:

1. Install the adapter executable.
2. Add `lifecycle_integration.command` to `.cflx.jsonc` or `~/.config/cflx/config.jsonc`.
3. Run `cflx`, `cflx tui`, or `cflx run` normally.

### Protocol and versioning

One compact JSON object per line, terminated by `\n`:

```json
{"protocol_version":1,"sequence":1,"kind":"process_started","mode":"tui","pid":4242,"context":{"workspace":"/repo"}}
{"protocol_version":1,"sequence":2,"kind":"state_changed","mode":"tui","pid":4242,"state":"idle","context":{"workspace":"/repo"}}
{"protocol_version":1,"sequence":3,"kind":"state_changed","mode":"tui","pid":4242,"state":"working","context":{"workspace":"/repo","change_id":"my-change"}}
{"protocol_version":1,"sequence":4,"kind":"process_stopping","mode":"tui","pid":4242}
```

| Field | Notes |
|---|---|
| `protocol_version` | Currently `1`; adapters MUST ignore unknown major versions instead of guessing |
| `sequence` | Monotonically increasing, gap-free per cflx process |
| `kind` | `process_started`, `state_changed`, `session_identified`, `process_stopping` |
| `mode` | `tui` for `cflx` / `cflx tui`, `run` for `cflx run` |
| `pid` | Process id of the reporting `cflx` process |
| `state` | `idle`, `working`, or `blocked`; present on `state_changed` |
| `context` | Optional; only `workspace`, `change_id`, `session_id` may appear |

Semantic states:

- `idle` — ready/selection UI, or orchestration halted
- `working` — orchestration is executing, including graceful stop
- `blocked` — a confirmation, retry, or dependency decision is waiting on the user

Unchanged states are deduplicated, so an adapter only sees real transitions.

Stdin is closed after `process_stopping`. Treating end-of-stream as "the cflx process is gone" is the reliable teardown signal even if the process is killed.

### Environment inheritance

The adapter inherits the full `cflx` process environment. That is how a terminal-manager adapter discovers its context (for example `HERDR_ENV`, `HERDR_SOCKET_PATH`, `HERDR_PANE_ID`) without Conflux depending on any specific terminal manager. Adapter stdout and stderr are redirected to `/dev/null` so it can never corrupt the TUI display.

### Failure behavior

Every failure mode is non-fatal and never blocks startup, execution, or shutdown:

| Situation | Behavior |
|---|---|
| Not configured, or `enabled: false` | No adapter process is started |
| Adapter executable missing or unspawnable | One warning; lifecycle reporting disabled for the process |
| Adapter crashes or exits early | One warning; lifecycle reporting disabled |
| Adapter stops reading stdin | Write times out, one warning, lifecycle reporting disabled |
| Adapter is slower than cflx | Queue fills and redundant messages are dropped; publishing never blocks |
| Adapter still running at shutdown | Waited for up to `shutdown_timeout_ms`, then terminated |

### Privacy boundary

Only the fields in the table above are ever serialized. Lifecycle messages never contain environment variable values, credentials, configuration, agent command lines, prompts, agent output, error bodies, or terminal contents. Adding a field is a protocol change.

### Herdr adapter path

`tests/fixtures/herdr_lifecycle_adapter.py` is a tracked reference adapter. It exits as a no-op unless `HERDR_ENV=1`, then connects to `HERDR_SOCKET_PATH` and translates cflx lifecycle messages into Herdr agent reports keyed by `HERDR_PANE_ID`:

```jsonc
{
  "lifecycle_integration": {
    "command": ["python3", "/absolute/path/to/herdr_lifecycle_adapter.py"]
  }
}
```

Because the adapter no-ops outside Herdr, the same configuration is safe in every terminal.

Herdr process detection is a **separate dependency** and is out of scope for Conflux: Herdr must recognize the foreground `cflx` process in order to create and remove the Agent entry. Until it does, the lifecycle stream reports state for an Agent entry that Herdr still has to own. The field names in the reference adapter are the integration *shape*, not a certified Herdr wire format — match them to the Herdr version you run.

## `judge_commands`

Optional commands that answer one *typed judgment question* each. Entries are
named after the question, never after a vendor or a model, so an equivalent later
tool needs no new configuration key. The first supported purpose is
`parallel_dependency`.

```jsonc
{
  "judge_commands": {
    "parallel_dependency": {
      "command": ["jev", "run", "-"],
      "model": "jev-1.13.0",
      "timeout_ms": 30000,
      "max_input_bytes": 1048576,
      "max_output_bytes": 1048576,
      "yes_threshold": 0.85,
      "mode": "shadow",
      "evaluation": {
        "enabled": false,
        "retention_days": 30,
        "max_total_bytes": 104857600
      }
    }
  }
}
```

| Key | Type | Default | Notes |
|---|---|---|---|
| `command` | string[] | required | Judge argv; first element is the executable. Not a shell template: there is no `{placeholder}` and no shell parsing |
| `model` | string | required | Pinned concrete request model. An alias ending in `-latest` is rejected, because the response is accepted only when the returned model equals the requested one |
| `timeout_ms` | integer | `30000` | Bounded wall-clock timeout for one invocation; `1`–`300000` |
| `max_input_bytes` | integer | `1048576` | Serialized request limit; `1`–`16777216` |
| `max_output_bytes` | integer | `1048576` | Collected stdout/stderr limit, applied to each; `1`–`16777216` |
| `yes_threshold` | number | `0.85` | Probability at or above which a judgment counts as a `yes` edge; finite and within `0.5`–`1.0` |
| `mode` | string | `"shadow"` | Only `"shadow"` is accepted. Omitting it means `"shadow"`, so every configuration written before this key existed keeps its exact meaning |
| `evaluation` | object | unset | Opt-in durable evaluation recording; see [Evaluation records](#evaluation-records-are-opt-in-and-isolated) |

Omitting `judge_commands` is the normal case: no judge process is started and
dependency analysis behaves exactly as before, with no warning and no validation
error. An invalid entry fails configuration loading before orchestration starts,
with a diagnostic naming the offending field.

### `parallel_dependency` is shadow-only

This judge is a **non-authoritative observer** of dependency analysis. It runs
concurrently with `analyze_command`, and the conventional analyzer stays the sole
authority for execution order and dependency routing:

- proposal metadata dependencies remain authoritative; a judgment never adds,
  removes, or changes a dependency or an order;
- conventional analyzer completion is the judge's deadline. A judge still
  running is cancelled, its process group is terminated (TERM, a fixed 100 ms
  grace, then KILL) and reaped by a detached task, and the conventional result
  returns without waiting for any of it — so enabling a slow or unavailable
  judge adds no latency;
- a missing executable, spawn failure, non-zero exit, timeout, oversized input
  or output, malformed JSON, schema mismatch, or missing answer is a bounded
  shadow failure. None of them makes a change `blocked`, `stalled`, or `failed`;
- the judge is skipped entirely when `use_llm_analysis` is `false`, when there
  are zero or one queued changes, when no candidate pair exists, or when a
  proposal file cannot be read;
- diagnostics carry only purpose, outcome category, duration, answer counts, the
  validated model identity, and aggregate edge-comparison counts. Never proposal
  text, request state, credentials, raw stdout/stderr, or a judgment tied to a
  named change.

`mode` accepts only `"shadow"`. A `prefer`, fail-closed, or judge-authoritative
mode would be a separate reviewed change, so any other value fails configuration
loading rather than being ignored.

### Evaluation records are opt-in and isolated

The aggregate comparison counts above prove an observation happened. They cannot
answer whether the judge is good enough to promote — that needs *pair-level*
probabilities and the authoritative analyzer's labels, kept long enough to
aggregate. `evaluation` turns that recording on.

```jsonc
{
  "judge_commands": {
    "parallel_dependency": {
      "command": ["jev", "run", "-"],
      "model": "jev-1.13.0",
      "evaluation": {
        "enabled": true,
        "retention_days": 30,
        "max_total_bytes": 104857600
      }
    }
  }
}
```

| Key | Type | Default | Notes |
|---|---|---|---|
| `enabled` | boolean | `false` | Nothing is recorded unless this is explicitly `true` |
| `retention_days` | integer | — | Required and positive when enabled; `1`–`3650`. Counts the retained window inclusive of today |
| `max_total_bytes` | integer | — | Required and positive when enabled; `1`–`10737418240` (10 GiB). A **global** budget across every project under the evaluation root |

Omitting `evaluation`, or setting `enabled: false`, creates no directory, no
salt, and no record. Bounds supplied while disabled are still validated, so a
typo fails configuration loading now rather than on the day someone flips the
switch. An enabled policy must carry both bounds: evaluation storage is never
unbounded.

**Storage is separate from logs, deliberately.** Records live beneath
`<state-root>/evaluations`, a *sibling* of `logs` and never a descendant:

```text
<state-root>/
  logs/                                      # ordinary operational logs
  evaluations/
    .pair-id-salt                            # 32 random bytes, mode 0600
    parallel_dependency/
      <project-slug>/
        <YYYY-MM-DD>.jsonl                   # mode 0600
```

That separation is the whole point. `cflx logs`, the TUI log pane, and the Web
log endpoints are scoped to `logs`, so no evaluation record can surface through
them; the seven-day operational-log retention cannot delete an evaluation
record; and evaluation retention cannot delete a log. Directories use mode
`0700` and files `0600` where the platform supports it.

**Records are non-authoritative.** Absence, deletion, corruption, a write
failure, a cleanup failure, or a read failure never changes analysis,
provenance, routing, blockers, Acceptance, Archive, lifecycle state, or process
success. A recorder problem produces one bounded path-free warning and is then
swallowed. Deleting the entire evaluation root is always safe.

**Records name no change.** A pair is identified only by
`sha256:<hex>` over a locally generated installation salt plus the
project-scoped, length-framed, directed pair identity. There is no field that
could hold a change ID, proposal text, a request or response body, a command
string, an environment value, a repository path, a credential, or a provider
error body. A successful record keeps the validated model, duration, token
usage, configured threshold, and — per directed pair — the raw judge
probability, the thresholded judge label, and the analyzer label, which is
exactly enough to recompute confusion metrics and sweep alternate thresholds
later. Failure records keep only the typed outcome token, duration, and question
count.

Because the salt is per installation, deleting it (or the root) makes later
records incomparable with earlier ones. That costs comparability, not
correctness.

**Retention applies two independent bounds** at startup and before the current
daily file is opened, in that order: files past `retention_days` go first, then
non-active files are evicted oldest-first until the global byte budget fits.
Eviction is deterministic (ascending filename date, then relative path), never
follows symlinks, only ever removes files it positively recognized as
`parallel_dependency/<project-slug>/<YYYY-MM-DD>.jsonl`, and always protects the
file being written — so today's file may temporarily exceed the budget.

**Reading the evidence:**

```bash
cflx judge-eval summary --purpose parallel_dependency
cflx judge-eval summary --purpose parallel_dependency --json
cflx judge-eval summary --purpose parallel_dependency --since-days 7
cflx judge-eval summary --purpose parallel_dependency --project conflux-a1b2c3d4
```

The command is strictly read-only: it creates no root, salt, or record file,
initializes no operational logging, and runs no retention. It reports files and
lines examined; valid observation and failure counts; malformed and unsupported
records skipped; outcome counts and rates; TP/FP/FN/TN pair totals; precision,
recall, and specificity; nearest-rank p50/p95 duration; token totals; and counts
grouped by validated model and Conflux version. `--since-days` defaults to the
configured `retention_days` when one is set, otherwise 30.

Precision, recall, and specificity are **null** (`n/a` in human output) when
their denominator is empty, because "the judge was wrong" and "the question was
never asked" are different findings. Malformed lines and unsupported schema
versions are counted as skipped and excluded from every metric rather than
silently dropped. Raw pair identifiers never appear in summary output.

Nothing in the evaluation store feeds routing, retry, blockers, Acceptance,
Archive, or automatic promotion. Promotion remains an operator decision made
from this evidence.

### Precedence is atomic per purpose

`parallel_dependency` is one trust boundary. A higher-priority layer that
supplies it replaces the **complete** lower-priority entry; fields are never
merged. Omitting it inherits the lower-priority entry unchanged. That prevents a
project layer from replacing only the executable while silently inheriting
another layer's model, threshold, or byte limits.

`mode` and `evaluation` are inside that same boundary. A project layer that
names the judge but omits `evaluation` therefore has recording **off** — it does
not inherit a global opt-in. Recording where you did not ask for it is exactly
the surprise atomic replacement exists to prevent.

### Protocol

Conflux writes exactly one TypeSafe System One request object to the command's
stdin, closes stdin, and accepts exactly one System One response object on
stdout:

```json
{"model":"jev-1.13.0","answers":{"q_0000_0001":{"type":"noul","noul":0.93}},"usage":{"input_tokens":123,"output_tokens":8}}
```

The request carries structured queued/in-flight change state — including each
complete `proposal.md` — and one `noul` question per candidate dependency pair.
Question IDs are `q_{dependent_index:04}_{dependency_index:04}`: change IDs are
never used as JSON object keys. A response is accepted only when stdout is
exactly one JSON value followed by whitespace, the returned model equals the
requested model, the answer IDs match the request exactly, every answer is
`type: "noul"` with a finite value in `[0, 1]`, and usage counters are
non-negative integers. Anything else is a shadow failure.

Because the request grows quadratically in question count and linearly in
included proposal bytes, a large queue may exceed `max_input_bytes`. Conflux then
skips shadow collection with an `input_too_large` diagnostic and continues the
conventional analysis; proposal text is never truncated and pairs are never
silently dropped. Raise the limit after observing your own proposal sizes.

### Compatibility baseline

The compatibility baseline is
[`jev-cli v0.4.1`](https://github.com/tumf/jev-cli/releases/tag/v0.4.1), tag
commit `50488f35d705051b5d621d1d10e69d1503783e7d`. That immutable tag — not
repository `main` — defines the accepted command contract: `jev run -` passing
complete request JSON through unchanged, one JSON object on stdout with
structured errors on stderr, and exit `2` for CLI/input errors, `3` for
credential errors, `4` for transient API/network errors, and `1` for other
failures.

Configuration stays product-neutral: any command conforming to that contract
works, Conflux never inspects `jev --version`, and `jev` does not need to be
installed.

### Credentials belong to the command

The command owns provider communication and credentials — for `jev`, that is
`TYPESAFE_API_KEY` or its own private credential store. Conflux passes no
provider API key, injects no provider-specific environment variable, and never
logs the request, the response, or a provider error body. The child inherits the
`cflx` process environment plus any configured [`envs`](#envs), and nothing else.

## Complete Example

```jsonc
{
  "apply_command": "my-agent apply '{prompt}'",
  "apply_escalation_command": "my-agent apply-deep '{prompt}'",
  "apply_stall_diagnose_command": "my-agent diagnose-stall '{prompt}'",
  "archive_command": "my-agent archive '{prompt}'",
  "analyze_command": "my-agent analyze --prompt '{prompt}'",
  "acceptance_command": "my-agent accept '{prompt}'",
  "resolve_command": "my-agent resolve --prompt '{prompt}'",
  "apply_skill": "cflx-apply",
  "accept_skill": "cflx-accept-with-speca",
  "logging": {
    "suppress_repetitive_debug": true,
    "summary_interval_secs": 60
  },
  "stall_detection": {
    "enabled": true,
    "threshold": 5,
    "apply_escalation_after_empty_wip": 3,
    "apply_escalation_max_uses_per_stall": 2
  },
  "hooks": {
    "on_start": "echo start",
    "post_apply": {
      "command": "cargo test -q",
      "continue_on_failure": false,
      "timeout": 120
    }
  },
  "judge_commands": {
    "parallel_dependency": {
      "command": ["jev", "run", "-"],
      "model": "jev-1.13.0",
      "timeout_ms": 30000,
      "max_input_bytes": 1048576,
      "max_output_bytes": 1048576,
      "yes_threshold": 0.85
    }
  }
}
```

## Related Guides

- [USAGE.md](./USAGE.md)
- [WEBUI.md](./WEBUI.md)
- [DEVELOPMENT.md](./DEVELOPMENT.md)
