## Implementation Tasks

- [x] Reject zero in shared post-merge validation in `src/config/types.rs`. Return a field-specific configuration error; preserve the getter, merge, partial loaders, CLI and scheduler. (verification: unit: `src/config/mod.rs`, `cargo test --lib workspace_limit_config`; verification-id: workspace-limit-config)
- [x] Add `workspace_limit_config` regressions in otherwise valid local fixtures using the real JSONC parser, merge, validator and getter. Assert `ConfigLoad` with field, zero and minimum for standalone zero, inherited zero and positive overridden by zero; assert success and exact values for all-omitted (3), explicit 1, another positive and zero overridden by positive. No shared user config or owner. Require a nonempty test selection covering all cases. (verification: unit: `src/config/mod.rs`, `cargo test --lib workspace_limit_config`; verification-id: workspace-limit-config)

## Worker instructions: independent defensive review

Before reporting acceptance, have Fable review the candidate config-only diff and regression assertions in a separate same-host job. From the candidate worktree on asagi, set `PROMPT_FILE` to a fresh UUID-named absolute prompt file in a private SSD job directory under `/home/tumf/tmp/work`. Identify candidate revision and changed paths; request a read-only verdict on the effective-value boundary and compatibility. Forbid edits, secret/environment dumps, project memory, services, external search and subagents. Run:

```sh
CLAUDE_CODE_DISABLE_AUTO_MEMORY=1 /home/tumf/.cargo/bin/agent-exec run --cwd "$PWD" --stdin-file "$PROMPT_FILE" -- /home/tumf/.local/bin/claude-auto-fable --restricted --permission-mode dontAsk --tools Read,Glob,Grep --allowedTools Read,Glob,Grep --settings '{"autoMemoryEnabled":false,"disableAllHooks":true}' --no-session-persistence --print --verbose --output-format stream-json
```

Retain candidate SHA, job ID, terminal status, raw log path, actual responding model, verdict and finding dispositions in the acceptance receipt. Wrapper exit alone, fallback, missing verdict, direct Claude or built-in Agent/Task do not establish Fable review. This receipt supplements, not replaces, the declared Rust verification.
