//! External command-handle receipts: a write-only record of acquired IDs.
//!
//! # What this is
//!
//! When the owner answers a command POST with a command record, the client
//! holds, for the first time, the one value a later read-only
//! `cflx client command-result` needs: the owner-issued command ID. Several
//! unchanged legacy results drop that ID again (stale exhaustion, a later
//! observation failure, a restart seen after admission), and a client killed
//! before its final output never prints anything at all.
//!
//! A receipt keeps that handle outside the process. It is one small immutable
//! file per POST record, written by [`ReceiptSink::publish`] immediately after
//! the record is decoded and before settlement is polled.
//!
//! # What this is not
//!
//! * **Not an input.** Nothing in this crate reads a receipt back. `publish`
//!   returns `()`, so no caller can branch on whether it worked, and there is
//!   no reader, lister, or collector here to call. Deleting every receipt
//!   changes no request, outcome, exit code, retry, or next action.
//! * **Not a result.** A receipt says an owner answered a command POST with
//!   this ID. It does not say the command succeeded, failed, is still running,
//!   or is still known to that owner.
//! * **Not a ledger.** Only the POST record's identity is stored: no change
//!   name, command type, revision, replay key, token, path, owner text, or
//!   timestamp. A record read back by GET never produces a receipt.
//! * **Not a workflow gate.** A receipt that could not be saved is a one-line
//!   warning on stderr and nothing else; the command continues exactly as
//!   before. A record whose command ID, expected incarnation, or issuing
//!   incarnation is not exactly 32 lowercase hexadecimal digits is skipped
//!   silently and nothing is written: the existing query accepts neither such
//!   a command ID nor such an expectation, and a warning would add a line to
//!   stderr output that is already pinned. That is a deliberate, narrow
//!   compatibility choice, not a proof about every owner: an owner that
//!   issued IDs in another form would get no receipts and no signal. A
//!   missing receipt therefore never means "nothing was submitted".
//!
//! # Where it may be written
//!
//! The directory is `CFLX_CLIENT_RECEIPT_DIR` when set, else
//! `$XDG_STATE_HOME/cflx/client-command-receipts`, else
//! `$HOME/.local/state/cflx/client-command-receipts`. A configured value that
//! is unusable is never replaced by another location.
//!
//! The path is walked from `/` one component at a time with
//! `openat(O_NOFOLLOW | O_DIRECTORY)`, so no component — final or
//! intermediate — may be a symbolic link, and every check below is made on the
//! descriptor that is then used, not on a path that could be swapped between
//! check and use. Each directory on the way is refused when it is a
//! Git working tree (it has a `.git` entry), is itself Git metadata (it has
//! `HEAD`, `objects`, and `refs`), or is the same inode as the connection's
//! repository root, its Git directories, or one of its registered linked
//! worktrees. Because every existing component is checked before the first
//! missing one is created, such a refusal happens before any write.
//!
//! Every directory above the receipt directory must be owned by root or by
//! the effective user, and must not be writable by its group or by others
//! unless it is sticky. The receipt directory itself must be owned by the
//! effective user with no group or other permission bits. A directory that
//! does not satisfy this is refused, never repaired: this module never
//! changes the mode of a directory. The same checks apply to a directory this
//! walk created and to one that appeared while the walk was creating it; a
//! component is never trusted because it was missing a moment ago.
//!
//! # What is synced, and what a failure can leave behind
//!
//! A refusal of an existing component writes nothing. As the walk goes down,
//! each directory from `/` to the receipt directory's parent is synced
//! through its checked descriptor once the component below it has been
//! opened and checked — every one, on every publication, including those
//! that existed long before. Then the receipt is written, and the receipt
//! directory is synced after the final name is linked. Only when all of
//! those return is the receipt called saved.
//!
//! No publication relies on a sync it did not make itself. A directory that
//! is already there may have been created a moment ago by another
//! publication that has not synced its parent yet, or by one that was killed
//! before it could; both are covered, because nothing is skipped for having
//! existed and nothing remembers an earlier sync.
//!
//! * When one of the parent syncs fails (`create_directory`, also when
//!   nothing had to be created), the walk stops: nothing deeper is created
//!   and no receipt is written. Directories this call already created stay
//!   in place, empty and private: nothing is removed, and the next
//!   publication syncs the whole path again.
//! * A component that is refused has not had its parent synced. The
//!   directories above that parent have been.
//! * When `unlink_pending` or `sync_directory` fails, a complete receipt is
//!   already visible under its final name; only the durability claim is
//!   withheld, and after `unlink_pending` the pending name remains as well.
//!
//! "Saved" means these syncs returned. That covers a killed process; it says
//! nothing verified about power loss or a device that lies about a sync. A
//! sync is an ordinary blocking system call: there is no timeout, and one
//! that the kernel does not return from holds this publication, and so the
//! command behind it, for as long. Syncing a directory that has not changed
//! can still cost a device cache flush, once per directory on the path.
//!
//! # Threat model
//!
//! Other local users cannot choose where a receipt goes: they can neither own
//! nor rename any component of the walked path, by the ownership and mode
//! rules above. Root can. A process running as the *same* user can still
//! rename, replace, or delete the directory and its files between two
//! publications; the descriptor walk keeps one publication from being
//! redirected through a symbolic link, and it promises nothing beyond that.

