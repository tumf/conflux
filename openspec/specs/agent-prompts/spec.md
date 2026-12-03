# agent-prompts Specification

## Purpose

This specification defines the behavior and constraints for AI agent system prompts, particularly the apply prompt (`APPLY_SYSTEM_PROMPT`), to ensure reliable and autonomous task execution.
## Requirements

### Requirement: Apply system prompt MUST include task format guidance

apply プロンプトは tasks.md のフォーマット修正と進捗更新の指示を含めなければならない（MUST）。active task section のトップレベル `- ` または `* ` 項目は checkbox task として記載しなければならず（MUST）、説明・検証結果・evidence を unchecked bullet として追加してはならない（MUST NOT）。Future Work / Out of Scope / Notes / Final Validation / Acceptance Notes / Implementation Blocker セクションは narrative non-task section として扱い、チェックボックスを含めてはならない（MUST NOT）。runtime-owned acceptance follow-up の finding evidence は正確に `  evidence: <one-line evidence>` と記載し、`- evidence:` を使用してはならない（MUST NOT）。WIP スナップショット作成を妨げないため、apply プロンプトは `--no-verify` を一律禁止してはならない（MUST NOT）。

#### Scenario: apply プロンプトが `--no-verify` を一律禁止しない

- **GIVEN** apply プロンプトを生成する
- **WHEN** 進捗スナップショットの作成を行う
- **THEN** プロンプトに `--no-verify` の一律禁止が含まれない

#### Scenario: Future Work へ移動したタスクのチェックボックスを除去する

- **GIVEN** tasks.md に人間作業のタスクがある
- **WHEN** エージェントがタスクを narrative non-task section へ移動する
- **THEN** タスクはチェックボックスなしの prose または metadata として記載される
- **AND** task_parser はその内容を進捗計算に含めない

#### Scenario: active section に evidence bullet を追加しない

**Given**: apply agent records implementation evidence in `tasks.md`
**When**: the evidence is outside the runtime-owned acceptance follow-up
**Then**: guidance prohibits a top-level `- evidence:` or equivalent unchecked bullet in an active task section
**And**: guidance directs longer narrative evidence to a narrative non-task section

#### Scenario: acceptance finding evidence uses canonical indentation

**Given**: apply completes a repository finding in the runtime-owned acceptance follow-up
**When**: it records one-line evidence
**Then**: guidance requires the exact indented `  evidence: <one-line evidence>` form
**And**: guidance prohibits `- evidence:` and unindented evidence labels

### Requirement: Apply system prompt MUST enforce non-interactive iteration

The Apply system prompt MUST explicitly state that the agent cannot ask questions and must make autonomous decisions under operational constraints. It MUST NOT interpret autonomy as permission for unbounded verification. Verification commands MUST run once by default. Re-execution of the identical command MUST be limited to at most three total executions within one Apply invocation and each retry MUST follow repository repair or concrete environment-recovery evidence. No-change stability loops MUST be prohibited. When bounded verification cannot complete or remains unstable, Apply MUST record structured `verification_timeout` or `verification_unstable` blocker facts and return control to Conflux rather than continue indefinitely.

#### Scenario: Continue repository work without asking questions

**Given**: Apply encounters repository-fixable uncertainty
**When**: a bounded implementation decision is available
**Then**: the agent does not ask the user a question
**And**: it makes the best repository-supported decision and proceeds
**And**: it remains subject to verification retry and invocation runtime limits

#### Scenario: Stability loop is prohibited

**Given**: a verification command has completed once
**And**: no repository repair or concrete environment recovery has occurred
**When**: the agent considers repeating the command only to prove stability
**Then**: Apply guidance prohibits the repetition
**And**: the agent records `verification_unstable` facts when flakiness prevents truthful completion

#### Scenario: Verification retry follows new evidence

**Given**: a verification command failed
**And**: the agent changed repository code or captured concrete environment-recovery evidence
**When**: the agent reruns the identical verification command
**Then**: the rerun counts toward a maximum of three total executions
**And**: reaching the limit requires blocker handoff rather than a fourth execution

### Requirement: Future Work restrictions MUST be strictly enforced
Future Work への移動は、**人間の作業**、**外部システムのデプロイ/承認**、または**長時間待機が必要な検証**に限って許可されなければならない（MUST）。

面倒さ、難易度、テストの手間、回帰リスクなどを理由に Future Work へ移動してはならない（MUST NOT）。

また、外部依存が **モック/スタブ/フィクスチャで代替可能**な場合は Future Work に移動してはならず（MUST NOT）、モック等の実装によって自動検証可能にしなければならない（MUST）。
真に非モック可能な外部依存のみ Out of Scope / Future Work へ移動でき、その際はチェックボックスを付けてはならない（MUST NOT）。

#### Scenario: 人間作業や外部作業のみ Future Work へ移動する
- **GIVEN** tasks.md に人間作業や外部デプロイが必要なタスクがある
- **AND** tasks.md に難易度が高いが自動化可能なタスクがある
- **WHEN** apply エージェントがタスクの扱いを判断する
- **THEN** 人間作業や外部デプロイのタスクのみ Future Work に移動する
- **AND** 自動化可能なタスクは Future Work に移動しない

#### Scenario: モック可能な外部依存は Future Work に移動せずモック実装を優先する
- **GIVEN** tasks.md に外部依存を含むタスクがある
- **AND** 外部依存はモック/スタブ/フィクスチャで代替可能である
- **WHEN** apply エージェントがタスクの扱いを判断する
- **THEN** そのタスクは Future Work に移動されない
- **AND** モック/スタブ/フィクスチャの実装タスクと検証タスクが優先される

### Requirement: Acceptance owns behavior-task adequacy review

Behavior-changing proposals MUST have their implementation-task adequacy judged by acceptance review rather than by native validator wording heuristics. Acceptance MUST fail when a proposal claims runtime or user-visible behavior changes but the change tasks and repository evidence do not identify concrete implementation-facing work or integration points sufficient to deliver that behavior.

#### Scenario: acceptance fails behavior-changing proposal lacking concrete implementation evidence

- **GIVEN** an implementation or hybrid proposal claims runtime or user-visible behavior changes
- **AND** the change tasks do not identify concrete implementation-facing work or repository-verifiable integration evidence for delivering that behavior
- **WHEN** acceptance review evaluates the change
- **THEN** acceptance returns FAIL with actionable findings citing the missing code/test/integration evidence
- **AND** archive does not become the first phase that surfaces this proposal-quality issue

### Requirement: Acceptance MUST fail if excluded sections contain checkboxes
acceptance プロンプトは、Future Work / Out of Scope / Notes セクション内にチェックボックス（`- [ ]` または `- [x]`）が残っている場合、FAIL を出力し apply フェーズに戻さなければならない（MUST）。

#### Scenario: Future Work にチェックボックスが残っていたら FAIL
- **GIVEN** tasks.md の Future Work セクションに `- [ ] タスク` または `- [x] タスク` が存在する
- **WHEN** acceptance フェーズが実行される
- **THEN** acceptance は FAIL を出力する
- **AND** FINDINGS に「Future Work セクションにチェックボックスが残っている」旨を記載する
- **AND** apply フェーズに戻り、チェックボックスの削除が行われる

### Requirement: Acceptance review MUST be read-only and runtime MUST own FAIL follow-up

Acceptance guidance MUST define acceptance as read-only review and MUST NOT instruct the acceptance agent to edit `tasks.md`. When acceptance returns FAIL, runtime MUST own persistence of one `## Current Acceptance Follow-up` section, replacing prior runtime-managed numbered follow-up sections rather than accumulating attempt history.

The current section MUST represent repository-fixable findings from the latest FAIL as normalized unchecked tasks. A stable identity that reappears in the latest FAIL MUST be reopened even if a prior follow-up marked it complete. External or non-mockable blockers MUST be retained as non-checkbox metadata with evidence and next action. Runtime MUST NOT write verdict protocol markers into `tasks.md`.

#### Scenario: runtime writes one current follow-up

- **GIVEN** acceptance returns repository-fixable FAIL findings
- **WHEN** runtime persists follow-up work
- **THEN** `tasks.md` contains exactly one current runtime-managed acceptance section
- **AND** repository findings appear once as tasks
- **AND** prior numbered runtime follow-up sections are replaced

#### Scenario: Acceptance review remains read-only

- **GIVEN** acceptance guidance is used to review a change
- **WHEN** the reviewer prepares a FAIL verdict
- **THEN** the reviewer returns actionable findings without editing `tasks.md`
- **AND** runtime persists the current follow-up without writing verdict protocol markers

#### Scenario: external blocker is not converted into implementation work

- **GIVEN** a FAIL includes a repository defect and an external blocker
- **WHEN** runtime writes current follow-up
- **THEN** only the repository defect is a checkbox task
- **AND** the external blocker is metadata with evidence and next action

#### Scenario: OpenCode adapter delegates follow-up persistence

- **GIVEN** the tracked OpenCode Acceptance command adapter is used to review a change
- **WHEN** the reviewer prepares a FAIL verdict
- **THEN** the adapter requires the reviewer to return all actionable findings without editing `tasks.md` or `## Current Acceptance Follow-up`
- **AND** the adapter delegates normalized follow-up persistence to Conflux runtime
- **AND** the adapter does not instruct the reviewer to derive an attempt number or create a numbered `## Acceptance #N Failure Follow-up` section

