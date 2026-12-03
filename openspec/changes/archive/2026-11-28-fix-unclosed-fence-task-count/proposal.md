---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/cflx-proposal-validation/spec.md
  - src/task_parser.rs
  - src/openspec_cmd/validation.rs
  - src/execution/apply.rs
  - src/execution/archive.rs
verifications:
  - id: unclosed-fence-task-count
    requirement: An unclosed tasks.md code fence never hides checkbox tasks from task progress, task counting, or task validation, and validation reports it
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/task_parser.rs
    evidence: cargo test --lib unclosed_fence
    rerun: cargo test --lib unclosed_fence
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Fix task count behind an unclosed code fence

**Change Type**: implementation

## Premise / Context

- Requested artifact: `implementation` (bug fix with regression tests; the
  spec delta records the contract the fix must satisfy).
- Conflux decides "apply is done" and "archive may start" from the checkbox
  count of `tasks.md`. Lines inside a Markdown code fence are skipped so that
  recovered acceptance notes cannot change the count.
- A fence that never closes hides every line after it, including real
  unchecked tasks. The count then reads complete while work is still open.
- `FenceTracker` (`src/task_parser.rs:513-538`) is the single fence definition
  for `tasks.md`; this change keeps it that way and adds no second one.
- `openspec/CONSTITUTION.md` law 3 (truthful completion) is what the current
  behaviour breaks: a change is treated as complete on a count that omits
  unchecked tasks. Law 1 is untouched: the fix reads only `tasks.md`.

## Problem / Context

`parse_content` (`src/task_parser.rs:82-116`) skips every line for which
`FenceTracker::observe` returns true (`task_parser.rs:87-90`). A fence opens on
any leading run of three or more backticks or tildes and closes only on a run
of the same marker that is at least as long with nothing after it
(`markdown_fence`, `task_parser.rs:493-504`; `observe`, `task_parser.rs:520-533`).
Nothing happens when the document ends with the fence still open.

This `tasks.md`:

