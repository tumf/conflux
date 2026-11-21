## ADDED Requirements

### Requirement: The client keeps an external receipt of every acquired command handle

When an owner answers a command POST with a command record, `cflx client` and `cflx client mcp` SHALL write one handle receipt for that record immediately after the record is decoded and before settlement is polled, the record's state is interpreted, a stale revision is recomputed, a later target is submitted, or any result is emitted. The lifecycle, target-lifecycle, mark and unmark, and refresh-apply callers SHALL all publish through the same single hook, with and without `--command-evidence`.

A receipt SHALL be written only for a record answered to a POST. A record obtained by GET, a refusal before admission, a lost or unusable POST answer, and every read-only operation SHALL NOT produce a receipt or create the receipt directory.

#### Scenario: A client killed during settlement leaves the handle

- **GIVEN** a production router on a private Unix socket whose command stays `running`, behind a relay that parks the first `GET /api/v2/commands/{id}`
- **WHEN** `cflx client stop --json`, or a `cflx_control` tool call on `cflx client mcp`, is started and the relay reports that the read arrived
- **THEN** exactly one complete receipt already exists naming that command ID and the owner's incarnation
- **AND** after the process is killed it has written no result, the owner received exactly one POST, and the receipt is unchanged
- **AND** `cflx client command-result` with the receipt's `command_id` and `expected_instance_id`, which here equals `issued_by`, reports `found` using only `GET /api/v2/instance` and `GET /api/v2/commands/{id}`

#### Scenario: Exits that drop the ID leave it in receipts

- **GIVEN** a scripted owner that admits each of three attempts and settles each as a stale-revision failure
- **WHEN** a lifecycle, target-lifecycle, mark, unmark, or refresh-apply caller runs to exhaustion
- **THEN** the default result is the same as without receipts and does not name every admitted ID
- **AND** one receipt exists for each admitted ID

#### Scenario: A readback replacement is never kept

- **GIVEN** a POST record for command A and a later GET that answers with a record for another command
- **WHEN** the caller finishes
- **THEN** exactly one receipt exists and it names A

#### Scenario: No answer, no receipt

- **GIVEN** a relay that forwards the command POST to the owner and withholds the answer
- **WHEN** the client is killed
- **THEN** no receipt and no receipt directory exist, although the owner admitted one command

### Requirement: A receipt holds only a validated handle in a fixed schema

A receipt SHALL be a single-line JSON file of exactly 517 bytes named `receipt-v1-<receipt_id>.json`, with the keys `schema` (`cflx.client.command-receipt`), `version` (`1`), `receipt_id`, `command_id`, `expected_instance_id`, `issued_by`, `scope` (`handle_received_only`), `not_authoritative` (`true`), and a fixed `note`, in that order. `command_id` SHALL be the ID of the POST record, `expected_instance_id` the incarnation observed before submission, and `issued_by` the incarnation named in the POST record.

A receipt SHALL NOT contain a change name, command type, revision, idempotency or correlation key, bearer token, token variable name, socket or project path, owner-supplied text, result, or timestamp.

A receipt SHALL be written only when `command_id`, `expected_instance_id`, and `issued_by` are each exactly 32 lowercase ASCII hexadecimal digits. Otherwise nothing SHALL be written anywhere, the raw value SHALL NOT be retained, no warning SHALL be printed, and the command SHALL proceed unchanged. This silent skip is a narrow compatibility rule that keeps previously pinned stderr output unchanged for identities the existing query cannot accept; it SHALL NOT be read as recovery for identifiers of any other form or as a statement about every owner implementation. The documentation SHALL state that a missing receipt can result from such an identity, from no usable POST answer, from an interrupted publication, or from an I/O failure, and never shows that nothing was submitted.

#### Scenario: A malformed identity is written nowhere

- **GIVEN** a POST record whose command ID is empty, upper-case, too long, a relative path, or secret-looking text, or whose incarnation is not owner-shaped
- **WHEN** the caller finishes
- **THEN** its output and requests equal a run that publishes nothing
- **AND** no file or directory was created and stderr gained no line

#### Scenario: Secrets stay out

- **GIVEN** an authenticated submission of a mark for a named change that settles as a typed failure
- **WHEN** the receipt is read
- **THEN** it contains neither the token, the token variable name, the change name, the command type, the failure code or detail, a key, a time, nor any path

### Requirement: Receipts are written only outside repositories, privately, and never through a symbolic link

The receipt directory SHALL be `CFLX_CLIENT_RECEIPT_DIR` when set, else `$XDG_STATE_HOME/cflx/client-command-receipts` when `XDG_STATE_HOME` is set and not empty, else `$HOME/.local/state/cflx/client-command-receipts`. A value that is set but relative or otherwise unusable SHALL NOT be replaced by another location. No command-line or MCP argument SHALL select the directory, and nothing SHALL be created relative to the working directory.