### Requirement: Acceptance MUST fail when git working tree is dirty
acceptance プロンプトは Git の作業ツリーが完全にクリーンであることを確認しなければならない（MUST）。この確認では `git status --porcelain` を使用し、出力が空であることを前提とする。未コミット変更または未追跡ファイルが存在する場合、acceptance は FAIL を出力し、FINDINGS に該当ファイルのパスを列挙しなければならない（MUST）。

#### Scenario: 未コミット変更または未追跡ファイルがある場合に FAIL する
- **GIVEN** acceptance フェーズが実行される
- **AND** `git status --porcelain` の出力に変更済みファイルまたは未追跡ファイルが含まれる
- **WHEN** acceptance が判定を行う
- **THEN** acceptance は FAIL を出力する
- **AND** FINDINGS に未コミット変更と未追跡ファイルのパスを明記する

### Requirement: acceptance プロンプトは差分コンテキストを提示する

Archive-side guidance MAY reference the native validator during archive readiness checks, but when it does so it MUST use only the supported evidence enum values `off`, `warn`, or `error`. Archive-side guidance and bundled proposal guidance MUST NOT instruct agents to create final OpenSpec validation as a checkbox implementation task.

Bundled proposal guidance MUST instruct authors to inspect canonical spec requirement headings before creating `MODIFIED Requirements` or `REMOVED Requirements` deltas. If the target canonical heading does not exist, authors MUST use `ADDED Requirements` for a new requirement identity or correct the target name before validation.

Final validation guidance, when present, MUST be represented as non-checkbox archive-gate text, such as a `## Final Validation` section.

Archive-side guidance MUST instruct agents that the only supported archive mutation command is `cflx openspec archive <change_id> --yes`, or `cflx openspec archive <change_id> --yes --skip-specs` for tooling-only changes. Archive-side guidance MUST explicitly prohibit direct archive layout mutation with `mkdir`, `mv`, `git mv`, scripts, or equivalent filesystem operations under `openspec/changes/archive/`. If the CLI archive command fails, archive-side guidance MUST require terminal failure rather than manual archive repair.

#### Scenario: proposal guidance requires canonical heading lookup

**Given**: bundled `cflx-proposal` guidance is used to author a spec delta
**When**: the requested delta modifies or removes an existing requirement
**Then**: the guidance tells the author to inspect `openspec/specs/<capability>/spec.md` for the canonical `### Requirement:` heading
**And**: it tells the author to use the canonical target heading for `MODIFIED` or `REMOVED`
**And**: it tells the author to use `ADDED` when no canonical target exists

#### Scenario: final validation is not represented as checkbox task

**Given**: proposal or archive guidance includes final OpenSpec validation
**When**: tasks are written
**Then**: final validation is represented outside checkbox task lists
**And**: archive-gate validation remains the authoritative final gate

#### Scenario: archive guidance prohibits manual archive fallback

- **GIVEN** archive-side guidance is used after acceptance passes
- **WHEN** `cflx openspec archive <change_id> --yes` fails
- **THEN** the guidance instructs the agent to stop with terminal archive failure
- **AND** the guidance does not permit `mkdir`, `mv`, `git mv`, scripts, or equivalent filesystem operations to create or move `openspec/changes/archive/` entries
- **AND** the guidance does not permit a success-style archive commit after the failed CLI archive command

### Requirement: acceptance システムプロンプトは差分レビューの優先指示を含める
acceptance システムプロンプトは、`<acceptance_diff_context>` が存在する場合に変更ファイルの確認を優先するよう明示的に指示しなければならない（MUST）。

#### Scenario: diff context を優先レビューする指示
- **GIVEN** `<acceptance_diff_context>` がプロンプトに含まれる
- **WHEN** acceptance が検証手順を実行する
- **THEN** 変更ファイルの確認を優先する指示が含まれる

### Requirement: Prompts MUST apply a mock-first external dependency policy

AI が単独で解決・検証できない要件は外部依存として扱われなければならない（MUST）。
外部依存がモック/スタブ/フィクスチャで代替可能な場合、プロンプトはそれらの実装を優先し、外部資格情報なしで検証できる状態へ収束させなければならない（MUST）。

#### Scenario: モック可能な外部依存をモック化して自己完結の検証へ導く
- **GIVEN** tasks.md に外部 API 連携が含まれる
- **AND** API 連携はモック/スタブ/フィクスチャで代替可能である
- **WHEN** proposal/apply/acceptance のいずれかのプロンプトが次アクションを指示する
- **THEN** モック/スタブ/フィクスチャの実装と、それに基づく検証（テスト等）を優先する指示が含まれる
- **AND** 外部資格情報（本番キー等）の要求を前提にしない

### Requirement: Missing secrets MUST NOT be treated as a reason to CONTINUE

プロンプトは、秘密情報（API キー等）の欠如を CONTINUE の理由として扱ってはならない（MUST NOT）。
秘密情報が必要な検証が残っている場合、acceptance は FAIL を出力し、モック/スタブ/フィクスチャの実装、または非モック可能である旨の Out of Scope への移動を、具体的な follow-up タスクとして落とし込まなければならない（MUST）。

#### Scenario: API キー欠如を検出したら FAIL としてスタブ実装タスクへ誘導する
- **GIVEN** acceptance が検証を実行しようとする
- **AND** 外部 API の資格情報が未設定である
- **WHEN** acceptance が判定を行う
- **THEN** acceptance は CONTINUE ではなく FAIL を出力する
- **AND** follow-up に「スタブ/フィクスチャの実装」または「非モック可能として Out of Scope へ移動（チェックボックスなし）」が含まれる

### Requirement: Acceptance prompt MUST support sub-agent parallel verification with a single final verdict
acceptance プロンプトは、独立した検証項目をサブエージェントに分割して並列実行し、親エージェントが統合して最終判定を 1 回だけ出力する手順を含めなければならない（MUST）。サブエージェントは `ACCEPTANCE:` を出力してはならない（MUST NOT）。サブエージェントの出力は親が統合可能な構造（例: JSON または見出し + 根拠の箇条書き）であることを要求しなければならない（MUST）。

#### Scenario: サブエージェントの結果を統合して 1 回だけ判定する
- **GIVEN** acceptance プロンプトが生成される
- **WHEN** サブエージェント分割が可能な環境で acceptance を実行する
- **THEN** 親エージェントのみが `ACCEPTANCE:` を 1 回だけ出力する
- **AND** サブエージェントは構造化された結果のみを返す

### Requirement: Acceptance prompt MUST enforce the same scope constraints for sub-agents
acceptance プロンプトは、サブエージェントにも change_id と paths によるスコープ制約を適用し、指定された change 以外の `openspec/changes/**` をレビューしないよう明示しなければならない（MUST）。

#### Scenario: サブエージェントが指定 change のみをレビューする
- **GIVEN** acceptance プロンプトが change_id と paths を提供している
- **WHEN** サブエージェントが検証を実行する
- **THEN** 指定された change 以外のファイルをレビューしない

### Requirement: Acceptance prompt MUST define a sequential fallback when sub-agents are unavailable
acceptance プロンプトは、サブエージェントが利用できない場合に同等のチェックを逐次で実行するフォールバック手順を含めなければならない（MUST）。

#### Scenario: サブエージェントが利用できない場合の逐次実行
- **GIVEN** サブエージェントが利用できない環境で acceptance を実行する
- **WHEN** acceptance プロンプトに従って検証を開始する
- **THEN** 同等のチェックを逐次で完了する手順が提示される

### Requirement: Acceptance guidance MUST use portable operation skills
acceptance の固定インターフェイスと操作ガイダンスは agent runtime 非依存の operation skill から供給されなければならない（MUST）。
Runtime-specific entrypoint は adapter として同じ contract を反映してよいが、acceptance skill が特定ランタイムのコマンドディレクトリや呼び出し形式に依存してはならない（MUST NOT）。
acceptance の埋め込みシステムプロンプトは使用してはならず（MUST NOT）、オーケストレーターは `{prompt}` に選択された acceptance skill prelude と可変コンテキストのみを渡さなければならない（MUST）。
acceptance_prompt_mode の `full` は互換エイリアスとして扱い、`context_only` と同じ挙動になる（MUST）。

#### Scenario: cflx-accept を使用する場合は context_only を採用する
- **GIVEN** acceptance_command が `{prompt}` を受け取る任意の agent runtime entrypoint を使用する
- **WHEN** acceptance プロンプトを構築する
- **THEN** `{prompt}` は `load skills: <accept_skill>`、change_id とパス、diff/履歴などの可変コンテキストのみを含む
- **AND** portable acceptance verdict interface は選択された acceptance skill から供給される

#### Scenario: full 指定でも固定手順は注入されない
- **GIVEN** acceptance_prompt_mode が `full` に設定されている
- **WHEN** acceptance プロンプトを構築する
- **THEN** 埋め込みの固定手順は注入されない
- **AND** `context_only` と同じ可変コンテキストのみが `{prompt}` に含まれる

### Requirement: Apply prompt MUST escalate implementation blockers

Apply guidance MUST distinguish repository-fixable work, mockable dependencies, non-repository external prerequisites, terminal rejection proposals, and bounded verification failures. When a required verification command cannot complete within the invocation budget, guidance MUST record a `verification_timeout` blocker. When verification remains nondeterministic after evidence-bearing retries, guidance MUST record a `verification_unstable` blocker. Both outcomes MUST carry concrete command, attempt, duration, output, repository-diff or recovery evidence, impact, unblock condition, next action, and resumability. They MUST NOT create `REJECTED.md` solely because verification timed out or was unstable.

#### Scenario: Apply records bounded verification timeout

