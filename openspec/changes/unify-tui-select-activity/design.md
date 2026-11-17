# Design and bounded proof

## Decision and preserved authority

Use existing is_active_status(status) OR matches!(status, "queued" | "blocked" | "resolve pending"). No new shared/TUI helper or duplicated active array is needed. Do not extend the waits with merge wait or invent a conservative unknown-state policy: both change current semantics. Core admission and row reducer remain authoritative; this method is presentation only. runner adoption stays byte-identical, and tests exercise adoption after handlers so it cannot conceal persistent log/clock damage.

## UI authority and inventory

Exact visual authority: src/tui/render.rs, src/tui/types.rs and existing rendering tests at e4d6f3bc3cb45e9d2bf9096bd8b8b14f078e58fd, with no anatomy, geometry, typography, color, focus, locale, responsive or action-priority changes. The intended difference is choosing the already-existing Running projection for rows mistakenly treated as inactive. Production owner is AppState::try_transition_to_select_at called by handle_resolve_completed and handle_resolve_failed; renderer is crate::tui::render::render using ratatui TestBackend. Test code belongs in processing.rs, not a production renderer refactor. Both 120x36 and 80x24 character viewports use the unchanged renderer. No new theme/layout/native input exception is introduced; existing keyboard and controls policy remains untouched.

Each inventory row is required; table-driven tests enumerate the vocabulary and handler outcomes without ignored cases. A missing required row fails the test through explicit literal expected status-set/row-count assertions. Iterate shared ACTIVE_STATUSES for future-proof active coverage AND assert the present expected six values, so adding a new status requires reviewing this inventory rather than silently claiming coverage. Reuse production buffer helpers conceptually, without exposing private render test helpers.

| ID | Input and action | State/log/clock expectation | Renderer proof |
|---|---|---|---|
| A | Each ACTIVE_STATUSES value (preparing, applying, accepting, rejecting, archiving, resolving), alone; direct transition | Running, current_change/stop mode and run elapsed unfrozen | Running header; no Ready or global success |
| W | Each queued, blocked, resolve pending, alone; direct transition | Same retained Running contract | Existing Running header, no global success |
| RS | Remaining row in each A/W value; another resolving row completes successfully through real handler | Resolver becomes merged; other row/mark untouched; no global success/freeze | Real renderer remains Running and no global-success log, before and after adopt_core_mode(Running) |
| RF | Remaining row in each A/W value; another resolver fails through real handler | Resolver becomes merge wait/error log; other row/mark untouched; no global success/freeze | Same Running proof before/after adoption; row failure log is allowed |
| T | Empty and each existing inactive token: not queued, merge wait, archived, merged, pushed, rejected, unknown | Existing Select, current_change cleared/StopMode None, elapsed frozen, one global success log; second call no duplicate | Existing Ready projection, no redesign |
| N | Select, Stopping, Stopped, Error with A/W and inactive inputs | Entire transition is no-op | Existing mode projection unchanged |
| S | Existing handle_stopped path with active rows | Existing stopped clock/mark/idempotent message behavior | Existing renderer unchanged |

State/timing tests use injected Instants and existing reset_for_run_at/current_total_elapsed_at helpers, not sleeps or wall-clock performance. Around real handlers capture orchestration_elapsed and orchestration_started_at; later injected sample proves continuing growth, not just mode equality. Global success log checks use exact "All changes processed successfully"; scoped merge success is allowed. Tests prove direct handler correctness separately from Core adoption. Rendering assertions use full production terminal buffers at both dimensions for RS/RF preparing/rejecting and unchanged T contrast at minimum; other rows are state/log/clock checked. Bind header assertions to header region so log text cannot substitute. Preserve test fixture path and avoid reading real user state. Render equality for equivalent pre/post states establishes reused visual language, not physical terminal redraw stability.

## Verification ownership

select-activity: cfg(test) unit/renderer matrix, direct and real handler paths; prefix every added test try_transition_to_select for bounded selection. select-regression: existing event handler module including stop/resolve tests. select-format: explicit formatting (hooks are staged-path filtered). No Docker/heavy/full-library repetition is required by Apply. Parent may run focused independent tests; broad pre-existing failures must be reported separately. No external credential or owner is needed.