use std::ffi::{CString, OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Overrides the receipt directory. Must be absolute; never falls back.
pub const RECEIPT_DIR_ENV: &str = "CFLX_CLIENT_RECEIPT_DIR";
/// The receipt schema name written into every file.
pub const RECEIPT_SCHEMA: &str = "cflx.client.command-receipt";
/// The receipt schema version written into every file.
pub const RECEIPT_VERSION: u32 = 1;
/// The fixed scope marker written into every file.
pub const RECEIPT_SCOPE: &str = "handle_received_only";
/// The fixed human-readable limitation written into every file.
pub const RECEIPT_NOTE: &str = "An owner answered a command POST with this command ID. This \
     receipt does not say the command succeeded, failed, is running, or is still known to that \
     owner, and nothing reads it to decide anything.";
/// The exact size of every complete receipt file, in bytes.
pub const RECEIPT_FILE_LEN: usize = 517;

/// Prefix and suffix of a complete receipt's file name.
const FINAL_PREFIX: &str = "receipt-v1-";
const FINAL_SUFFIX: &str = ".json";
/// Prefix and suffix of a not-yet-published file. Never a complete receipt.
const PENDING_PREFIX: &str = ".pending-";
const PENDING_SUFFIX: &str = ".tmp";

/// The longest configured path, and the most components, that are walked.
const MAX_PATH_BYTES: usize = 4096;
const MAX_COMPONENTS: usize = 64;
/// How many registered linked worktrees are read for identity comparison.
const MAX_LINKED_WORKTREES: usize = 256;
/// The most bytes read from one `gitdir` registration file.
const MAX_GITDIR_FILE_BYTES: u64 = 4096;

/// Where a publication stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Identity,
    Configuration,
    Directory,
    CreateDirectory,
    OpenPending,
    Write,
    SyncFile,
    Publish,
    UnlinkPending,
    SyncDirectory,
}

impl Stage {
    fn as_str(self) -> &'static str {
        match self {
            Stage::Identity => "identity",
            Stage::Configuration => "configuration",
            Stage::Directory => "directory",
            Stage::CreateDirectory => "create_directory",
            Stage::OpenPending => "open_pending",
            Stage::Write => "write",
            Stage::SyncFile => "sync_file",
            Stage::Publish => "publish",
            Stage::UnlinkPending => "unlink_pending",
            Stage::SyncDirectory => "sync_directory",
        }
    }
}

/// Why a publication stopped. A closed vocabulary: no path, ID, or OS text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cause {
    NonRecordableIdentity,
    InvalidOverride,
    InvalidStateHome,
    NoHome,
    DotComponent,
    PathTooLong,
    SymlinkComponent,
    NotDirectory,
    InsideRepository,
    InsideGitMetadata,
    UnsafeOwner,
    UnsafeMode,
    UnsafeFile,
    AlreadyExists,
    PermissionDenied,
    StorageFull,
    ReadOnly,
    NotFound,
    IoError,
    Other,
}

impl Cause {
    fn as_str(self) -> &'static str {
        match self {
            Cause::NonRecordableIdentity => "non_recordable_identity",
            Cause::InvalidOverride => "invalid_override",
            Cause::InvalidStateHome => "invalid_state_home",
            Cause::NoHome => "no_home",
            Cause::DotComponent => "dot_component",
            Cause::PathTooLong => "path_too_long",
            Cause::SymlinkComponent => "symlink_component",
            Cause::NotDirectory => "not_directory",
            Cause::InsideRepository => "inside_repository",
            Cause::InsideGitMetadata => "inside_git_metadata",
            Cause::UnsafeOwner => "unsafe_owner",
            Cause::UnsafeMode => "unsafe_mode",
            Cause::UnsafeFile => "unsafe_file",
            Cause::AlreadyExists => "already_exists",
            Cause::PermissionDenied => "permission_denied",
            Cause::StorageFull => "storage_full",
            Cause::ReadOnly => "read_only",
            Cause::NotFound => "not_found",
            Cause::IoError => "io_error",
            Cause::Other => "other",
        }
    }

    fn of(error: &io::Error) -> Self {
        match error.raw_os_error() {
            Some(libc::EACCES) | Some(libc::EPERM) => Cause::PermissionDenied,
            Some(libc::ENOSPC) | Some(libc::EDQUOT) => Cause::StorageFull,
            Some(libc::EROFS) => Cause::ReadOnly,
            Some(libc::EEXIST) => Cause::AlreadyExists,
            Some(libc::ENOENT) => Cause::NotFound,
            Some(libc::ELOOP) => Cause::SymlinkComponent,
            Some(libc::ENOTDIR) => Cause::NotDirectory,
            Some(libc::EIO) => Cause::IoError,
            _ => Cause::Other,
        }
    }
}