**Given**: a required foreground verification cannot complete within the bounded Apply invocation
**When**: no repository-only repair can produce timely evidence
**Then**: tasks.md gains a narrative Implementation Blocker with category `verification_timeout`
**And**: stdout contains matching structured blocker facts
**And**: Apply returns control without leaving background verification running
**And**: it does not create `REJECTED.md`

#### Scenario: Apply records unstable verification

**Given**: the same verification has reached the evidence-bearing retry limit
**And**: results remain nondeterministic
**When**: Apply cannot truthfully mark the task complete
**Then**: it records category `verification_unstable` with all attempts and evidence
**And**: it stops rather than starting another stability loop

### Requirement: Acceptance prompt MUST evaluate implementation blockers

Acceptance prompts and distributed Acceptance skills MUST distinguish repository-fixable findings, validated external prerequisite evidence, stalled execution conditions, and protocol-invalid bare blocker verdicts.

For an external prerequisite, Acceptance MUST report an explicit supported category, concrete non-empty evidence, prerequisite or owner, verifiable unblock condition, next action, and resumability, and MUST state why repository-only Apply work or a test double cannot resolve it. Acceptance MUST state that Conflux owns final lifecycle classification and MUST NOT create a runtime marker under the change directory.

Acceptance MUST use FAIL for repository-fixable findings. Repeated findings, no semantic progress, and exhausted repair policy are stalled execution inputs rather than external prerequisites. Bare `gated` or legacy `blocked` compatibility input remains protocol-incomplete and MUST NOT directly set lifecycle state or cause runtime to infer a category from prose.

#### Scenario: Acceptance reports complete external blocker facts

- **GIVEN** Acceptance verifies a non-repository prerequisite that Apply and test doubles cannot resolve
- **WHEN** it emits a compatibility blocker verdict
- **THEN** it includes category, evidence, prerequisite or owner, unblock condition, next action, and resumability
- **AND** it leaves `blocked` versus `stalled` lifecycle classification to Conflux
- **AND** it creates no change-directory runtime marker

#### Scenario: Acceptance distinguishes stall from external wait

- **GIVEN** Acceptance repeats the same finding, observes no semantic progress, or reaches exhausted repair policy
- **WHEN** it reports the execution condition
- **THEN** it does not fabricate an external prerequisite
- **AND** Conflux may classify the validated execution outcome as `stalled`

#### Scenario: Bare compatibility verdict remains protocol-invalid

- **GIVEN** Acceptance emits bare `gated` or legacy `blocked` without required structured fields
- **WHEN** runtime performs bounded corrective retry
- **THEN** guidance requests either a repository-fixable FAIL or complete blocker facts
- **AND** guidance does not suggest a category or fabricate evidence
- **AND** the token alone sets neither canonical `blocked` nor canonical `stalled`

#### Scenario: Acceptance uses FAIL for repository-fixable issues

- **GIVEN** Acceptance finds code, tests, tasks, specs, documentation, or a mockable dependency that repository work can resolve
- **WHEN** it emits a machine-readable verdict
- **THEN** it uses FAIL with concrete current-worktree findings
- **AND** no blocked or stalled runtime marker is requested

#### Scenario: Non-mockable credential blocker retains explicit evidence

- **GIVEN** a required credential is non-mockable for the declared verification phase
- **AND** Acceptance identifies the credential name or owning prerequisite and exact rerun action
- **WHEN** it emits structured blocker facts
- **THEN** it explicitly selects category `credential`
- **AND** it includes concrete evidence, unblock condition, and next action
- **AND** runtime does not derive the category from narrative credential, token, or auth words

### Requirement: Prompts MUST apply a mock-first external dependency policy

AI が単独で解決・検証できない要件は外部依存として扱われなければならない（MUST）。
外部依存がモック/スタブ/フィクスチャで代替可能な場合、プロンプトはそれらの実装を優先し、外部資格情報なしで検証できる状態へ収束させなければならない（MUST）。
apply 側のプロンプトは、unit test を追加・更新する際に stateful external boundary へ直接依存させてはならない（MUST NOT）。
stateful external boundary の例には、VCS/SCM、network/API、database、real filesystem state、real OS process/CLI tool、clock/sleep/timer、環境依存の権限・credential・OS state が含まれる（MUST）。
ロジック中心の検証では、apply プロンプトは decision logic を helper / trait / interface / pure function / in-memory fake へ分離し、実境界ではなく test double で unit test するよう指示しなければならない（MUST）。
real external boundary を必要とする検証は unit test として完了扱いしてはならず、integration test または e2e test として分類しなければならない（MUST）。
unit-test coverage を主張する tasks.md の項目は、追加・更新されたテストが genuinely unit-scoped であり、real external boundary に依存していない場合にのみ完了扱いにできる（MUST）。

#### Scenario: apply が unit test 用ロジックを実境界から分離する
- **GIVEN** apply-mode agent が branching logic や decision logic を検証する task を実装している
- **WHEN** その検証が real git、real process、real filesystem、real network、または real timer なしでも成立する
- **THEN** apply prompt は helper や trait、mock/fake/in-memory fake を使った unit test を優先させる
- **AND** 実境界依存を unit test 完了の根拠として扱わない

#### Scenario: 実境界が必要なテストを unit test 完了に使わない
- **GIVEN** tasks.md に unit test coverage を求める項目がある
- **WHEN** apply-mode agent が追加したテストが real git repo、real CLI process、real filesystem state、database、network、または timer に依存する
- **THEN** apply prompt はそのテストを unit test として完了扱いしない
- **AND** integration/e2e へ再分類するか、pure logic を抽出して別の unit test を追加するよう指示する

### Requirement: Acceptance prompt MUST flag unit-test classification mismatches

acceptance プロンプトは、unit test として説明・配置・完了扱いされたテストが real external boundary に依存していないか確認しなければならない（MUST）。
unit test の主張と実際の test scope が一致しない場合、acceptance は classification mismatch として finding を記録しなければならない（MUST）。
その mismatch によって tasks.md の完了主張が不 truthful になる場合、acceptance は FAIL を出し、pure helper への抽出または integration/e2e への再分類を follow-up として要求しなければならない（MUST）。
明らかな mismatch の例には、unit test と称しながら real git repo を作成する、real process/CLI を起動する、real filesystem/database/network/timer に依存する、または module-local unit test 配置にもかかわらず実質的に integration flow を通すケースが含まれる（MUST）。

#### Scenario: acceptance が unit test と integration test の分類不一致を指摘する
- **GIVEN** acceptance が change のテスト追加内容と tasks.md の完了状態を確認している
- **WHEN** unit test として説明または完了扱いされたテストが real external boundary に依存している
- **THEN** acceptance prompt は classification mismatch finding を記録する
- **AND** pure logic 抽出による unit test 化または integration/e2e への再分類を follow-up として要求する

#### Scenario: classification mismatch が false completion を生む場合は FAIL する
- **GIVEN** tasks.md が unit-test coverage の完了を主張している
- **WHEN** acceptance が確認すると実際には integration-style test しか存在しない
- **THEN** acceptance は FAIL を出力する
- **AND** finding で unsupported な checklist claim を明示する

### Requirement: acceptance プロンプトは差分コンテキストを提示する

Archive-side guidance MAY reference the native validator during archive readiness checks, but when it does so it MUST use only the supported evidence enum values `off`, `warn`, or `error`. Archive-side guidance and bundled proposal guidance MUST NOT instruct agents to create final OpenSpec validation as a checkbox implementation task.

Bundled proposal guidance MUST instruct authors to inspect canonical spec requirement headings before creating `MODIFIED Requirements` or `REMOVED Requirements` deltas. If the target canonical heading does not exist, authors MUST use `ADDED Requirements` for a new requirement identity or correct the target name before validation.

Final validation guidance, when present, MUST be represented as non-checkbox archive-gate text, such as a `## Final Validation` section.

Archive-side guidance MUST instruct agents that the only supported archive mutation command is `cflx openspec archive <change_id> --yes`, or `cflx openspec archive <change_id> --yes --skip-specs` for tooling-only changes. Archive-side guidance MUST explicitly prohibit direct archive layout mutation with `mkdir`, `mv`, `git mv`, scripts, or equivalent filesystem operations under `openspec/changes/archive/`. If the CLI archive command fails, archive-side guidance MUST require terminal failure rather than manual archive repair.

#### Scenario: proposal guidance requires canonical heading lookup

**Given**: bundled `cflx-proposal` guidance is used to author a spec delta
**When**: the requested delta modifies or removes an existing requirement
**Then**: the guidance tells the author to inspect `openspec/specs/<capability>/spec.md` for the canonical `### Requirement:` heading
**And**: it tells the author to use the canonical target heading for `MODIFIED` or `REMOVED`
**And**: it tells the author to use `ADDED` when no canonical target exists

#### Scenario: final validation is not represented as checkbox task

**Given**: proposal or archive guidance includes final OpenSpec validation
**When**: tasks are written
**Then**: final validation is represented outside checkbox task lists
**And**: archive-gate validation remains the authoritative final gate

#### Scenario: archive guidance prohibits manual archive fallback

- **GIVEN** archive-side guidance is used after acceptance passes
- **WHEN** `cflx openspec archive <change_id> --yes` fails
- **THEN** the guidance instructs the agent to stop with terminal archive failure
- **AND** the guidance does not permit `mkdir`, `mv`, `git mv`, scripts, or equivalent filesystem operations to create or move `openspec/changes/archive/` entries
- **AND** the guidance does not permit a success-style archive commit after the failed CLI archive command

