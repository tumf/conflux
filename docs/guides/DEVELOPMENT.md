# Development Guide

This document provides information for developers contributing to Conflux.

## Prerequisites

- Rust 1.70 or later
- Cargo (included with Rust)

## Building

### Debug build

```bash
cargo build
```

### Release build

```bash
cargo build --release
```

The binary will be available at `target/release/cflx`.

## Testing

### Test tiers (default-path vs heavy real-boundary)

Conflux separates tests into two explicit tiers:

- **Default-path (fast)**: `cargo test`
  - Everyday developer loop and acceptance baseline.
  - Includes unit tests and lightweight integration tests.
- **Heavy tier (opt-in)**: `cargo test --features heavy-tests`
  - Includes real-boundary suites that exercise real `git`, worktrees, OS process behavior, and similar expensive integration/E2E paths.

### Current test surface classification inventory

| Suite | Classification | Default path | Notes |
|---|---|---|---|
| `tests/run_exit_tests.rs` | fast integration | yes | Process behavior verification without long-lived real-boundary orchestration |
| `tests/no_backup_files_test.rs` | fast integration/contract | yes | Repository hygiene guard |
| `tests/install_skills_test.rs` | fast integration | yes | Filesystem + embedded skill install behavior |
| `tests/e2e_tests.rs` | heavy contract/E2E (opt-in) | no (requires `heavy-tests`) | Mock-basedだが長時間化しやすいため heavy tier へ分離 |
| `tests/e2e_git_worktree_tests.rs` | heavy E2E / real-boundary | no (requires `heavy-tests`) | Real git worktree lifecycle + merge/conflict |
| `tests/process_cleanup_test.rs` | heavy integration / real-boundary | no (requires `heavy-tests`) | OS process group and signal semantics |
| `tests/merge_conflict_check_tests.rs` | heavy integration / real-boundary | no (requires `heavy-tests`) | Real `git merge-tree` process + repo mutation |
| `src/parallel/tests/executor.rs` (selected tests) | heavy integration / real-boundary | no (requires `heavy-tests`) | Real git repo/worktree/merge lifecycle used by parallel executor merge tests |
| `src/ai_command_runner.rs` (selected inactivity-timeout tests) | heavy integration / real-time | no (requires `heavy-tests`) | Deliberately waits on inactivity timeout/retry behavior and is too slow for default path |
| `src/execution/apply.rs` (`apply_process_group_barrier_*` real-process tests) | heavy E2E / real-boundary | no (requires `heavy-tests`) | Real apply child, descendant-held `index.lock`, and real git finalization ordering |
| `src/orchestration/archive.rs` (selected retry/verify test) | heavy integration / shell-retry | no (requires `heavy-tests`) | End-to-end archive retry verification via shell script and filesystem mutation |

For heavy suites, keep `#![cfg(feature = "heavy-tests")]` at file top so they remain opt-in by design.

### Dependency vulnerability audit

Check for known vulnerabilities in dependencies using `cargo audit`:

```bash
# Run audit standalone
make audit

# Or directly
cargo audit
```

`cargo audit` is included in `make check` and runs in CI, but is **not** part of pre-commit or prek hooks. This keeps commit-time hooks fast while ensuring audits run during CI and explicit local validation.

Install `cargo-audit` if not already present:

```bash
cargo install cargo-audit
```

### Validation by phase