/// One publication that did not complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReceiptFailure {
    pub stage: Stage,
    pub cause: Cause,
}

impl ReceiptFailure {
    fn new(stage: Stage, cause: Cause) -> Self {
        Self { stage, cause }
    }

    fn io(stage: Stage, error: &io::Error) -> Self {
        Self::new(stage, Cause::of(error))
    }

    /// Whether a complete receipt was already visible under its final name
    /// when this failure happened. Only the durability claim is then missing:
    /// the handle may well be readable, and may equally be gone after a crash.
    fn receipt_is_visible(self) -> bool {
        matches!(self.stage, Stage::UnlinkPending | Stage::SyncDirectory)
    }

    /// The one bounded stderr line. Fixed text plus two closed-vocabulary
    /// words: it cannot carry a path, an ID, a token, or owner text.
    ///
    /// The consequence clause is one of two fixed sentences. Before the final
    /// name exists there is no receipt at all; after it exists the receipt is
    /// complete and only its durability is unconfirmed. Neither changes what
    /// the command does.
    pub(crate) fn warning(self) -> String {
        let consequence = if self.receipt_is_visible() {
            "a complete receipt is visible and its durability is not confirmed"
        } else {
            "this command ID cannot be recovered from a receipt if this process ends before its \
             final output"
        };
        format!(
            "cflx client: warning: command handle receipt was not durably saved (stage={}, \
             cause={}); the command and its result are unaffected and nothing was resent, but \
             {consequence}; further receipt warnings from this invocation are not shown",
            self.stage.as_str(),
            self.cause.as_str()
        )
    }
}

/// Where the receipt directory comes from.
#[derive(Debug)]
enum Source {
    /// The process environment, read when a record is published.
    Environment,
    /// A fixed directory, validated and walked exactly like a configured one.
    #[cfg(test)]
    Fixed(PathBuf),
    /// Publishes nothing: scripted-peer rows that predate receipts.
    #[cfg(test)]
    Discard,
}

/// Test-only observation and fault injection. Nothing here exists in a
/// production build.
#[cfg(test)]
#[derive(Debug, Default)]
struct Probe {
    /// Fail with `EIO` on reaching this stage instead of doing its I/O.
    fault: Option<Stage>,
    /// Fail with `EIO` instead of the nth (from zero) parent sync, counted
    /// over every publication of this sink. A publication that is not refused
    /// syncs `/` first and the receipt directory's parent last.
    parent_sync_fault: Option<usize>,
    /// The `(device, inode)` of every parent whose sync was reached, in order.
    parent_syncs: std::sync::Mutex<Vec<(u64, u64)>>,
    /// Runs after a component was seen missing and before it is created: the
    /// exact window in which something else can create it first.
    missing_seam: Option<MissingSeam>,
    /// Use this receipt ID instead of a random one.
    receipt_id: Option<String>,
    /// Every publication's outcome, in order.
    outcomes: std::sync::Mutex<Vec<Result<String, ReceiptFailure>>>,
    /// Every warning line emitted, in order.
    warnings: std::sync::Mutex<Vec<String>>,
}

/// What a test does inside the missing-then-create window: it is handed the
/// parent descriptor and the component name the walk is about to create.
#[cfg(test)]
struct MissingSeam(Box<MissingAction>);

/// The action of a [`MissingSeam`].
#[cfg(test)]
type MissingAction = dyn Fn(RawFd, &std::ffi::CStr) + Send + Sync;

#[cfg(test)]
impl std::fmt::Debug for MissingSeam {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MissingSeam")
    }
}

/// The write-only receipt publisher of one connection.
///
/// Holds no directory handle and no memory of earlier publications: each call
/// resolves, validates, and writes from scratch, so nothing an earlier call
/// saw can steer a later one.
#[derive(Debug)]
pub(crate) struct ReceiptSink {
    source: Source,
    /// Whether this invocation already printed its one warning.
    warned: AtomicBool,
    #[cfg(test)]
    probe: Probe,
}

impl ReceiptSink {
    /// The production sink: the directory is taken from the environment.
    pub(crate) fn from_environment() -> Self {
        Self::with_source(Source::Environment)
    }

    fn with_source(source: Source) -> Self {
        Self {
            source,
            warned: AtomicBool::new(false),
            #[cfg(test)]
            probe: Probe::default(),
        }
    }