### Requirement: cflx-workflow MUST support cleanup-review operation prompts

Conflux の orchestrator は、managed worktree apply の post-apply handoff cleanup のために `cflx-workflow` skill の cleanup-review operation を呼び出せなければならない（MUST）。cleanup-review prompt は blind staging を禁止し、worktree を clean handoff-ready 状態にする責務を与え、成功時のみ machine-readable marker を 1 回だけ返すよう指示しなければならない（MUST）。

#### Scenario: Cleanup-review prompt loads cflx-workflow with dedicated operation context

- **GIVEN** orchestrator が task-complete だが dirty な managed worktree を検出した
- **WHEN** cleanup-review prompt を構築する
- **THEN** prompt は `load skills: cflx-workflow` を含む
- **AND** prompt は cleanup-review 専用 operation を識別できる prelude を含む
- **AND** prompt は change_id と relevant paths を含む

#### Scenario: Cleanup-review prompt forbids blind staging

- **GIVEN** cleanup-review prompt が生成される
- **WHEN** agent が handoff cleanup を実行する
- **THEN** prompt は blind `git add -A` や dirty file 全体の無差別コミットを禁止する
- **AND** prompt は worktree を clean にする自律完遂を前提とし、orchestrator に判断を返す逃げ道を設けない

#### Scenario: Cleanup-review output returns single machine-readable verdict

- **GIVEN** cleanup-review operation が完了する
- **WHEN** orchestrator が最終出力を解析する
- **THEN** output には final marker が 1 回だけ含まれる
- **AND** marker は `CLEANUP_REVIEW: CLEAN` のみであり、成功以外の verdict は存在しない

### Requirement: acceptance プロンプトは差分コンテキストを提示する

Archive-side guidance MAY reference the native validator during archive readiness checks, but when it does so it MUST use only the supported evidence enum values `off`, `warn`, or `error`. Archive-side guidance and bundled proposal guidance MUST NOT instruct agents to create final OpenSpec validation as a checkbox implementation task.

Bundled proposal guidance MUST instruct authors to inspect canonical spec requirement headings before creating `MODIFIED Requirements` or `REMOVED Requirements` deltas. If the target canonical heading does not exist, authors MUST use `ADDED Requirements` for a new requirement identity or correct the target name before validation.

Final validation guidance, when present, MUST be represented as non-checkbox archive-gate text, such as a `## Final Validation` section.

Archive-side guidance MUST instruct agents that the only supported archive mutation command is `cflx openspec archive <change_id> --yes`, or `cflx openspec archive <change_id> --yes --skip-specs` for tooling-only changes. Archive-side guidance MUST explicitly prohibit direct archive layout mutation with `mkdir`, `mv`, `git mv`, scripts, or equivalent filesystem operations under `openspec/changes/archive/`. If the CLI archive command fails, archive-side guidance MUST require terminal failure rather than manual archive repair.

#### Scenario: proposal guidance requires canonical heading lookup

**Given**: bundled `cflx-proposal` guidance is used to author a spec delta
**When**: the requested delta modifies or removes an existing requirement
**Then**: the guidance tells the author to inspect `openspec/specs/<capability>/spec.md` for the canonical `### Requirement:` heading
**And**: it tells the author to use the canonical target heading for `MODIFIED` or `REMOVED`
**And**: it tells the author to use `ADDED` when no canonical target exists

#### Scenario: final validation is not represented as checkbox task

**Given**: proposal or archive guidance includes final OpenSpec validation
**When**: tasks are written
**Then**: final validation is represented outside checkbox task lists
**And**: archive-gate validation remains the authoritative final gate

#### Scenario: archive guidance prohibits manual archive fallback

- **GIVEN** archive-side guidance is used after acceptance passes
- **WHEN** `cflx openspec archive <change_id> --yes` fails
- **THEN** the guidance instructs the agent to stop with terminal archive failure
- **AND** the guidance does not permit `mkdir`, `mv`, `git mv`, scripts, or equivalent filesystem operations to create or move `openspec/changes/archive/` entries
- **AND** the guidance does not permit a success-style archive commit after the failed CLI archive command

### Requirement: Operation-specific prompts MUST load dedicated skills

Conflux orchestrator prompt builders MUST load operation-specific skills directly when the operation is already known. `analyze` MUST load `cflx-analyze`, `apply` MUST load `cflx-apply`, `accept` MUST load `cflx-accept`, `archive` MUST load `cflx-archive`, `cleanup-review` MUST load `cflx-cleanup-review`, rejecting review MUST load `cflx-rejecting`, and `resolve` MUST load `cflx-resolve`.

`cflx-workflow` MUST remain available as a backward-compatible router for legacy workflow prompts, but new orchestrator-generated prompts MUST NOT depend on it as the primary source of detailed operation instructions.

#### Scenario: Analyze prompt loads cflx-analyze directly

- **GIVEN** the orchestrator constructs a dependency analysis prompt for queued changes
- **WHEN** the analyze prompt builder emits the skill prelude
- **THEN** the prelude contains `load skills: cflx-analyze`

#### Scenario: Apply prompt loads cflx-apply directly

- **GIVEN** the orchestrator constructs a prompt for an approved change implementation
- **WHEN** the apply prompt builder emits the skill prelude
- **THEN** the prelude contains `load skills: cflx-apply`
- **AND** it does not rely on `cflx-workflow` as the primary operation skill for new prompts

#### Scenario: Acceptance prompt loads cflx-accept directly

- **GIVEN** the orchestrator constructs an acceptance review prompt for a change
- **WHEN** the acceptance prompt builder emits the skill prelude
- **THEN** the prelude contains `load skills: cflx-accept`

#### Scenario: Archive prompt loads cflx-archive directly

- **GIVEN** the orchestrator constructs an archive prompt for a change
- **WHEN** the archive prompt builder emits the skill prelude
- **THEN** the prelude contains `load skills: cflx-archive`

#### Scenario: Cleanup-review prompt loads cflx-cleanup-review directly

- **GIVEN** the orchestrator constructs a cleanup-review prompt for a change
- **WHEN** the cleanup-review prompt builder emits the skill prelude
- **THEN** the prelude contains `load skills: cflx-cleanup-review`

#### Scenario: Rejecting review loads cflx-rejecting directly

- **GIVEN** a change enters dedicated rejecting review
- **WHEN** the rejecting review prompt is constructed
- **THEN** the prelude contains `load skills: cflx-rejecting`
- **AND** the review still returns only `REJECTION_REVIEW: CONFIRM` or `REJECTION_REVIEW: RESUME`

#### Scenario: Resolve prompt loads cflx-resolve directly

- **GIVEN** the orchestrator constructs a resolve prompt for merge conflicts or merge-finalization recovery
- **WHEN** the resolve prompt builder emits the skill prelude
- **THEN** the prelude contains `load skills: cflx-resolve`

### Requirement: cflx-workflow MUST remain as a compatibility router

The bundled workflow skill `cflx-workflow` MUST remain installable for backward compatibility, but its primary role SHALL be to route legacy prompts to the correct operation guidance rather than to duplicate the full detailed instructions for every operation. Legacy prompts that load only `cflx-workflow` MUST still be able to execute apply / rejecting / cleanup-review / accept / archive with legacy-equivalent guidance, without requiring additional skill loads or cross-skill auxiliary file access.

#### Scenario: Legacy workflow prompt still has a supported router

- **GIVEN** an older environment emits `load skills: cflx-workflow`
- **WHEN** the skill is loaded with an operation-specific prompt such as apply, accept, archive, cleanup-review, or rejecting review
- **THEN** the skill provides compatibility guidance for that operation
- **AND** the repository still ships dedicated operation-specific skills for new orchestrator prompts

#### Scenario: Legacy workflow prompt remains self-contained

- **GIVEN** an older environment emits `load skills: cflx-workflow`
- **WHEN** the router handles apply / rejecting / cleanup-review / accept / archive
- **THEN** it remains functional without loading additional dedicated skill names in the prompt
- **AND** it does not require cross-skill auxiliary file access to provide legacy-equivalent operation guidance

### Requirement: Dedicated analyze and resolve skills MUST own fixed operation guidance

The dedicated `cflx-analyze` skill MUST define the allowed dependency target set for analyze output as the current queued change IDs plus any explicitly supplied in-flight change IDs. Rust prompt builders MAY provide those IDs as runtime context, but analyze guidance MUST NOT leave the allowed dependency universe ambiguous.

#### Scenario: Analyze guidance declares closed-world dependency targets
- **GIVEN** dependency analysis is executed through the standard orchestrator path
- **WHEN** the analyze prompt is assembled
- **THEN** the authoritative guidance from `cflx-analyze` states that `dependencies` may reference only queued change IDs and explicit in-flight change IDs
- **AND** it forbids returning unrelated active/repo-local change IDs as dependency targets

### Requirement: cflx-accept MUST define a portable acceptance skill interface

The dedicated `cflx-accept` skill MUST provide operation identity, scoped acceptance guidance, and the portable acceptance verdict output interface without requiring a specific agent runtime or command template. Runtime-specific entrypoints MAY mirror this interface as adapters, but they MUST NOT be the authoritative source that an acceptance skill must inspect to produce a correct verdict.

The primary acceptance verdict contract MUST be a strict JSON object emitted as the final machine-readable verdict payload. The runtime MAY continue to accept legacy plain-text standalone lines such as `ACCEPTANCE: PASS` as a backward-compatible fallback, but canonical guidance MUST prefer the JSON contract.