- **Pre-commit hook**: `cargo fmt --all` + `cargo clippy --locked --all-targets --all-features -- -D warnings`, path-scoped to Rust-impacting staged paths (see [Pre-commit checks](#pre-commit-checks))
- **Local developer loop**: `cargo test`
- **Acceptance baseline**: `cargo fmt --check && cargo clippy -- -D warnings && cargo test`
- **Full local validation**: `make check` (includes `cargo audit`)
- **CI**: All of the above plus `cargo audit`
- **Broader readiness / explicit E2E**: `cargo test --features heavy-tests`

### Run tests

```bash
# default-path fast suite
cargo test

# explicit heavy suite
cargo test --features heavy-tests
```

### Run tests with coverage

```bash
# Install cargo-llvm-cov if not present
cargo install cargo-llvm-cov

# Run tests with coverage summary
cargo llvm-cov --all-features

# Generate detailed HTML report (opens in browser)
cargo llvm-cov --all-features --html --open

# Generate JSON report for CI/CD
cargo llvm-cov --all-features --json --output-path coverage.json
```

### Run specific tests

```bash
# Run tests matching a pattern
cargo test test_name

# Run tests in a specific module
cargo test module_name::
```

## Debugging

### Run with logging

```bash
RUST_LOG=debug cargo run -- run
```

Available log levels: `error`, `warn`, `info`, `debug`, `trace`

### Run with specific log targets

```bash
# Log only orchestrator module
RUST_LOG=conflux::orchestrator=debug cargo run -- run

# Log multiple modules
RUST_LOG=conflux::agent=debug,conflux::hooks=debug cargo run -- run
```

## Project Structure

```
src/
├── main.rs                 # Entry point (default: TUI mode)
├── cli.rs                  # CLI argument parsing (run, tui, init)
├── config/                 # Configuration file parsing (JSONC)
├── agent/                  # AI agent runner (configurable commands)
├── history.rs              # Apply attempt history tracking
├── hooks.rs                # Lifecycle hooks execution
├── orchestrator.rs         # CLI run entrypoint (cumulative worktree orchestration)
├── orchestration/          # Orchestration sub-steps (apply, archive, selection, hooks)
├── execution/              # Execution state and apply/archive runners
├── parallel/               # Cumulative worktree execution across git workspaces
├── vcs/                    # VCS abstraction (git commands, workspace ops)
├── templates.rs            # Configuration templates (claude, opencode, codex)
├── task_parser.rs          # Task file parsing and progress calculation
├── error.rs                # Error types (OrchestratorError)
├── openspec.rs             # OpenSpec wrapper (list, archive)
├── progress.rs             # Progress display (indicatif)
├── tui/                    # Interactive TUI dashboard (ratatui)
└── web/                    # Local web monitoring UI, `/api/v2`, WebSocket protocol
```

## Architecture Overview

### Core Components

| Component | Module | Responsibility |
|-----------|--------|----------------|
| CLI | `cli.rs` | Parse command-line arguments and dispatch to subcommands |
| Config | `config/` | Load and parse JSONC configuration files |
| Agent | `agent/` | Execute AI agent commands with placeholder substitution |
| History | `history.rs` | Track apply attempts per change for retry context |
| Hooks | `hooks.rs` | Execute lifecycle hooks at various workflow stages |
| Orchestrator | `orchestrator.rs` | Main loop: list changes, select next, apply/archive |
| Orchestration | `orchestration/` | Sub-steps: change selection, apply, archive, hook dispatch |
| Execution | `execution/` | Apply/archive runners and execution state |
| Parallel | `parallel/` | Parallel execution across jj/git workspaces |
| VCS | `vcs/` | VCS abstraction layer (git commands, workspace operations) |
| TUI | `tui/` | Interactive terminal dashboard using ratatui |
| Web | `web/` | Local `--web` monitoring UI, REST/WebSocket state, `/api/v2` remote control |
| OpenSpec | `openspec.rs` | Wrapper for OpenSpec CLI commands |

### Data Flow

```
User starts orchestrator
        ↓
    Load config (.cflx.jsonc)
        ↓
    Run on_start hook
        ↓
┌─→ List changes (openspec list)
│       ↓
│   Select next change
│   • Priority 1: 100% complete → archive
│   • Priority 2: LLM analysis
│   • Priority 3: Highest progress
│       ↓
│   Execute apply_command or archive_command
│       ↓
│   Run post hooks
│       ↓
└── Repeat until no changes remain
        ↓
    Run on_finish hook
```

## Code Style

### Formatting

```bash
cargo fmt
```

### Linting

```bash
cargo clippy
```

### Pre-commit checks

```bash
cargo fmt --check && cargo clippy -- -D warnings && cargo test
```

#### Path-scoped commit-time Rust checks

The `rustfmt` and `clippy` hooks are **path-scoped**: at commit time they are
selected only when a staged path can affect Rust compilation.

```
^(src|tests)/.*\.rs$|^Cargo\.(toml|lock)$|^build\.rs$
```

- A proposal-only commit (`openspec/**`) or a docs-only commit does not select
  them, so it does not pay the full Rust hook cost.
- Staging any `src/**/*.rs`, `tests/**/*.rs`, `Cargo.toml`, `Cargo.lock`, or the
  root `build.rs` selects both hooks.
- Selection is the only thing narrowed. Once selected, each hook still runs its
  full workspace command (`cargo fmt --all`,
  `cargo clippy --locked --all-targets --all-features -- -D warnings`) and
  receives no staged filenames.
- The generic hygiene hooks, the beads hook, and the OpenAPI contract hook are
  unaffected and keep running as before.

Because the Rust hooks match on paths, a manual `prek run rustfmt` with no file
arguments selects nothing. Use `--all-files` for an explicit full run:

```bash
prek run rustfmt clippy --all-files
```

#### Explicit full validation

Path scoping applies to commit-time selection only; it never narrows explicit
validation. `make check` (`fmt` + `lint` + `test` + all hooks on all files +
`audit`) and CI validate the whole repository regardless of which paths changed.
`tests/precommit_hook_scope_tests.rs` runs in `make test` and fails if the
shared selector, the hook commands, `pass_filenames`, or the absence of
`always_run` ever drifts.

Archive 前チェックでは、通常 commit 時の hook と同等の検証として `prek run --all-files` を実行する。
`pre-commit` コマンドが未導入の場合は `prek` を標準手段とし、以下のセットアップ後に同じコマンドを実行する。

Install the Git hook using prek:

**Migration from pre-commit:**

If you were previously using pre-commit, uninstall it first:

```bash
pre-commit uninstall
```

**Setup prek:**

```bash
# Install prek
brew install prek

# Install hooks
prek install
```

The prek hook configuration is defined in `.pre-commit-config.yaml` (prek is fully compatible with pre-commit configuration format).

## The API contract

`src/web/openapi.rs` and the `#[utoipa::path]` attributes that module names are
the one canonical description of `/api/v2`. The document is generated from them
and is **not tracked in this repository** — there is no file to regenerate and
nothing to commit. Every copy opens with a banner saying so.

```bash
cflx openapi                 # print the schema to stdout
cflx openapi > openapi.yaml  # export it for client generation (do not commit)
curl http://127.0.0.1:PORT/api/v2/openapi.yaml   # same document, live
```

Because there is no artifact to diff, `tests/openapi_contract_tests.rs` is what
keeps the generated document honest. CI runs it on every pull request as part
of the default `cargo test --locked` suite (default features enable
`web-monitoring`); to run it alone locally:

```bash
cargo test --features web-monitoring --test openapi_contract_tests
```

Those assertions cover what a diff alone never could: every published path is
bound by the router and enforces the authentication it declares, the command
union matches the advertised command set, the error-code and event-category
vocabularies are complete, no removed legacy path has reappeared, no schema is
dangling or unreachable, real serialized DTOs satisfy their published schemas,
`cflx openapi` and the live endpoint emit identical bytes, and the checks
themselves are proven to fail on a deliberately incomplete document.

Anything that changes a route, a published DTO field, a command variant, an
error code, an event envelope, or a security declaration must be committed
together with a regenerated artifact. A running instance serves the identical
bytes at `GET /api/v2/openapi.yaml`.

## Adding New Features

### Adding a new hook

1. Add the hook variant to `HookType` enum in `hooks.rs`
2. Add the field to `HooksConfig` struct in `config/mod.rs`
3. Call `execute_hook()` at the appropriate place in `orchestrator.rs`
4. Update templates in `templates.rs` with commented example
5. Document in README.md

### Adding a new configuration option

1. Add the field to `OrchestratorConfig` in `config/mod.rs`
2. Handle the option in the relevant component
3. Update templates in `templates.rs`
4. Document in README.md

### Adding a new CLI subcommand

1. Add the subcommand to `Commands` enum in `cli.rs`
2. Create argument struct if needed (e.g., `RunArgs`)
3. Handle the subcommand in `main.rs`
4. Document in README.md and README.ja.md

### Adding support for a new VCS for parallel execution

1. Add a new backend under `vcs/` following the existing git implementation
2. Implement workspace creation, merge, and cleanup operations
3. Add detection logic in `orchestrator.rs` to choose the appropriate backend
4. Update documentation

## Command Template Escaping

- Placeholders like `{prompt}`, `{proposal}`, and `{conflict_files}` are shell-escaped with `shlex` on POSIX systems.
- Prefer templates without manual quotes, such as `opencode run --format json {prompt}`.
- If a placeholder must live inside a larger single-quoted string (for example `/openspec:apply {change_id} {prompt}`), keep the surrounding quotes; the expander strips extra outer quotes to avoid double-quoting.
- Windows builds keep the existing behavior and sanitize null/newline characters.

## Release Process

1. Update version in `Cargo.toml`
2. Run all tests: `cargo test`
3. Run clippy: `cargo clippy -- -D warnings`
4. Build release: `cargo build --release`
5. Tag the release: `git tag vX.Y.Z`

## Troubleshooting Development Issues

### Build fails with dependency errors

```bash
cargo update
cargo build
```

### Tests fail intermittently

Some tests may depend on timing. Run with `--test-threads=1`:

```bash
cargo test -- --test-threads=1
```

### TUI doesn't render correctly

Ensure your terminal supports:
- 256 colors
- Unicode characters
- Alternate screen buffer

Test with: `echo $TERM` (should be `xterm-256color` or similar)