    /// Record that the owner answered a command POST with `command_id`.
    ///
    /// Returns nothing on purpose: the caller must behave identically whether
    /// or not a receipt was written. A receipt that could not be saved prints
    /// at most one fixed warning per invocation; an identity that is not
    /// recordable prints nothing.
    pub(crate) fn publish(
        &self,
        repo_root: Option<&Path>,
        command_id: &str,
        expected_instance_id: &str,
        issued_by: &str,
    ) {
        #[cfg(test)]
        if matches!(self.source, Source::Discard) {
            return;
        }
        let outcome = self.try_publish(repo_root, command_id, expected_instance_id, issued_by);
        #[cfg(test)]
        self.probe.outcomes.lock().unwrap().push(outcome.clone());
        match outcome {
            Ok(_) => {}
            // Not a failed save: the owner answered with something that is not
            // an owner-issued ID, so there is no handle the existing query
            // would accept and nothing a receipt could have kept. Skipped
            // without a word, because a diagnostic here would add a stderr
            // line to results whose every byte is already pinned.
            Err(failure) if failure.stage == Stage::Identity => {}
            Err(failure) => self.warn(failure),
        }
    }

    fn warn(&self, failure: ReceiptFailure) {
        if self.warned.swap(true, Ordering::SeqCst) {
            return;
        }
        let line = failure.warning();
        #[cfg(test)]
        self.probe.warnings.lock().unwrap().push(line.clone());
        // Not `eprintln!`: a closed stderr must not turn a diagnostic into a
        // panic in the middle of a command.
        let _ = writeln!(io::stderr().lock(), "{line}");
    }

    /// The whole publication. `Ok` carries the published file name.
    fn try_publish(
        &self,
        repo_root: Option<&Path>,
        command_id: &str,
        expected_instance_id: &str,
        issued_by: &str,
    ) -> Result<String, ReceiptFailure> {
        if !is_handle(command_id) || !is_handle(expected_instance_id) || !is_handle(issued_by) {
            return Err(ReceiptFailure::new(
                Stage::Identity,
                Cause::NonRecordableIdentity,
            ));
        }
        let directory = match &self.source {
            Source::Environment => configured_directory(
                std::env::var_os(RECEIPT_DIR_ENV),
                std::env::var_os("XDG_STATE_HOME"),
                std::env::var_os("HOME"),
            )?,
            #[cfg(test)]
            Source::Fixed(path) => configured_directory(Some(path.clone().into()), None, None)?,
            #[cfg(test)]
            Source::Discard => unreachable!("a discarding sink returns before publication"),
        };
        let components = components_of(&directory)?;
        let protected = protected_identities(repo_root);
        self.fault(Stage::Directory)?;
        let directory = self.open_receipt_directory(&components, &protected)?;

        let receipt_id = self.receipt_id();
        let body = render(&receipt_id, command_id, expected_instance_id, issued_by);
        debug_assert_eq!(body.len(), RECEIPT_FILE_LEN);
        self.write_receipt(&directory, &receipt_id, body.as_bytes())
    }

    fn receipt_id(&self) -> String {
        #[cfg(test)]
        if let Some(fixed) = &self.probe.receipt_id {
            return fixed.clone();
        }
        crate::ids::new_hex_id()
    }

    /// Fail at `stage` when a test asked for it. A no-op in production.
    #[allow(unused_variables)]
    fn fault(&self, stage: Stage) -> Result<(), ReceiptFailure> {
        #[cfg(test)]
        if self.probe.fault == Some(stage) {
            return Err(ReceiptFailure::new(stage, Cause::IoError));
        }
        Ok(())
    }

    /// Write, sync, publish without replacing, and sync the directory.
    ///
    /// The bytes are written under a `.pending-*.tmp` name that no reader
    /// treats as a receipt, synced, and only then linked to the final name.
    /// `linkat` never replaces an existing name. The durability claim begins
    /// when the directory sync returns, and not before. A failure after the
    /// link leaves a complete receipt visible; the warning says so instead of
    /// claiming the handle is lost.
    fn write_receipt(
        &self,
        directory: &OwnedFd,
        receipt_id: &str,
        body: &[u8],
    ) -> Result<String, ReceiptFailure> {
        let pending = format!("{PENDING_PREFIX}{receipt_id}{PENDING_SUFFIX}");
        let published = format!("{FINAL_PREFIX}{receipt_id}{FINAL_SUFFIX}");
        let pending_name = c_name(pending.as_bytes());
        let published_name = c_name(published.as_bytes());
        let dir = directory.as_raw_fd();

        self.fault(Stage::OpenPending)?;
        let mut file = create_new_file(dir, &pending_name)
            .map_err(|error| ReceiptFailure::io(Stage::OpenPending, &error))?;

        let written = (|| {
            let meta = fstat(file.as_raw_fd())
                .map_err(|error| ReceiptFailure::io(Stage::OpenPending, &error))?;
            if meta.st_mode & libc::S_IFMT != libc::S_IFREG
                || meta.st_uid != effective_uid()
                || meta.st_nlink != 1
            {
                return Err(ReceiptFailure::new(Stage::OpenPending, Cause::UnsafeFile));
            }
            if meta.st_mode & 0o7777 != 0o600 {
                // Only ever our own file, created a moment ago: an unusual
                // umask can clear owner bits, and nothing else can widen them.
                fchmod(file.as_raw_fd(), 0o600)
                    .map_err(|error| ReceiptFailure::io(Stage::OpenPending, &error))?;
            }
            self.fault(Stage::Write)?;
            file.write_all(body)
                .map_err(|error| ReceiptFailure::io(Stage::Write, &error))?;
            self.fault(Stage::SyncFile)?;
            file.sync_all()
                .map_err(|error| ReceiptFailure::io(Stage::SyncFile, &error))?;
            self.fault(Stage::Publish)?;
            link_no_replace(dir, &pending_name, &published_name)
                .map_err(|error| ReceiptFailure::io(Stage::Publish, &error))
        })();
        drop(file);
        if let Err(failure) = written {
            // Remove only the pending name this call created. The final name
            // is never touched: on a collision it belongs to someone else.
            let _ = unlink(dir, &pending_name);
            return Err(failure);
        }

        self.fault(Stage::UnlinkPending)?;
        unlink(dir, &pending_name)
            .map_err(|error| ReceiptFailure::io(Stage::UnlinkPending, &error))?;
        self.fault(Stage::SyncDirectory)?;
        fsync(dir).map_err(|error| ReceiptFailure::io(Stage::SyncDirectory, &error))?;
        Ok(published)
    }