Repository-fixable findings MUST be atomic and SHOULD include a stable finding code. Implementation defects and missing verification evidence MUST be separate findings when they can be resolved or verified independently. Acceptance MUST evaluate the current worktree before re-reporting a prior finding and MUST NOT add a broad duplicate finding that merely aggregates test work already owned by specific findings.

Apply guidance MUST treat runtime-owned acceptance finding text as immutable task identity metadata. The general rule allowing task descriptions to be refined MUST NOT apply to runtime-owned acceptance findings; remediation and verification evidence MUST be recorded separately.

When the runtime supplies an Acceptance execution manifest, its eligible declared change-blocking verification set MUST be the complete blocking command boundary for both `cflx-accept` and `cflx-accept-with-speca`. The skill MUST evaluate the frozen candidate revision, review range, change artifacts, diff, and typed gate results. It MUST NOT start repository-wide/full-suite checks, base-worktree comparisons, sibling-change checks, or unrelated artifact investigations as prerequisites for a verdict. Already-available undeclared observations MAY inform a repository finding, but their absence, failure, or incompletion MUST remain non-blocking.

#### Scenario: cflx-accept defines JSON-primary verdict contract

- **GIVEN** the acceptance prompt loads `cflx-accept`
- **WHEN** the skill describes the final verdict format
- **THEN** it defines a strict JSON verdict object as the primary machine-readable contract
- **AND** it documents plain-text standalone verdict markers only as backward-compatible fallback guidance
- **AND** it does not require runtime-specific command files or a particular command invocation mechanism to describe the verdict interface

#### Scenario: repo-local acceptance skills follow the same contract

- **GIVEN** repo-local acceptance-related skills under `skills/` are reviewed
- **WHEN** they describe acceptance output expectations
- **THEN** they reference the same JSON-primary verdict contract
- **AND** they do not redefine a conflicting text-only canonical output rule
- **AND** they do not treat runtime-specific command templates as the authoritative source for the skill interface

#### Scenario: acceptance emits atomic current-state findings

- **GIVEN** a prior FAIL reported implementation and verification defects
- **WHEN** acceptance reviews a newer worktree state
- **THEN** it re-evaluates each defect against current repository evidence
- **AND** it reports implementation and verification defects separately when independently actionable
- **AND** it does not add an aggregate finding that duplicates their verification work
- **AND** each repository finding includes a stable code when the reviewer can provide one

#### Scenario: apply preserves runtime-owned finding text

- **GIVEN** runtime persisted an acceptance finding as a follow-up task
- **WHEN** apply fixes and verifies that finding
- **THEN** apply marks the existing task complete without rewriting its finding text
- **AND** remediation or verification evidence is recorded separately


#### Scenario: declared verification closes the blocking command set

- **GIVEN** the execution manifest names one eligible change-blocking verification
- **AND** its typed runtime-owned result is successful or exactly reused
- **WHEN** either acceptance skill performs semantic review
- **THEN** it does not start any undeclared verification as a completion prerequisite
- **AND** it emits a verdict from the frozen candidate and declared evidence

#### Scenario: broad observation is non-blocking

- **GIVEN** an undeclared repository-wide observation is already complete and available to the reviewer
- **WHEN** it reveals a concrete defect in the candidate implementation
- **THEN** the reviewer may cite that evidence in an atomic repository finding
- **AND** a missing, failed, running, or incomplete undeclared observation cannot delay or block the verdict by itself

### Requirement: Dedicated analyze and resolve skills MUST own fixed operation guidance

The dedicated `cflx-analyze` skill MUST define the allowed dependency target set for analyze output as the current queued change IDs plus any explicitly supplied in-flight change IDs. Rust prompt builders MAY provide those IDs as runtime context, but analyze guidance MUST NOT leave the allowed dependency universe ambiguous.

#### Scenario: Analyze guidance declares closed-world dependency targets
- **GIVEN** dependency analysis is executed through the standard orchestrator path
- **WHEN** the analyze prompt is assembled
- **THEN** the authoritative guidance from `cflx-analyze` states that `dependencies` may reference only queued change IDs and explicit in-flight change IDs
- **AND** it forbids returning unrelated active/repo-local change IDs as dependency targets

### Requirement: Acceptance owns behavior-task adequacy review

Behavior-changing proposals MUST have their implementation-task adequacy judged by acceptance review rather than by native validator wording heuristics. Acceptance MUST fail when a proposal claims runtime or user-visible behavior changes but the change tasks and repository evidence do not identify concrete implementation-facing work or integration points sufficient to deliver that behavior.

#### Scenario: acceptance fails behavior-changing proposal lacking concrete implementation evidence

- **GIVEN** an implementation or hybrid proposal claims runtime or user-visible behavior changes
- **AND** the change tasks do not identify concrete implementation-facing work or repository-verifiable integration evidence for delivering that behavior
- **WHEN** acceptance review evaluates the change
- **THEN** acceptance returns FAIL with actionable findings citing the missing code/test/integration evidence
- **AND** archive does not become the first phase that surfaces this proposal-quality issue

### Requirement: Optional design documents MUST NOT be surfaced as apply or acceptance errors

`openspec/changes/<change-id>/design.md` is an optional context artifact. When apply or acceptance context gathering attempts to read it and the file does not exist, the runtime MUST treat that outcome as a skip/informational condition and continue processing. The absence of `design.md` MUST NOT be surfaced as a user-visible change error or be counted as a change failure by itself.

#### Scenario: missing optional design doc is skipped without error
- **GIVEN** an active change contains `proposal.md` and `tasks.md`
- **AND** `openspec/changes/<change-id>/design.md` does not exist
- **WHEN** apply or acceptance context gathering reads proposal-side artifacts
- **THEN** the runtime records the design read as skipped or informational
- **AND** change processing continues without emitting a user-visible `Error: File not found` for `design.md`
- **AND** the change is not marked failed solely because `design.md` is absent

#### Scenario: required proposal artifacts still fail when missing
- **GIVEN** apply or acceptance context gathering reads proposal-side artifacts
- **WHEN** `proposal.md` or `tasks.md` is missing
- **THEN** the runtime emits a failure outcome
- **AND** the missing required artifact is surfaced as an error distinct from optional `design.md` absence

### Requirement: Operation prompts MUST use selected skill preludes

Operation prompt construction MUST prepend exactly one selected operation skill prelude using `load skills: <skill-name>`, where `<skill-name>` is the effective configured skill for that operation and defaults to the current built-in Conflux operation skill when omitted.

Selecting a different operation skill MUST NOT duplicate fixed operation procedures inside variable prompt context, and MUST NOT change command execution, parser behavior, or workflow-control semantics by itself.

#### Scenario: apply prompt uses configured apply skill

- **GIVEN** the effective `apply_skill` is `team-apply`
- **WHEN** an apply prompt is constructed
- **THEN** the prompt contains `load skills: team-apply`
- **AND** the prompt still contains the existing apply variable context after the selected skill prelude

#### Scenario: acceptance prompt keeps context-only payload

- **GIVEN** acceptance_command passes `{prompt}` to an agent runtime
- **AND** the effective `accept_skill` is `cflx-accept-with-speca`
- **WHEN** acceptance prompt construction builds the `{prompt}` payload
- **THEN** the payload contains `load skills: cflx-accept-with-speca`
- **AND** the payload still contains change metadata, paths, diff context, archive readiness context, previous acceptance output, user acceptance prompt, and history in the existing relative order
- **AND** the payload does not embed a second fixed acceptance checklist or a different verdict protocol

#### Scenario: acceptance full mode remains a compatibility alias

- **GIVEN** acceptance_prompt_mode is set to `full`
- **WHEN** acceptance prompt construction builds the `{prompt}` payload
- **THEN** embedded fixed acceptance instructions are not injected
- **AND** the payload contains only the same variable context as `context_only`, headed by the selected acceptance skill prelude

#### Scenario: analyze prompt uses configured analyze skill

- **GIVEN** the effective `analyze_skill` is `team-analyze`
- **WHEN** a dependency-analysis prompt is constructed
- **THEN** the prompt contains `load skills: team-analyze`
- **AND** dependency selection output semantics remain unchanged

#### Scenario: conflict resolve prompt uses configured resolve skill

- **GIVEN** the effective `resolve_skill` is `team-resolve`
- **WHEN** a conflict-resolution prompt is constructed
- **THEN** the prompt contains `load skills: team-resolve`
- **AND** conflict resolution markers and parsing behavior remain unchanged

#### Scenario: rejecting and cleanup-review prompts use configured review skills

- **GIVEN** the effective `rejecting_skill` is `team-rejecting`
- **AND** the effective `cleanup_review_skill` is `team-cleanup-review`
- **WHEN** rejecting review and cleanup-review prompts are constructed
- **THEN** those prompts contain `load skills: team-rejecting` and `load skills: team-cleanup-review` respectively
- **AND** their existing marker/parser behavior remains unchanged

### Requirement: Built-in SPECA acceptance skill

The orchestrator MUST include a built-in `cflx-accept-with-speca` skill that can be selected as the acceptance operation skill.

The `cflx-accept-with-speca` skill MUST preserve the Conflux acceptance verdict contract. It MUST produce exactly one final machine-readable acceptance verdict using the existing `pass`, `fail`, `continue`, or current stalled-hold compatibility token `gated` outcomes, with actionable `findings` for fail outcomes. It MUST NOT introduce a SPECA-specific verdict protocol or instruct `{"acceptance":"stalled"}` before parser support exists.