The client SHALL refuse to write a receipt, before creating anything, when the path has a `.` or `..` component; when any component is a symbolic link; when any existing directory on the path is a Git working tree, is Git metadata, or is the connection's repository root, one of its Git directories, or one of its registered linked worktrees; when a directory above the receipt directory is owned by another non-root user, or is writable by its group or by others without the sticky bit; or when the receipt directory is not owned by the user or has any group or other permission bit.

The ownership and mode rules SHALL be applied identically to every directory on the path, whether it already existed, was created by this publication, or appeared between the client finding the name missing and creating it. A directory SHALL NOT be accepted on the ground that the client attempted to create it, and nothing SHALL be created in or below a directory that does not qualify.

Directories the client creates SHALL have mode `0700` and receipt files mode `0600`. The client SHALL NOT change the mode or owner of any directory.

#### Scenario: A destination inside a repository is refused unwritten

- **GIVEN** a repository with an ignored directory, a linked worktree, and a second repository beside it
- **WHEN** the receipt directory is configured inside the working tree, inside the ignored directory, inside `.git`, inside the linked worktree, or inside the second repository
- **THEN** the command's result is unchanged, exactly one POST was sent, and stderr is the fixed warning with `cause=inside_repository`
- **AND** a recursive snapshot of every tree, including ignored, untracked, and Git-internal files, is byte-identical

#### Scenario: A symbolic link is not followed

- **GIVEN** a symbolic link to an otherwise acceptable private directory
- **WHEN** the receipt directory is that link, or a path through it
- **THEN** nothing is written and the warning names `cause=symlink_component`

#### Scenario: An unusable configured value does not fall back

- **GIVEN** `CFLX_CLIENT_RECEIPT_DIR=relative/receipts`, or a relative `XDG_STATE_HOME`, with a usable `HOME`
- **WHEN** a command is submitted
- **THEN** no receipt is written under the working directory or under `HOME`

#### Scenario: A group-writable ancestor is refused with nothing written below it

- **GIVEN** a directory with mode `0770`, `0775`, or `0777` and no sticky bit, containing a private directory of the user
- **WHEN** the receipt directory is configured directly below it, several levels below it, or below that private directory
- **THEN** the command's result is unchanged, exactly one POST was sent, stderr is the fixed warning with `cause=unsafe_mode`, nothing was created below the directory, and its mode is unchanged
- **AND** the same tree with the sticky bit set accepts a private receipt directory

#### Scenario: A component that appears while it is being created is checked like any other

- **GIVEN** a path whose next component is missing, and a directory with group or other permission bits, a symbolic link, or a regular file that appears under that name after the client found it missing and before the client creates it
- **WHEN** the publication continues
- **THEN** it is refused with `cause=unsafe_mode`, `cause=symlink_component`, or `cause=not_directory` respectively, and nothing is created in or below what appeared
- **AND** a private directory of the user that appears in the same window is used after the same checks

### Requirement: Publication never replaces, never shares, and claims durability only after every sync

A receipt SHALL be written to a create-new pending file, synced, given its final name by an operation that fails if the name exists, and followed by a sync of the directory. A pending file SHALL NOT have a name a reader would take for a receipt. Each receipt SHALL be its own file; the client SHALL NOT append to a shared file, retry an I/O step, run a background writer, or delete any file other than the pending file it created in the same publication.

On every publication, before the pending file is created, the client SHALL sync every directory that holds the entry of the next path component, from `/` to the parent of the receipt directory. Each such directory SHALL be synced through its own checked descriptor, after the component it holds has been opened and checked and before the walk continues below that component. This SHALL NOT depend on whether a component was missing, was created by this publication, or already existed: the client SHALL NOT treat the existence of a component as evidence that its entry was synced, and SHALL NOT keep any marker, cache, or other record of an earlier sync. The parent of a refused component SHALL NOT be synced on its behalf. A failure to create a component or to sync any of these directories SHALL stop the publication, before anything deeper is created, and be reported with `stage=create_directory`; the client SHALL then leave every directory in place, including those this publication created.

A receipt SHALL be treated as saved only after every such parent sync, the file sync, and the receipt-directory sync have returned without error. This claim covers a client process that is killed. Survival of power loss is explicitly outside this requirement and SHALL NOT be claimed.

#### Scenario: Every directory on the path is synced by every publication

- **GIVEN** a receipt directory four missing levels below an existing private directory
- **WHEN** a receipt is published
- **THEN** every directory from `/` to the parent of the receipt directory is synced once, in order, before the receipt is written
- **AND** a second publication, and a publication into a path that existed entirely beforehand, each sync every one of those directories again