    /// Walk from `/` to the receipt directory, creating what is missing and
    /// syncing every directory on the way.
    ///
    /// Every component is opened relative to its parent's descriptor without
    /// following a symbolic link, and every directory — found, created here,
    /// or created by someone else in between — gets the same checks on the
    /// descriptor that the next step then uses. "We just made it" is never a
    /// reason to check less: a failed `mkdirat` proves nothing about who made
    /// the directory that is there now.
    ///
    /// Once a component has passed its checks, the parent that holds its entry
    /// is synced, through the descriptor that was itself checked one step
    /// earlier, before the walk goes on. Every parent, on every publication,
    /// whether or not this call created anything: that a component already
    /// existed says nothing about whether its entry was ever synced. Another
    /// publication may have created it a moment ago and not have synced its
    /// parent yet, or have been killed before it could. So no publication
    /// relies on a sync it did not make itself, and nothing remembers that a
    /// path was synced before.
    ///
    /// A failed sync stops the walk: nothing deeper is created and nothing is
    /// written. Nothing is removed either. A directory this call created
    /// stays, and the next publication syncs the whole path again.
    ///
    /// Only the parent and the component being checked are open at any time.
    fn open_receipt_directory(
        &self,
        components: &[CString],
        protected: &[(u64, u64)],
    ) -> Result<OwnedFd, ReceiptFailure> {
        let stage = Stage::Directory;
        let root = c_name(b"/");
        let mut current = open_directory(libc::AT_FDCWD, &root)
            .map_err(|error| ReceiptFailure::io(stage, &error))?;
        check_ancestor(&current, protected)?;

        let last = components.len() - 1;
        for (index, name) in components.iter().enumerate() {
            let parent = current.as_raw_fd();
            let next = match open_directory(parent, name) {
                Ok(fd) => fd,
                Err(error) if error.raw_os_error() == Some(libc::ENOENT) => {
                    self.missing_seam(parent, name);
                    match mkdir(parent, name, 0o700) {
                        // Something else may have created it first. Nothing
                        // is known about it then; it is opened and checked
                        // below exactly like a directory that had always been
                        // there.
                        Ok(()) => {}
                        Err(error) if error.raw_os_error() == Some(libc::EEXIST) => {}
                        Err(error) => {
                            return Err(ReceiptFailure::io(Stage::CreateDirectory, &error));
                        }
                    }
                    open_directory(parent, name).map_err(|error| {
                        ReceiptFailure::new(stage, open_refusal(parent, name, &error))
                    })?
                }
                Err(error) => {
                    return Err(ReceiptFailure::new(
                        stage,
                        open_refusal(parent, name, &error),
                    ));
                }
            };
            if index == last {
                check_receipt_directory(&next, protected)?;
            } else {
                check_ancestor(&next, protected)?;
            }
            self.sync_parent(parent)?;
            current = next;
        }
        Ok(current)
    }

    /// Run the test's action in the missing-then-create window. A no-op in
    /// production.
    #[allow(unused_variables)]
    fn missing_seam(&self, parent: RawFd, name: &CString) {
        #[cfg(test)]
        if let Some(seam) = &self.probe.missing_seam {
            (seam.0)(parent, name.as_c_str());
        }
    }

    /// Sync one directory that holds the entry of the component just checked.
    /// A failure is a `create_directory` failure, also when nothing had to be
    /// created: an entry on the way to the receipt may not survive a crash.
    #[allow(clippy::unnecessary_cast)]
    fn sync_parent(&self, parent: RawFd) -> Result<(), ReceiptFailure> {
        #[cfg(test)]
        {
            let mut seen = self.probe.parent_syncs.lock().unwrap();
            let index = seen.len();
            if let Ok(meta) = fstat(parent) {
                seen.push((meta.st_dev as u64, meta.st_ino as u64));
            }
            if self.probe.parent_sync_fault == Some(index) {
                return Err(ReceiptFailure::new(Stage::CreateDirectory, Cause::IoError));
            }
        }
        fsync(parent).map_err(|error| ReceiptFailure::io(Stage::CreateDirectory, &error))
    }
}