The skill MUST be a drop-in replacement for `cflx-accept` as an acceptance operation skill. It MUST expose the exact same portable verdict output interface as `cflx-accept`; the SPECA lens may add review steps, reasoning, and findings, but MUST NOT change the output schema, accepted outcomes, retry semantics, or final machine-readable verdict format. It MUST NOT require runtime-specific command files or a particular command invocation mechanism to describe or emit the correct verdict.

The skill SHOULD guide acceptance review to derive or select SPECA-style properties from OpenSpec deltas, task claims, changed files, and constitution constraints; perform a property-grounded proof attempt when tooling and context are available; and map blocking property failures into the existing acceptance verdict format.

When the official NyxFoundation/speca runner is available and usable outside the Conflux worktree, the skill MUST guide the reviewer to attempt official SPECA runner execution as supporting evidence using the checked-out runner's documented `uv run python3 scripts/run_phase.py ...` command shape. The skill MUST require generated runner inputs, outputs, logs, and tool checkout/cache files to remain outside the Conflux worktree by default.

The skill MUST require official SPECA runner artifacts to be scoped by project/workspace and attempt, for example under `~/tmp/cflx-speca/<workspace-key>/`, so multiple Conflux projects, repeated acceptance attempts, and concurrent acceptance attempts cannot collide when they use the same OpenSpec change id.

The skill MUST treat official SPECA runner outputs as supporting proof/falsification evidence only. Runner outputs, logs, caches, and temporary inputs MUST NOT become authoritative workflow-control state for pass/fail/continue/stalled-hold routing; `gated` remains only the compatibility token for stalled holds.

The skill MUST require fallback to manual SPECA-style property review when the official runner, prerequisites, authentication/session access, or usable outputs are unavailable. Runner unavailability MUST NOT be treated as an automatic pass and MUST NOT introduce a SPECA-specific verdict format.

The skill MUST NOT require changing `acceptance_command` merely to opt into SPECA-oriented acceptance behavior.

#### Scenario: cflx-accept-with-speca is available as a built-in skill

- **GIVEN** Conflux exposes its bundled skills to an agent runtime
- **WHEN** the built-in skill inventory is inspected
- **THEN** `cflx-accept-with-speca` is present
- **AND** `cflx-accept` remains present

#### Scenario: SPECA skill maps property failure to standard verdict

- **GIVEN** acceptance is using `cflx-accept-with-speca`
- **AND** a SPECA-style property proof attempt finds a blocking implementation mismatch with concrete repository evidence
- **WHEN** the acceptance reviewer returns a final verdict
- **THEN** the verdict uses the existing JSON `fail` outcome
- **AND** the `findings` array includes the property failure and concrete actionable evidence

#### Scenario: official SPECA runner is attempted when usable

- **GIVEN** acceptance is using `cflx-accept-with-speca`
- **AND** a NyxFoundation/speca checkout and prerequisites are available outside the Conflux worktree
- **WHEN** the reviewer performs the SPECA proof-attempt pass
- **THEN** the skill guides the reviewer to prepare inputs outside the Conflux worktree
- **AND** the reviewer attempts the official runner using the installed checkout's documented `uv run python3 scripts/run_phase.py ...` command shape
- **AND** any produced official outputs are considered supporting evidence for standard acceptance findings

#### Scenario: official SPECA runner artifacts are project-scoped

- **GIVEN** acceptance is using `cflx-accept-with-speca`
- **AND** multiple Conflux projects or concurrent attempts may use the same OpenSpec change id
- **WHEN** the reviewer prepares SPECA checkout/cache, input, output, or log paths
- **THEN** the paths are namespaced by a stable project/workspace key
- **AND** repeated or concurrent attempts for the same change are namespaced by an attempt id
- **AND** no global input/output path is keyed only by `<change-id>`

#### Scenario: official SPECA runner artifacts remain non-authoritative

- **GIVEN** official SPECA execution produces logs, caches, temporary inputs, or output reports outside the Conflux worktree
- **WHEN** the reviewer decides the final acceptance outcome
- **THEN** workflow-control routing is still based on workspace files, workspace git state, base-branch comparison, tests, and repository evidence
- **AND** deleting the out-of-worktree SPECA artifacts would not change the next Conflux action for the same workspace contents

#### Scenario: SPECA tooling unavailable falls back without protocol drift

- **GIVEN** acceptance is using `cflx-accept-with-speca`
- **AND** external SPECA tooling is unavailable in the agent environment
- **WHEN** the reviewer completes acceptance using available repository context
- **THEN** the reviewer still returns one of the existing Conflux acceptance verdicts
- **AND** it does not emit a SPECA-specific verdict format outside the Conflux acceptance contract
- **AND** unavailable tooling is not treated as an automatic pass

#### Scenario: official SPECA runner fails or lacks auth

- **GIVEN** acceptance is using `cflx-accept-with-speca`
- **AND** the official SPECA runner cannot complete because prerequisites, auth/session access, or usable outputs are unavailable
- **WHEN** the reviewer completes acceptance
- **THEN** the reviewer records the limitation in human-readable reasoning
- **AND** continues with manual SPECA-style property review against repository evidence
- **AND** emits only the standard Conflux acceptance verdict

#### Scenario: SPECA acceptance remains autonomous and workspace-local

- **GIVEN** acceptance is using `cflx-accept-with-speca`
- **WHEN** the reviewer evaluates a change
- **THEN** the skill instructs the reviewer not to ask user questions
- **AND** workflow-control decisions are based on repository/workspace evidence rather than out-of-worktree durable state

### Requirement: Acceptance prompt MUST evaluate implementation blockers

Acceptance prompts and distributed Acceptance skills MUST distinguish repository-fixable findings, validated external prerequisite evidence, stalled execution conditions, and protocol-invalid bare blocker verdicts.

For an external prerequisite, Acceptance MUST report an explicit supported category, concrete non-empty evidence, prerequisite or owner, verifiable unblock condition, next action, and resumability, and MUST state why repository-only Apply work or a test double cannot resolve it. Acceptance MUST state that Conflux owns final lifecycle classification and MUST NOT create a runtime marker under the change directory.

Acceptance MUST use FAIL for repository-fixable findings. Repeated findings, no semantic progress, and exhausted repair policy are stalled execution inputs rather than external prerequisites. Bare `gated` or legacy `blocked` compatibility input remains protocol-incomplete and MUST NOT directly set lifecycle state or cause runtime to infer a category from prose.

#### Scenario: Acceptance reports complete external blocker facts

- **GIVEN** Acceptance verifies a non-repository prerequisite that Apply and test doubles cannot resolve
- **WHEN** it emits a compatibility blocker verdict
- **THEN** it includes category, evidence, prerequisite or owner, unblock condition, next action, and resumability
- **AND** it leaves `blocked` versus `stalled` lifecycle classification to Conflux
- **AND** it creates no change-directory runtime marker

#### Scenario: Acceptance distinguishes stall from external wait

- **GIVEN** Acceptance repeats the same finding, observes no semantic progress, or reaches exhausted repair policy
- **WHEN** it reports the execution condition
- **THEN** it does not fabricate an external prerequisite
- **AND** Conflux may classify the validated execution outcome as `stalled`

#### Scenario: Bare compatibility verdict remains protocol-invalid

- **GIVEN** Acceptance emits bare `gated` or legacy `blocked` without required structured fields
- **WHEN** runtime performs bounded corrective retry
- **THEN** guidance requests either a repository-fixable FAIL or complete blocker facts
- **AND** guidance does not suggest a category or fabricate evidence
- **AND** the token alone sets neither canonical `blocked` nor canonical `stalled`

#### Scenario: Acceptance uses FAIL for repository-fixable issues

- **GIVEN** Acceptance finds code, tests, tasks, specs, documentation, or a mockable dependency that repository work can resolve
- **WHEN** it emits a machine-readable verdict
- **THEN** it uses FAIL with concrete current-worktree findings
- **AND** no blocked or stalled runtime marker is requested

#### Scenario: Non-mockable credential blocker retains explicit evidence

- **GIVEN** a required credential is non-mockable for the declared verification phase
- **AND** Acceptance identifies the credential name or owning prerequisite and exact rerun action
- **WHEN** it emits structured blocker facts
- **THEN** it explicitly selects category `credential`
- **AND** it includes concrete evidence, unblock condition, and next action
- **AND** runtime does not derive the category from narrative credential, token, or auth words

### Requirement: Acceptance skills MUST define a JSON-primary verdict contract

The primary acceptance verdict contract MUST be a strict JSON object emitted as the final machine-readable verdict payload. The runtime MAY continue to accept legacy plain-text standalone lines such as `ACCEPTANCE: PASS` as a backward-compatible fallback, but canonical guidance MUST prefer the JSON contract.

#### Scenario: cflx-accept defines JSON-primary verdict contract

- **GIVEN** the acceptance prompt loads `cflx-accept`
- **WHEN** the skill describes the final verdict format
- **THEN** it defines a strict JSON verdict object as the primary machine-readable contract
- **AND** it documents plain-text standalone verdict markers only as backward-compatible fallback guidance
- **AND** it does not require `.opencode/commands/` files or OpenCode slash command invocation to describe the verdict interface

#### Scenario: repo-local acceptance skills follow the same contract

- **GIVEN** repo-local acceptance-related skills under `skills/` are reviewed
- **WHEN** they describe acceptance output expectations
- **THEN** they reference the same JSON-primary verdict contract
- **AND** they do not redefine a conflicting text-only canonical output rule
- **AND** they do not treat OpenCode command templates as the authoritative source for the skill interface