`````
- [x] 1. A
````md
example
```
- [ ] 2. B
`````

opens a 4-backtick fence, never closes it (the 3-backtick line is too short),
and reads as 1/1. Task 2 is invisible. The completion checks then pass:

- `is_progress_complete` — `progress.total > 0 && progress.completed >= progress.total`
  (`src/execution/apply.rs:1813-1815`);
- `verify_task_completion` — same expression (`src/execution/archive.rs:941`);
- `TaskProgress::is_complete` (`src/execution/types.rs:170-172`) and the web
  status (`src/web/state.rs:251-252`).

All of them read `parse_content` through `task_file::parse_progress`
(`src/task_file.rs:957`).

A second way to open a fence by accident: a line that only *starts* with
inline code, for example `` ```cargo test``` passes ``. `markdown_fence` looks
at the leading run only, so this line opens a 3-backtick fence. CommonMark
forbids that: the info string of a backtick fence may not contain a backtick
(CommonMark 0.31.2, section 4.5 "Fenced code blocks"), so such a line is a
paragraph with a code span, not a fence opener.

The same unclosed-fence condition is handled three different ways today:

| Consumer | Location | Unclosed fence |
| --- | --- | --- |
| `top_level_sections` (follow-up mutation) | `src/task_parser.rs:575-604` | hard error (`:592-598`) |
| `parse_content` (runtime progress) | `src/task_parser.rs:82-116` | silent undercount |
| `count_tasks` (`openspec list/show`) | `src/openspec_cmd/validation.rs:413-450` | silent undercount |
| `validate_tasks_content` (`openspec validate`, pre-accept format gate) | `src/openspec_cmd/validation.rs:1620`, skip at `:1663-1665` | silent: hidden lines are not validated |

`cflx openspec validate <id> --strict` does **not** report an unclosed fence
today. Checked with `cflx v0.6.328-rc.5` on a throwaway change whose
`tasks.md` is the example above: output `✓ Validation passed`, exit status 0,
and `cflx openspec list` shows `Tasks: 1/1`.

## Proposed Solution

One rule, applied to the three counting/validating consumers:

> When `tasks.md` ends with a fence still open, the opener line of that fence
> and every line after it are **not** fenced. They are read as ordinary lines.

1. **Inline code does not open a fence.** In `markdown_fence`
   (`src/task_parser.rs:493-504`), return `None` when the marker is a backtick
   and the text after the leading run contains a backtick. Tilde lines are
   unchanged (CommonMark allows backticks and tildes in a tilde info string).
2. **One shared helper next to `FenceTracker`** in `src/task_parser.rs`:

   ```rust
   /// Per-line fenced flags for `content.lines()`, plus the 1-based line
   /// number of a fence opener that is still open at end of input.
   pub(crate) fn fenced_lines(content: &str) -> (Vec<bool>, Option<usize>)
   ```

   It feeds every line of `content.lines()` to one `FenceTracker`, remembers
   the index of the line that last moved the tracker from closed to open, and,
   if the tracker is still open after the last line, sets the flags from that
   index to the end to `false` and returns that line number. The tail is not
   scanned again for further fences.
3. **Use it in the three consumers**, replacing their own
   `FenceTracker::observe` call with the flag for the current line:
   `parse_content` (`task_parser.rs:85-90`), `count_tasks`
   (`validation.rs:422-428`), `validate_tasks_content`
   (`validation.rs:1649`, `:1663-1665`).
4. **Validation reports it.** `validate_tasks_content` pushes one error when
   the helper returns a line number, in every mode (strict or not, any
   evidence mode):

   ```
   <change-id>: tasks.md:<line>: Unclosed code fence: opened here and never closed; lines from here to the end of the file are read as ordinary task lines
   ```

Rejected alternatives:

- **Hard error from `parse_content`** (as `top_level_sections` does). It would
  turn every progress read — TUI refresh, web state, apply loop — into an
  error path and needs new handling at each caller. Recounting needs none and
  still fails closed.
- **Scan the unfenced tail again for nested fences.** In the example the
  3-backtick line would then open a new fence and hide task 2 again unless the
  scan repeats until it converges. The no-rescan rule is linear and can only
  count more lines, never fewer.
- **Treat a shorter run as a closer.** That breaks the dynamically sized
  recovered-notes literals (`recovered_fence_length`, `task_parser.rs:698-711`),
  which rely on a shorter inner run staying inside the fence.

Consequence, accepted on purpose: after an unclosed opener, checkbox-like text
that the author meant as an example is counted as a task. Progress reads
incomplete rather than complete, and the validation error names the line to
fix.

## Acceptance Criteria

1. The example above reads as 1 completed of 2 tasks from `parse_content` and
   from `count_tasks`; it is not complete.
2. A document with only checked tasks before an unclosed fence and no checkbox
   after it keeps its count (for example 1/1).
3. A properly closed 4-backtick fence that contains a 3-backtick line still
   hides its whole content from the count and from validation.
4. A line starting with inline triple backticks
   (`` ```cargo test``` passes ``) does not open a fence: a checkbox after it
   is counted, and no unclosed-fence error is reported.
5. An unclosed tilde fence follows the same rule as an unclosed backtick fence.
6. `validate_tasks_content` returns exactly one error containing
   `Unclosed code fence` and the opener's line number for the example, with
   `strict` false and with `strict` true; a document with only closed fences
   returns none.
7. The follow-up mutation path still refuses an unclosed fence with its
   existing hard error, and `tasks.md` stays unchanged.

## Explicit Completion Conditions

- `markdown_fence` returns `None` for a backtick run whose remainder contains
  a backtick.
- `fenced_lines` exists in `src/task_parser.rs` and is the only place that
  decides what happens at end of input with a fence open, for `parse_content`,
  `count_tasks`, and `validate_tasks_content`. None of those three functions
  constructs its own `FenceTracker`.
- `cargo test --lib unclosed_fence` selects the two existing mutation-path
  tests (`unclosed_fence_is_a_hard_error_that_changes_nothing`,
  `unclosed_fence_inside_the_follow_up_section_is_a_hard_error`) plus the new
  tests for criteria 1-6, all passing, each under one second, no `heavy`
  marker.
- The tests for criteria 1, 4, and 6 fail against the current implementation.
- Source changes are limited to `src/task_parser.rs`,
  `src/openspec_cmd/validation.rs`, and the test module in
  `src/openspec_cmd.rs`.

## Preserved Contracts

- `FenceTracker` stays the single fence definition for `tasks.md`; its
  open/close rule for closed fences is unchanged, so every existing fence test
  keeps its result (`task_progress_ignores_dynamic_and_tilde_fences`,
  `count_tasks_ignores_checkbox_text_inside_fences`,
  `count_tasks_ignores_tilde_and_dynamic_fences`,
  `validate_tasks_ignores_recovered_notes_inside_fences`).
- `top_level_sections` keeps its hard error and its own tracker
  (`src/task_parser.rs:575-604`); `unknown_follow_up_payload` and
  `recovered_payloads` keep their bodies. They see the `markdown_fence` change
  only: an inline-code line no longer opens a fence there either.
- Signatures of `parse_content`, `count_tasks`, `validate_tasks_content`,
  `validate_task_format`, and all completion checks.
- `tasks.json` handling.
- No new configuration, flag, or CLI output format.

## Failure Behavior

- Runtime progress never errors on an unclosed fence; it counts the tail.
- The validation error is a normal task-format error. It therefore fails
  `cflx openspec validate` (plain, `--strict`, `--archive-gate`) and is
  returned by `validate_task_format` (`validation.rs:1393-1400`), which the
  pre-accept gate reads (`check_task_format`, `src/execution/apply.rs:189-203`).
  A change whose checkboxes are all checked but whose `tasks.md` has an
  unclosed fence is sent back to apply for a task-format repair instead of
  being handed to acceptance. That is intended.

## Out of Scope

- Unifying the two task regexes (`task_regex`, `src/task_parser.rs:63-72`, vs.
  `CHECKBOX_RE`, `src/openspec_cmd/validation.rs:416`) or the section filters
  (`count_tasks` skips narrative sections, `parse_content` does not). Known
  separate issue.
- The acceptance-verdict fence scanner (`verdict_markdown_fence`,
  `src/acceptance.rs:975`): it parses agent output, not `tasks.md`.
- CommonMark's "at most three spaces of indentation" rule for fences;
  `markdown_fence` keeps `trim_start`.
- Changing the mutation path's hard error into a recount.
- The repository-wide format/lint gate: the tracked `.pre-commit-config.yaml`
  runs `rustfmt` and `clippy` for commits that touch `src/**/*.rs`, which this
  change does; `make check` and CI stay the full validation path. It gets no
  task here.

## Assumptions

- Decided without user input: the recount rule above (no second scan of the
  tail) and the unconditional validation error.
- Decided without user input: the spec delta is an ADDED requirement in
  `cflx-proposal-validation`. No canonical requirement mentions fences today
  (the fence clause of the archived
  `2026-07-27-recover-acceptance-follow-up-content` delta is no longer in
  `openspec/specs/parallel-execution/spec.md`), and
  `cflx-proposal-validation` already owns "Task counting and task validation
  MUST use the same classification contract".
- Active changes on `develop` are assumed to have no unclosed fence in
  `tasks.md`; one that does will get the new validation error and a
  task-format repair cycle, which is the intended outcome.
