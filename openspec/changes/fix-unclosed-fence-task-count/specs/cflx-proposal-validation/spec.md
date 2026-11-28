## ADDED Requirements

### Requirement: Unclosed tasks.md fence never hides tasks

Runtime task progress, native task counting, and native task validation MUST share one Markdown fence definition for `tasks.md` and MUST treat checkbox-like content inside a closed backtick or tilde fence as inert. A fence closes only on a run of the same marker that is at least as long as the opener and has no trailing text.

When `tasks.md` ends with a fence still open, the opener line and every following line MUST be read as ordinary lines by task progress, task counting, and task validation, so an unclosed fence can only increase the number of counted tasks. Task progress MUST NOT report completion while an unchecked checkbox task follows an unclosed fence opener.

A line whose leading backtick run is followed by text containing another backtick is inline code and MUST NOT open a fence, matching the CommonMark rule that a backtick fence's info string cannot contain a backtick.

Native task validation MUST report an unclosed fence in `tasks.md` as an error naming the opener's line, in plain, strict, and archive-gate modes. Runtime-owned follow-up mutation MUST keep refusing an unclosed fence without changing the file.

#### Scenario: Unchecked task after an unclosed fence is counted

**Given**: `tasks.md` contains a checked task, then a four-backtick fence opener, then a three-backtick line, then an unchecked task, and no closing run of four or more backticks
**When**: runtime task progress and native task counting read the file
**Then**: both report one completed task out of two
**And**: the change is not treated as task-complete

#### Scenario: Unclosed fence with no task after it keeps the count

**Given**: `tasks.md` contains only checked tasks before an unclosed fence opener and no checkbox line after it
**When**: task progress is read
**Then**: the completed and total counts equal the number of checked tasks before the opener

#### Scenario: Closed long fence still hides a shorter run

**Given**: `tasks.md` contains a four-backtick fence that encloses a three-backtick line and checkbox text and is closed by a four-backtick line
**When**: task progress, task counting, and task validation read the file
**Then**: the enclosed checkbox text is not counted and creates no validation finding
**And**: a checkbox task after the closing line is counted

#### Scenario: Inline code at line start does not open a fence

**Given**: `tasks.md` contains the line `` ```cargo test``` passes `` followed by an unchecked checkbox task
**When**: task progress and task validation read the file
**Then**: the checkbox task is counted
**And**: no unclosed-fence error is reported

#### Scenario: Unclosed tilde fence follows the same rule

**Given**: `tasks.md` contains a checked task, then a `~~~~` opener, then a `~~~` line, then an unchecked task, and no closing run of four or more tildes
**When**: task progress is read
**Then**: it reports one completed task out of two

#### Scenario: Validation reports the unclosed fence

**Given**: `tasks.md` ends with a fence still open
**When**: `cflx openspec validate` runs for the change with or without `--strict`
**Then**: validation fails with an error that names `tasks.md`, the opener's line number, and the unclosed code fence

<!-- Expected canonical result after archive: cflx-proposal-validation gains one requirement stating that an unclosed tasks.md fence is read as ordinary lines by progress, counting, and validation, that inline code does not open a fence, and that validation reports the unclosed fence. -->