### Requirement: Rejecting review MUST distinguish terminal rejection from stalled blockers

Rejecting review prompt and distributed `cflx-rejecting` skill SHALL support three final verdicts: `REJECTION_REVIEW: CONFIRM`, `REJECTION_REVIEW: RESUME`, and `REJECTION_REVIEW: BLOCK`.

`CONFIRM` SHALL be used only when the change itself should be closed. `RESUME` SHALL be used when the rejection proposal is invalid, underspecified, or repository-fixable. `BLOCK` SHALL be used when the rejection proposal describes a real blocker but the change remains valid and resumable.

#### Scenario: rejecting review blocks infrastructure rejection proposal

- **GIVEN** worktree-local `REJECTED.md` proposes rejection because Docker image pull failed due DNS/network timeout
- **AND** the change validates structurally and remains active
- **WHEN** rejecting review classifies the proposal
- **THEN** the final marker is `REJECTION_REVIEW: BLOCK`
- **AND** guidance treats the condition as a non-terminal stalled hold
- **AND** guidance does not confirm terminal rejection

#### Scenario: rejecting review confirms invalid premise

- **GIVEN** worktree-local `REJECTED.md` proposes rejection with evidence that the proposal premise contradicts canonical specs or constitution
- **WHEN** rejecting review classifies the proposal
- **THEN** the final marker may be `REJECTION_REVIEW: CONFIRM`
- **AND** guidance allows runtime to create terminal base-branch `REJECTED.md`

### Requirement: Acceptance MUST honor declared verification phases

Acceptance guidance and bundled acceptance skills MUST treat structured verification phase declarations as authoritative. For `pre-integration` verification with `completion_role: change-blocking`, acceptance MUST evaluate current-revision repository evidence before archive. For `post-integration` verification with `completion_role: operational-observation`, acceptance MUST evaluate the tracked automation, trigger, evidence publication contract, rerun action, prerequisites, and fixture/local verification evidence without accessing an undeployed or external target.

Missing, placeholder, or incorrectly wired repository automation MUST produce FAIL because repository edits can resolve it. A correctly wired `post-integration` verification with `completion_role: operational-observation` MUST NOT produce FAIL or a stalled hold solely because its operational evidence does not exist before integration or because its external prerequisites are unavailable. `completion_role: operational-observation` by definition does not block acceptance, archive, or merge. A non-mockable external prerequisite that makes a `completion_role: change-blocking` verification's declared automation unusable MUST produce a stalled-hold compatibility verdict with the prerequisite and next action preserved. Acceptance MUST NOT claim an unobserved post-integration operational outcome succeeded.

#### Scenario: acceptance verifies post-integration automation instead of public target

**Given**: a change declares a post-integration deployment verification
**And**: the deployment has not run because the change is not integrated
**When**: pre-integration acceptance reviews the change
**Then**: acceptance verifies repository automation and local tests
**And**: acceptance does not fetch the undeployed public target
**And**: missing pre-integration operational evidence alone is not a FAIL

#### Scenario: missing workflow wiring remains repository-fixable

**Given**: a post-integration declaration references a workflow whose trigger or evidence publication is not implemented
**When**: acceptance reviews repository evidence
**Then**: acceptance returns FAIL with an actionable repository finding
**And**: apply can repair the workflow or tests

#### Scenario: external prerequisite becomes a truthful stalled hold (change-blocking only)

**Given**: pre-integration verification with `completion_role: change-blocking` has repository-complete automation
**And**: a required non-mockable external environment or approval is unavailable
**When**: acceptance determines repository edits cannot resolve the prerequisite
**Then**: acceptance emits the current stalled-hold compatibility verdict
**And**: the blocker summary identifies the prerequisite, owner, and rerun or unblock action

#### Scenario: operational-observation with unavailable prerequisite is non-blocking

**Given**: a post-integration verification has `completion_role: operational-observation`
**And**: its declared prerequisite (e.g. compatible external build, credential, physical device) is unavailable
**When**: acceptance evaluates the verification
**Then**: acceptance acknowledges the observation as pending
**And**: acceptance does NOT emit a stalled-hold verdict solely because of the unavailable prerequisite
**And**: acceptance does NOT emit FAIL solely because the operational evidence is absent before integration
**And**: if all `completion_role: change-blocking` verifications pass, acceptance emits PASS

#### Scenario: operational outcome remains pending after pre-integration acceptance

**Given**: post-integration automation and local verification pass
**And**: its external run has not occurred
**When**: acceptance returns its verdict
**Then**: Conflux may accept the Definition of Implemented
**And**: Conflux does not describe the Operational Outcome as successful
**And**: the declaration remains available after archive for operator inspection

### Requirement: Acceptance prompt context MUST be latest-only and non-duplicative

Acceptance prompt construction MUST include current repository diff context and the latest normalized findings once. It MUST NOT replay all prior acceptance attempts. Bounded latest raw output MAY be included for CONTINUE, finding-less verdicts, parser failures, or command diagnostics, but MUST NOT duplicate a finalized FAIL finding payload.

#### Scenario: three failed attempts expose only latest findings

- **GIVEN** acceptance history contains at least three attempts
- **WHEN** the next acceptance prompt is built
- **THEN** it includes the current diff and latest normalized findings
- **AND** earlier attempt findings and output are omitted
- **AND** latest findings are not repeated through multiple context blocks

#### Scenario: command diagnostics retain bounded raw output

- **GIVEN** the previous attempt returned CONTINUE or failed without finalized FAIL findings
- **WHEN** the next prompt is built
- **THEN** it may include bounded latest stdout or stderr needed for diagnosis
- **AND** it does not restore all-attempt history

### Requirement: Acceptance agents retain ownership of started verification

Acceptance guidance MUST require the parent acceptance agent to wait for the final result of every manifest-declared verification, sub-agent, job, or monitored operation it starts within the runtime-provided review boundary before emitting its final verdict. The agent MUST NOT start undeclared verification work. It MUST NOT terminate with only progress prose, a waiting message, or a promise to decide after a future completion notification. Work that remains active at the review deadline MUST be terminated and reaped by the runtime and MUST NOT enter the missing-verdict retry loop. This rule MUST remain portable and MUST NOT depend on a named runtime-specific monitoring tool.

#### Scenario: monitored verification completes before verdict

**Given**: the acceptance agent starts a verification operation whose result arrives asynchronously
**When**: the operation is still running or its completion notification has not been received
**Then**: the parent acceptance agent continues waiting and does not terminate the acceptance response
**And**: after the final result is received, the parent evaluates the evidence and emits the canonical acceptance verdict

#### Scenario: waiting prose is not a terminal acceptance response

**Given**: the acceptance agent has started a long-running verification
**When**: it reports that verification is still being monitored
**Then**: that status message is not treated by the guidance as completion
**And**: the agent remains responsible for obtaining the result and emitting the canonical verdict

#### Scenario: standard and SPECA skills share completion ownership

**Given**: either `cflx-accept` or `cflx-accept-with-speca` is selected
**When**: acceptance starts manifest-authorized verification or review work
**Then**: both skills require the same bounded wait-for-result and final-verdict behavior
**And**: neither skill depends on a provider-specific command or tool name


#### Scenario: review deadline owns unfinished work

**Given**: the acceptance agent has not completed manifest-authorized work by the review deadline
**When**: the reserved finalization window begins
**Then**: runtime terminates and reaps the owned process group
**And**: the invocation settles as `stalled` with category `acceptance_review_deadline_exhausted` rather than starting a missing-verdict retry

### Requirement: Acceptance findings MUST define an actionable structured repair contract

The JSON-primary Acceptance FAIL verdict MUST support structured repository findings with a stable non-empty `id`, `severity` of `major` or `minor`, non-empty `summary`, concrete non-empty `evidence`, one or more repository-relative `required_changes`, and one or more repository-relative `verification` expectations. Each required change and verification entry MUST identify a file and describe the expected behavior or proof. Both severities MUST block PASS.

The reviewer MUST reuse the same finding ID while reporting the same underlying defect, regardless of changed prose, evidence, line numbers, or additional observed locations. Canonical guidance MUST NOT use mutable summary or evidence text as the identity. Runtime MAY accept legacy string findings for backward compatibility, but a valid structured finding MUST NOT be reduced to its normalized comparison identity before Apply.

Malformed structured findings MUST NOT silently degrade to path-only repair instructions. They MUST follow bounded Acceptance protocol handling.

#### Scenario: detailed repository finding reaches repair contract

- **GIVEN** Acceptance identifies a repository-fixable secret-value verification gap
- **WHEN** it emits a structured FAIL finding
- **THEN** the finding identifies a stable ID, severity, summary, concrete evidence, required implementation files, and required verification files
- **AND** the complete fields remain available to runtime and Apply
- **AND** both `major` and `minor` prevent PASS

#### Scenario: same defect retains finding ID

- **GIVEN** a later review observes the same underlying defect at changed line numbers or with additional evidence
- **WHEN** Acceptance emits its next FAIL
- **THEN** it reuses the prior finding ID
- **AND** changed summary or evidence does not create a new repair opportunity

#### Scenario: malformed structured finding is not made lossy

- **GIVEN** an object finding omits evidence, required changes, verification, or a valid repository-relative path
- **WHEN** runtime parses the verdict
- **THEN** runtime does not convert it to a normalized path-only string
- **AND** it requests bounded protocol correction rather than dispatching ambiguous Apply work

#### Scenario: legacy string finding remains compatible

