## Worker handoff (execution instructions; approved scope unchanged)

On asagi use `/home/tumf/.local/bin/claude-auto` for Claude CLI work. For the implementation-stage independent review, run a separate focused, read-only review of the fixed candidate from the candidate directory. Export PATH=/home/tumf/.local/bin:/home/tumf/.cargo/bin:/usr/local/bin:/usr/bin:/bin and CLAUDE_CODE_DISABLE_AUTO_MEMORY=1. Write a self-contained review prompt to a private UUID-named absolute SSD file, then run:

```
/home/tumf/bin/with-ssd-tmp /home/tumf/.cargo/bin/agent-exec run --until 100 --stdin-file "$PROMPT_FILE" -- /home/tumf/.local/bin/claude-auto-fable --output-format stream-json --verbose --include-partial-messages --restricted --permission-mode dontAsk --tools Read,Glob,Grep --allowedTools Read,Glob,Grep --print
```

Do not use direct Claude, built-in Agent/Task, `--model` overrides, shared memory writes, environment dumps or shell snapshot reads. No push, deployment, or unrelated work. Return job ID, raw log path, actual launch argv, final answer and actual responding model/fallback. Preserve gate receipts and raw logs with hashes outside the acceptance cache before settlement. Do not accept a checkbox or wrapper exit alone. On 429 inspect actual route/log and job state; do not duplicate jobs or restart owner. Report any conflict with the approved scope to parent rather than weakening verification.

## Implementation and verification

- [ ] The existing Linux checks job MUST execute `cargo check --locked -p cflx --no-default-features` as a required step whenever that workflow runs for a pull request. A nonzero exit MUST fail the job. (verification: integration: `src/client/mod.rs` feature-disabled client compilation, `.github/workflows/ci.yml`, `cargo check --locked -p cflx --no-default-features`; verification-id: gate-linux-no-default-build-local)
- [ ] Add one unconditional run step using the installed toolchain and existing cache. Inspect the workflow for the exact command and ordinary failure propagation; execute the same command locally and require exit zero. (verification: integration: `src/client/mod.rs` feature-disabled client compilation, `.github/workflows/ci.yml`, `cargo check --locked -p cflx --no-default-features`; verification-id: gate-linux-no-default-build-local)