/// Test-only construction and observation.
#[cfg(test)]
impl ReceiptSink {
    /// A sink for `directory`, validated and walked like a configured one.
    pub(crate) fn for_test(directory: &Path) -> Self {
        Self::with_source(Source::Fixed(directory.to_path_buf()))
    }

    /// A sink that publishes nothing.
    pub(crate) fn discard_for_test() -> Self {
        Self::with_source(Source::Discard)
    }

    /// Fail with a simulated I/O error on reaching `stage`. This exercises
    /// the failure handling only; it is not evidence about a real device.
    pub(crate) fn failing_at(mut self, stage: Stage) -> Self {
        self.probe.fault = Some(stage);
        self
    }

    /// Fail with a simulated I/O error instead of the nth (from zero) parent
    /// sync, counted over every publication of this sink. Each publication
    /// syncs `/` first and the receipt directory's parent last.
    pub(crate) fn failing_parent_sync(mut self, nth: usize) -> Self {
        self.probe.parent_sync_fault = Some(nth);
        self
    }

    /// Run `action` each time a component was seen missing, before it is
    /// created, with the parent descriptor and the component name.
    pub(crate) fn at_missing_component(
        mut self,
        action: impl Fn(RawFd, &std::ffi::CStr) + Send + Sync + 'static,
    ) -> Self {
        self.probe.missing_seam = Some(MissingSeam(Box::new(action)));
        self
    }

    /// The `(device, inode)` of every parent whose sync was reached, in order.
    pub(crate) fn parent_syncs(&self) -> Vec<(u64, u64)> {
        self.probe.parent_syncs.lock().unwrap().clone()
    }

    /// Use a fixed receipt ID, so a name collision can be arranged.
    pub(crate) fn with_receipt_id(mut self, receipt_id: &str) -> Self {
        self.probe.receipt_id = Some(receipt_id.to_string());
        self
    }

    /// Every publication's outcome so far: the file name, or the failure.
    pub(crate) fn outcomes(&self) -> Vec<Result<String, ReceiptFailure>> {
        self.probe.outcomes.lock().unwrap().clone()
    }

    /// Every warning line emitted so far.
    pub(crate) fn warnings(&self) -> Vec<String> {
        self.probe.warnings.lock().unwrap().clone()
    }
}