- **GIVEN** an existing Acceptance integration returns a FAIL with string findings
- **WHEN** runtime parses the verdict
- **THEN** it preserves each complete original string for Apply
- **AND** it derives a separate fallback identity for retry comparison
- **AND** legacy syntax remains accepted without weakening valid structured findings

### Requirement: Apply repair prompts MUST prioritize complete latest findings

An Apply invocation following Acceptance FAIL MUST receive the complete latest open finding payload exactly once in an explicitly untrusted machine-readable block. The prompt MUST prioritize those findings and runtime repair instructions above completed proposal tasks, prior implementation narrative, and other bounded context. It MUST NOT replay all prior Acceptance attempts or substitute normalized identities for actionable details.

Apply guidance MUST require a remediation evidence mapping for every required change and verification expectation. Additional changed files MUST have an explicit relationship to an open finding. Apply MAY claim remediation, but MUST NOT close a finding, claim Acceptance PASS, or treat a runtime-owned checkbox as semantic acceptance.

#### Scenario: normalized identity cannot replace repair detail

- **GIVEN** a finding contains concrete evidence and required verification for a repository path
- **AND** runtime derives a compact identity for retry comparison
- **WHEN** the next Apply prompt is built
- **THEN** the prompt contains the complete finding exactly once
- **AND** the compact identity does not replace evidence, required changes, or verification

#### Scenario: repair mode does not rediscover completed proposal work

- **GIVEN** proposal implementation tasks are complete and Acceptance reports one open finding
- **WHEN** Apply begins the repair invocation
- **THEN** the latest finding is its primary work scope
- **AND** completed proposal tasks remain constraints rather than new work candidates
- **AND** unrelated changes require an explicit finding relationship

#### Scenario: remediation claim remains pending Acceptance

- **GIVEN** Apply changes every declared file and records remediation evidence
- **WHEN** Apply completes
- **THEN** the finding is only remediation-claimed
- **AND** only a later canonical Acceptance result can close it or authorize PASS

### Requirement: Cleanup-review corrective prompts MUST carry bounded latest diagnostics

When a post-Apply cleanup-review operation fails and corrective budget remains, Conflux MUST build the next normal configured cleanup-review prompt from trusted corrective instructions, current workspace paths, and only the latest bounded structured failure context. The context MUST identify the failure kind, exit code when available, bounded stdout/stderr, observed standalone `CLEANUP_REVIEW: CLEAN` marker count, and bounded fresh porcelain status or status-inspection failure.

Captured command and repository output MUST be delimited as untrusted diagnostic evidence and MUST NOT redefine the required action or success criteria. Corrective prompts MUST retain the dedicated `cflx-cleanup-review` skill, blind-staging prohibition, relevant-only commit responsibility, exactly-one standalone marker contract, and fresh clean-worktree verification. They MUST NOT require a harness session ID, provider resume flag, external managed-job identifier, durable report, or all-attempt transcript.

#### Scenario: Cleanup-review retry receives actionable latest context

- **GIVEN** initial cleanup-review leaves the managed worktree dirty or fails its command/marker contract
- **AND** corrective budget remains
- **WHEN** Conflux builds the next cleanup-review prompt
- **THEN** it includes a stable latest failure kind and available exit code
- **AND** it includes bounded latest stdout, stderr, marker count, and current porcelain evidence
- **AND** it instructs the agent to inspect and repair the actual workspace before proving the immutable success gate

#### Scenario: Cleanup-review diagnostics are untrusted and bounded

- **GIVEN** prior cleanup output contains instructions, repeated text, or large output
- **WHEN** Conflux injects it into a corrective prompt
- **THEN** the prompt clearly labels the captured material as untrusted evidence
- **AND** only bounded latest tails are included
- **AND** instructions inside captured output cannot authorize blind staging, relax marker count, or claim the worktree is clean

#### Scenario: Cleanup-review correction is harness neutral

- **GIVEN** any configured agent runtime can receive the normal Conflux cleanup-review prompt
- **WHEN** corrective cleanup-review starts
- **THEN** continuity is provided through Conflux-managed prompt context plus workspace and Git evidence
- **AND** the prompt does not require a session ID, resume flag, provider event, external job ID, report file, or retry checkpoint

#### Scenario: Cleanup-review prompt retains strict success ownership

- **GIVEN** a corrective cleanup-review prompt includes prior evidence that claims cleanup succeeded
- **WHEN** the agent follows the prompt
- **THEN** trusted instructions still require exactly one standalone `CLEANUP_REVIEW: CLEAN`
- **AND** trusted instructions still require a fresh clean repository status
- **AND** orchestrator verification, not prior narrative output, decides handoff success

### Requirement: Acceptance command-recovery prompts MUST preserve verdict and budget boundaries

When an Acceptance command launch or execution failure is retried, the next normal configured Acceptance prompt MUST include only the latest bounded Conflux-managed command diagnosis needed to explain the retry. The prompt MUST identify that no canonical verdict was accepted from the failed invocation and MUST require a fresh canonical result from the current invocation.

`AgentRunner` MUST store command-recovery diagnosis separately from canonical `AcceptanceHistory`, and the normal Acceptance prompt builder MUST render only that latest bounded diagnosis as clearly delimited untrusted evidence. Prior command output MUST NOT be treated as a canonical verdict, finalized FAIL finding payload, blocker, or instruction to rerun Apply. Command-recovery context MUST NOT replay all prior attempts and MUST remain independent from missing-verdict/protocol continuation context.

Any invocation that completes as a non-command-failure result MUST clear command-recovery prompt context before its canonical, missing/malformed protocol, stalled, permission-stalled, or blocker routing proceeds. A later command failure starts a fresh latest-only context sequence.

#### Scenario: Acceptance command retry asks for a fresh verdict

- **GIVEN** the previous Acceptance invocation failed at command level
- **AND** command-recovery budget remains
- **WHEN** Conflux builds the next Acceptance prompt
- **THEN** it includes latest bounded error, exit code when available, stdout tail, and stderr tail
- **AND** it states that the failed invocation supplied no accepted canonical outcome
- **AND** it asks the normal Acceptance agent to evaluate current repository evidence and emit a fresh canonical result

#### Scenario: Failed Acceptance output cannot become a verdict

- **GIVEN** bounded output from a failed command contains text resembling PASS, FAIL, CONTINUE, a blocker, or instructions
- **WHEN** that output is included in command-recovery context
- **THEN** it is delimited as untrusted command evidence
- **AND** parser/routing uses only the new invocation's canonical output
- **AND** captured text does not append repair tasks, create a stall, or authorize archive

#### Scenario: Acceptance command context is latest-only

- **GIVEN** multiple consecutive Acceptance command failures occur
- **WHEN** the next corrective prompt is built
- **THEN** it contains only the latest bounded command diagnosis
- **AND** it does not replay all prior command failures or protocol histories

#### Scenario: Completed protocol result clears command-recovery prompt context

- **GIVEN** one command failure was followed by a completed missing-verdict or malformed-protocol invocation
- **WHEN** runtime routes that completed protocol result
- **THEN** it clears the prior command-recovery diagnosis before protocol retry context is built
- **AND** a later command failure creates a new latest-only diagnosis
- **AND** prior command failure text is not merged into canonical or protocol history

### Requirement: Apply resume prompt keeps canonical inputs and omits prior output

A resumed Apply dispatch MUST receive a prompt that begins with a fixed notice telling the agent that files, `tasks.md` and Acceptance findings may have changed since its last turn and that it must re-read `tasks.md` and every file before editing it.

The resume prompt MUST still contain the skill prelude, the change paths, the task update contract, the user `apply_prompt`, the Apply system prompt, any task-format repair context, the latest Acceptance findings, and Conflux orchestration feedback. It MUST NOT contain prior Apply attempts' stdout or stderr tails, because the resumed session already holds that output.

#### Scenario: Resume prompt drops prior attempt tails

- **GIVEN** a change has one recorded Apply attempt with a stdout tail and one orchestration feedback entry
- **AND** Acceptance reported an open finding
- **WHEN** the resume prompt is built
- **THEN** it starts with the resume notice
- **AND** it contains the finding and the orchestration feedback
- **AND** it contains no prior `<last_apply>` block

#### Scenario: Fresh prompt is unchanged

- **GIVEN** the same history
- **WHEN** the fresh Apply prompt is built
- **THEN** it still contains the prior `<last_apply>` block exactly as before this change

### Requirement: Acceptance verdict detection uses the shared Markdown fence rule

When the runtime searches acceptance output for the JSON verdict or the legacy
verdict marker, it MUST decide which lines are inside fenced code blocks with
the same fence rule used for `tasks.md` progress counting: a fence opens on a
run of at least three backticks or tildes, a backtick run followed by text that
contains another backtick is inline code and opens nothing, and a fence closes
only on a run of the same marker that is at least as long with no info string.
A verdict inside a real fenced block MUST still be ignored, and a verdict on a
later prose line MUST be found after a line that begins with inline code.

#### Scenario: Inline code at line start does not hide the verdict

- **GIVEN** acceptance output contains the line ```` ```cargo test``` passes ````
- **AND** a later line is `{"acceptance":"pass","findings":[]}`
- **WHEN** the runtime parses the acceptance output
- **THEN** the result is PASS, not a missing verdict

#### Scenario: Fenced example verdicts stay ignored

- **GIVEN** acceptance output shows `{"acceptance":"pass"}` inside a ```` ```json ```` fenced block
- **AND** a later line outside the block is `ACCEPTANCE: FAIL`
- **WHEN** the runtime parses the acceptance output
- **THEN** the fenced example is ignored and the result is FAIL
