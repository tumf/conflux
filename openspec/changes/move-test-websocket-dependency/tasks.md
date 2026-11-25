## Implementation

- [ ] Move the unchanged client declaration in root `Cargo.toml` and clarify its comment. Verify manifest kind, then run `cargo check --locked -p cflx` with and without `--no-default-features` and `cargo test --locked -p cflx --lib web::` on Unix with default features. Require both listener and stream tests to execute and pass. (verification: integration: `Cargo.toml`, `cargo test --locked -p cflx --lib web::`; verification-id: websocket-client-kind)

## Required acceptance evidence

Run the following from the root with pipeline failures enabled. Require exit 0 and `true`; the unchanged manifest must fail. This check is mandatory alongside the declared web tests, which cannot distinguish dependency kinds.

```sh
set -o pipefail
cargo metadata --locked --no-deps --format-version 1 | jq -e '[.packages[] | select(.name=="cflx") | .dependencies[] | select(.name=="tokio-tungstenite")] | length==1 and .[0].kind=="dev" and .[0].req=="^0.24"'
```

Run `cargo test --locked -p cflx --lib web:: -- --list` and require nonzero matches under both `web::listener_tests::` and `web::remote_control_api::tests::stream_tests::` before accepting the passing run.

## Independent review before merge (handoff to parent)

From the candidate worktree on asagi, request a separate read-only review of the pinned manifest diff and test evidence via `agent-exec run --cwd "$PWD" --stdin-file "$PROMPT_FILE" -- /home/tumf/.local/bin/claude-auto-fable --permission-mode dontAsk --tools Read,Glob,Grep --allowedTools Read,Glob,Grep --print --verbose --output-format stream-json`, with `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` and `PROMPT_FILE` set to the absolute path of a fresh UUID-named prompt. No edits, subagents, external search, environment dumps, services or owner commands. Record SHA, job ID, terminal status, raw log path, responding model, verdict and dispositions in the acceptance receipt. A job launch is not a verdict; hold for missing verdict or unresolved findings. This review supplements the local manifest check.