/// Whether a value is exactly 32 lowercase hexadecimal digits.
///
/// The only form the owner's generator produces. Anything else is not written
/// anywhere: it could be free text, and it could not be passed to
/// `command-result` anyway.
fn is_handle(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The receipt body: fixed keys in a fixed order, fixed length.
///
/// Formatted by hand because every interpolated value has already been
/// validated as 32 hexadecimal digits, so nothing needs escaping and the byte
/// length is a constant.
fn render(
    receipt_id: &str,
    command_id: &str,
    expected_instance_id: &str,
    issued_by: &str,
) -> String {
    format!(
        "{{\"schema\":\"{RECEIPT_SCHEMA}\",\"version\":{RECEIPT_VERSION},\
         \"receipt_id\":\"{receipt_id}\",\"command_id\":\"{command_id}\",\
         \"expected_instance_id\":\"{expected_instance_id}\",\"issued_by\":\"{issued_by}\",\
         \"scope\":\"{RECEIPT_SCOPE}\",\"not_authoritative\":true,\"note\":\"{RECEIPT_NOTE}\"}}\n"
    )
}

/// Choose the receipt directory from the three configuration inputs.
///
/// A value that is set but unusable is a refusal, never a reason to try the
/// next source. An empty `XDG_STATE_HOME` is "unset", as the XDG base
/// directory specification defines it; an empty override is a mistake.
fn configured_directory(
    override_dir: Option<OsString>,
    state_home: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf, ReceiptFailure> {
    let refuse = |cause| ReceiptFailure::new(Stage::Configuration, cause);
    if let Some(value) = override_dir {
        if !is_absolute(&value) {
            return Err(refuse(Cause::InvalidOverride));
        }
        return Ok(PathBuf::from(value));
    }
    if let Some(value) = state_home.filter(|value| !value.is_empty()) {
        if !is_absolute(&value) {
            return Err(refuse(Cause::InvalidStateHome));
        }
        return Ok(PathBuf::from(value)
            .join("cflx")
            .join("client-command-receipts"));
    }
    match home {
        Some(value) if is_absolute(&value) => Ok(PathBuf::from(value)
            .join(".local")
            .join("state")
            .join("cflx")
            .join("client-command-receipts")),
        _ => Err(refuse(Cause::NoHome)),
    }
}

fn is_absolute(value: &OsStr) -> bool {
    value.as_bytes().first() == Some(&b'/')
}

/// Split an absolute path into the components to walk.
///
/// Read from the raw bytes rather than `Path::components`, which silently
/// drops `.`: a dot or dot-dot component is refused, not normalized.
fn components_of(directory: &Path) -> Result<Vec<CString>, ReceiptFailure> {
    let refuse = |cause| ReceiptFailure::new(Stage::Configuration, cause);
    let bytes = directory.as_os_str().as_bytes();
    if bytes.len() > MAX_PATH_BYTES {
        return Err(refuse(Cause::PathTooLong));
    }
    let mut components = Vec::new();
    for part in bytes.split(|byte| *byte == b'/') {
        if part.is_empty() {
            continue;
        }
        if part == b"." || part == b".." {
            return Err(refuse(Cause::DotComponent));
        }
        // An environment value cannot carry NUL on Unix; refuse rather than
        // assume.
        let name = CString::new(part).map_err(|_| refuse(Cause::InvalidOverride))?;
        components.push(name);
    }
    if components.is_empty() {
        return Err(refuse(Cause::InvalidOverride));
    }
    if components.len() > MAX_COMPONENTS {
        return Err(refuse(Cause::PathTooLong));
    }
    Ok(components)
}

/// The `(device, inode)` pairs a receipt directory must never be under.
///
/// The connection's repository root, its Git directory and common directory,
/// and every registered linked worktree. Best effort by design: the generic
/// `.git` and metadata-shape checks of the walk do not depend on this list,
/// which exists for a worktree whose own marker is missing or unreadable.
fn protected_identities(repo_root: Option<&Path>) -> Vec<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let mut identities = Vec::new();
    let mut add = |path: &Path| {
        if let Ok(meta) = std::fs::metadata(path) {
            identities.push((meta.dev(), meta.ino()));
        }
    };
    let Some(root) = repo_root else {
        return identities;
    };
    add(root);
    let Some(dirs) = crate::repo_lock::discover_git_directories(root) else {
        return identities;
    };
    add(&dirs.worktree_root);
    add(&dirs.git_dir);
    add(&dirs.common_dir);
    if let Ok(entries) = std::fs::read_dir(dirs.common_dir.join("worktrees")) {
        for entry in entries.flatten().take(MAX_LINKED_WORKTREES) {
            use std::io::Read;
            let Ok(file) = File::open(entry.path().join("gitdir")) else {
                continue;
            };
            let mut text = String::new();
            if file
                .take(MAX_GITDIR_FILE_BYTES)
                .read_to_string(&mut text)
                .is_err()
            {
                continue;
            }
            // The registration names `<worktree>/.git`.
            if let Some(worktree) = Path::new(text.trim()).parent() {
                add(worktree);
            }
        }
    }
    identities
}

/// Name why a component could not be opened as a directory.
fn open_refusal(parent: RawFd, name: &CString, error: &io::Error) -> Cause {
    match lstat_at(parent, name) {
        Ok(meta) if meta.st_mode & libc::S_IFMT == libc::S_IFLNK => Cause::SymlinkComponent,
        Ok(meta) if meta.st_mode & libc::S_IFMT != libc::S_IFDIR => Cause::NotDirectory,
        _ => Cause::of(error),
    }
}

/// A directory above the receipt directory, however it came to be there.
///
/// It must belong to root or to the effective user, and nobody else may be
/// able to rename what is in it: a directory writable by its group or by
/// everyone is refused unless it is sticky, where only an entry's owner (or
/// the directory's) may rename or remove that entry.
fn check_ancestor(fd: &OwnedFd, protected: &[(u64, u64)]) -> Result<(), ReceiptFailure> {
    let stage = Stage::Directory;
    let meta = fstat(fd.as_raw_fd()).map_err(|error| ReceiptFailure::io(stage, &error))?;
    // The repository refusal comes first, as it does for the receipt
    // directory: it is the more useful thing to be told about a working tree
    // that is also group-writable. Either way the walk stops here.
    check_repository_markers(fd, &meta, protected)?;
    if meta.st_uid != 0 && meta.st_uid != effective_uid() {
        return Err(ReceiptFailure::new(stage, Cause::UnsafeOwner));
    }
    // Writable by a group or by everyone and not sticky: someone other than
    // the owner can swap the next component for a directory of their choosing.
    if meta.st_mode & 0o022 != 0 && meta.st_mode & libc::S_ISVTX == 0 {
        return Err(ReceiptFailure::new(stage, Cause::UnsafeMode));
    }
    Ok(())
}

/// The receipt directory itself: ours alone, and not inside a repository.
fn check_receipt_directory(fd: &OwnedFd, protected: &[(u64, u64)]) -> Result<(), ReceiptFailure> {
    let stage = Stage::Directory;
    let meta = fstat(fd.as_raw_fd()).map_err(|error| ReceiptFailure::io(stage, &error))?;
    // The repository refusal comes first: it is the more useful thing to be
    // told about a directory that is also too open.
    check_repository_markers(fd, &meta, protected)?;
    if meta.st_uid != effective_uid() {
        return Err(ReceiptFailure::new(stage, Cause::UnsafeOwner));
    }
    if meta.st_mode & 0o077 != 0 {
        return Err(ReceiptFailure::new(stage, Cause::UnsafeMode));
    }
    Ok(())
}

/// Refuse a directory that is a working tree, is Git metadata, or is one of
/// the connection's own repository directories.
#[allow(clippy::unnecessary_cast)]
fn check_repository_markers(
    fd: &OwnedFd,
    meta: &libc::stat,
    protected: &[(u64, u64)],
) -> Result<(), ReceiptFailure> {
    let stage = Stage::Directory;
    let raw = fd.as_raw_fd();
    if protected.contains(&(meta.st_dev as u64, meta.st_ino as u64)) {
        return Err(ReceiptFailure::new(stage, Cause::InsideRepository));
    }
    if lstat_at(raw, &c_name(b".git")).is_ok() {
        return Err(ReceiptFailure::new(stage, Cause::InsideRepository));
    }
    if lstat_at(raw, &c_name(b"HEAD")).is_ok()
        && lstat_at(raw, &c_name(b"objects")).is_ok()
        && lstat_at(raw, &c_name(b"refs")).is_ok()
    {
        return Err(ReceiptFailure::new(stage, Cause::InsideGitMetadata));
    }
    Ok(())
}

// ── Descriptor-relative system calls ────────────────────────────────────────

fn c_name(bytes: &[u8]) -> CString {
    CString::new(bytes).expect("a fixed or hexadecimal name has no NUL byte")
}

fn effective_uid() -> libc::uid_t {
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

fn check(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

/// Open `name` under `parent` as a directory, never through a symbolic link.
fn open_directory(parent: RawFd, name: &CString) -> io::Result<OwnedFd> {
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `name` is a valid NUL-terminated string that outlives the call.
    let fd = check(unsafe { libc::openat(parent, name.as_ptr(), flags) })?;
    // SAFETY: `fd` was just returned by `openat` and is owned by nobody else.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Create `name` under `parent` as a new owner-only file. Never opens an
/// existing name and never follows a symbolic link.
fn create_new_file(parent: RawFd, name: &CString) -> io::Result<File> {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `name` is a valid NUL-terminated string that outlives the call.
    let fd = check(unsafe { libc::openat(parent, name.as_ptr(), flags, 0o600 as libc::c_uint) })?;
    // SAFETY: `fd` was just returned by `openat` and is owned by nobody else.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn mkdir(parent: RawFd, name: &CString, mode: libc::mode_t) -> io::Result<()> {
    // SAFETY: `name` is a valid NUL-terminated string that outlives the call.
    check(unsafe { libc::mkdirat(parent, name.as_ptr(), mode) }).map(|_| ())
}

fn fstat(fd: RawFd) -> io::Result<libc::stat> {
    let mut meta = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `meta` is writable storage of the right size for one `stat`.
    check(unsafe { libc::fstat(fd, meta.as_mut_ptr()) })?;
    // SAFETY: `fstat` succeeded, so it initialized the whole structure.
    Ok(unsafe { meta.assume_init() })
}

/// `lstat` of `name` under `parent`: the entry itself, never its target.
fn lstat_at(parent: RawFd, name: &CString) -> io::Result<libc::stat> {
    let mut meta = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `name` is NUL-terminated and `meta` is writable storage of the
    // right size for one `stat`.
    check(unsafe {
        libc::fstatat(
            parent,
            name.as_ptr(),
            meta.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    })?;
    // SAFETY: `fstatat` succeeded, so it initialized the whole structure.
    Ok(unsafe { meta.assume_init() })
}

fn fchmod(fd: RawFd, mode: libc::mode_t) -> io::Result<()> {
    // SAFETY: `fd` is an open descriptor owned by the caller.
    check(unsafe { libc::fchmod(fd, mode) }).map(|_| ())
}

/// Give `from` the additional name `to` in the same directory. Fails with
/// `EEXIST` rather than replacing anything.
fn link_no_replace(dir: RawFd, from: &CString, to: &CString) -> io::Result<()> {
    // SAFETY: both names are valid NUL-terminated strings that outlive the call.
    check(unsafe { libc::linkat(dir, from.as_ptr(), dir, to.as_ptr(), 0) }).map(|_| ())
}

fn unlink(dir: RawFd, name: &CString) -> io::Result<()> {
    // SAFETY: `name` is a valid NUL-terminated string that outlives the call.
    check(unsafe { libc::unlinkat(dir, name.as_ptr(), 0) }).map(|_| ())
}

/// Remove `name` under `parent` if it is an empty directory. Never recursive.
fn fsync(fd: RawFd) -> io::Result<()> {
    // SAFETY: `fd` is an open descriptor owned by the caller.
    check(unsafe { libc::fsync(fd) }).map(|_| ())
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