#### Scenario: A second client does not rely on the first client's parent sync

- **GIVEN** two compiled clients configured with the same receipt path, whose last two levels are missing
- **AND** the first client has created the first of those levels and is held inside the sync of the directory that holds the new entry, before that sync is made
- **WHEN** the second client submits a command and exits successfully without a warning
- **THEN** the second client has itself synced that directory and every other directory from `/` to the receipt directory, while the first client is still held
- **AND** after the first client is released both have sent exactly one POST and two complete receipts exist

#### Scenario: A parent that cannot be synced stops the publication

- **GIVEN** the same path, with its levels missing or with all of them already present, and a failure of the sync of any one directory from `/` to the parent of the receipt directory
- **WHEN** a receipt is published
- **THEN** the publication reports `stage=create_directory`, no receipt exists, no level below the one whose parent failed to sync has been created, and every level that existed or was created before the failure remains, private and empty: nothing is removed
- **AND** the next publication syncs every directory on the path again and saves its receipt

#### Scenario: Concurrent clients do not collide

- **GIVEN** several clients publishing into one directory at the same time
- **WHEN** they finish
- **THEN** there is one complete receipt per POST record and no other file

#### Scenario: An existing name is left alone

- **GIVEN** a receipt already present under the name a publication would use
- **WHEN** the publication runs
- **THEN** the existing file is byte-identical, the publication reports a failure, and its pending file is gone

### Requirement: A receipt failure is a diagnostic and nothing else

When a receipt for a valid handle cannot be saved, the client SHALL write one fixed line to stderr, at most once per invocation, naming only a stage and a cause from closed vocabularies. The line SHALL be a single line of printable ASCII of at most 350 bytes, in which the stage and the cause are each a word of lowercase letters and underscores, for every stage and every cause. The line SHALL NOT contain a path, an ID, a token, or owner or operating-system text. The command's requests, retries, result, MCP result, and exit status SHALL be the same as when the receipt is saved, and nothing SHALL be resent.

When the failure happens after the receipt has its final name (`stage=unlink_pending` or `stage=sync_directory`), the line SHALL say that a complete receipt is visible and its durability is not confirmed, instead of saying that the command ID cannot be recovered. That difference in wording SHALL NOT change any request, retry, result, or exit status.

#### Scenario: Every stage and cause renders the documented line

- **GIVEN** every pair of a stage and a cause, and every operating-system error number the client classifies
- **WHEN** the warning is rendered
- **THEN** it equals the documented text for that pair, written out independently of the implementation, with no line break and within the length bound

#### Scenario: A real error return produces one line

- **GIVEN** the compiled client, and one system-library call on the receipt path that returns an I/O error: opening the directory, creating a directory, syncing the parent of a created directory, syncing a parent that already existed, creating the pending file, writing, syncing the file, linking, unlinking, or syncing the directory
- **WHEN** a command is submitted
- **THEN** stderr is exactly the one documented line with `cause=io_error` and the matching stage, exactly one POST was sent, and the result equals a run without the error

#### Scenario: Every failure stage leaves the result alone

- **GIVEN** a failure at directory resolution, parent sync, pending-file creation, write, file sync, publication, pending-file removal, or directory sync, or a real permission refusal
- **WHEN** a lifecycle, target-lifecycle, mark, or refresh-apply caller runs
- **THEN** its output, evidence projection, request trace, and POST count equal a run that publishes nothing, and exactly one warning was emitted

### Requirement: Nothing reads a receipt

The client SHALL NOT read, list, or consult receipts for any purpose, including resume, replay, retry, next action, success, acceptance, or archive decisions, and SHALL NOT look a receipt's command up automatically. Deleting any or all receipts, or leaving receipts from earlier invocations in place, SHALL NOT change the requests, result, or exit status of any later invocation.

#### Scenario: Deleting receipts changes nothing

- **GIVEN** an invocation that wrote receipts
- **WHEN** the same invocation is repeated with the receipts still present, with every receipt deleted, and with the whole directory deleted
- **THEN** each run sends the same requests and prints the same result, and earlier receipts are never modified

### Requirement: Test suites do not write receipts into the caller's state directory

Repository tests that spawn `cflx client` SHALL direct each child's receipts to a private directory owned by the test and removed after the child has exited, without changing any expected output of those tests. The client SHALL NOT have a mode or switch that disables receipts for tests. The documentation SHALL state that receipts are written automatically and how to run tests so that none reach a real state directory.

#### Scenario: A private home stays empty

- **GIVEN** a private, empty `HOME`, no `XDG_STATE_HOME`, and no `CFLX_CLIENT_RECEIPT_DIR`
- **WHEN** the client test suites run
- **THEN** no file is created under that `HOME`
