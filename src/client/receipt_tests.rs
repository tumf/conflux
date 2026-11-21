//! Rows for the external command-handle receipt.
//!
//! Two kinds, kept apart on purpose:
//!
//! * adapter rows call [`ReceiptSink::publish`] directly and look at real
//!   files, modes, and refusals on a real file system;
//! * hook rows run the unchanged control and refresh callers against a
//!   scripted Unix-socket peer and compare their output and request trace with
//!   a run whose sink publishes nothing.
//!
//! A row that uses [`ReceiptSink::failing_at`] exercises failure *handling*
//! with a simulated error. It is not evidence about a real device, and no row
//! here is evidence about power loss.

use super::*;
use crate::client::control::certainty_harness::*;
use crate::client::control::{run_reported, Action, SettlementBounds};
use crate::client::refresh;
use crate::web::remote_control_api::dto::{CommandState, ErrorCode};
use std::collections::BTreeMap;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::time::Duration;

/// The observed incarnation of the hook rows: owner-shaped, unlike `I`.
const HI: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
/// Another owner-shaped incarnation answering on the same socket.
const HO: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";
/// A command ID this invocation never submitted.
const FOREIGN: &str = "f00df00df00df00df00df00df00df00d";
const RECEIPT_ID: &str = "0123456789abcdef0123456789abcdef";

/// A scratch directory that is private whatever the process umask is.
///
/// `tempfile` creates with `0777 & !umask`, which under a group-friendly umask
/// is a group-writable directory: exactly what the ancestor check refuses. The
/// mode is set at creation, on a directory this test owns; no existing
/// directory is ever made safer to let a test pass.
fn scratch() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("cflx-rcpt-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .expect("a private scratch directory")
}

/// Create one new directory with exactly `mode`, whatever the umask is.
fn make_dir(path: &Path, mode: u32) {
    std::fs::create_dir(path).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn mode_of(path: &Path) -> u32 {
    std::fs::symlink_metadata(path).unwrap().mode() & 0o7777
}

/// Every entry of a tree: relative path → (type and mode, length, bytes).
/// Follows nothing, so ignored, untracked, and Git-internal files all count.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (u32, u64, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, (u32, u64, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let relative = path.strip_prefix(root).unwrap().to_path_buf();
            let bytes = if meta.file_type().is_symlink() {
                std::fs::read_link(&path)
                    .unwrap()
                    .as_os_str()
                    .as_bytes()
                    .to_vec()
            } else if meta.is_file() {
                std::fs::read(&path).unwrap()
            } else {
                Vec::new()
            };
            let len = if meta.is_dir() { 0 } else { meta.len() };
            out.insert(relative, (meta.mode(), len, bytes));
            if meta.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// The complete receipts of a directory, by command ID.
///
/// Asserts everything a complete receipt promises: nothing else is in the
/// directory, every file is a private single-link regular file of the fixed
/// length, the keys are exactly the schema's, and the name is the receipt ID.
fn receipts_in(dir: &Path) -> Vec<(String, String, String)> {
    assert_eq!(mode_of(dir), 0o700, "the receipt directory is private");
    let mut handles = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        let meta = std::fs::symlink_metadata(&path).unwrap();
        assert!(meta.file_type().is_file(), "{name} is a regular file");
        assert_eq!(meta.mode() & 0o7777, 0o600, "{name} is owner-only");
        assert_eq!(meta.nlink(), 1, "{name} has one name");
        assert_eq!(
            meta.len() as usize,
            RECEIPT_FILE_LEN,
            "{name} has the fixed length"
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("}\n"), "{name} is complete");
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let object = value.as_object().unwrap();
        let keys: Vec<&str> = object.keys().map(String::as_str).collect();
        let mut expected = vec![
            "schema",
            "version",
            "receipt_id",
            "command_id",
            "expected_instance_id",
            "issued_by",
            "scope",
            "not_authoritative",
            "note",
        ];
        expected.sort_unstable();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, expected, "{name} carries exactly the schema keys");
        assert_eq!(value["schema"], RECEIPT_SCHEMA);
        assert_eq!(value["version"], RECEIPT_VERSION);
        assert_eq!(value["scope"], RECEIPT_SCOPE);
        assert_eq!(value["not_authoritative"], true);
        assert_eq!(value["note"], RECEIPT_NOTE);
        let receipt_id = value["receipt_id"].as_str().unwrap();
        assert!(is_handle(receipt_id));
        assert_eq!(name, format!("receipt-v1-{receipt_id}.json"));
        for key in ["command_id", "expected_instance_id", "issued_by"] {
            assert!(is_handle(value[key].as_str().unwrap()), "{name}: {key}");
        }
        handles.push((
            value["command_id"].as_str().unwrap().to_string(),
            value["expected_instance_id"].as_str().unwrap().to_string(),
            value["issued_by"].as_str().unwrap().to_string(),
        ));
    }
    handles.sort();
    handles
}

fn handle(command: &str, expected: &str, issued: &str) -> (String, String, String) {
    (
        command.to_string(),
        expected.to_string(),
        issued.to_string(),
    )
}

fn failure(stage: Stage, cause: Cause) -> Result<String, ReceiptFailure> {
    Err(ReceiptFailure::new(stage, cause))
}

/// Run `git` hermetically in `dir`.
fn git(dir: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "receipt-row")
        .env("GIT_AUTHOR_EMAIL", "receipt-row@example.invalid")
        .env("GIT_COMMITTER_NAME", "receipt-row")
        .env("GIT_COMMITTER_EMAIL", "receipt-row@example.invalid")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("git is runnable");
    assert!(status.success(), "git {args:?}");
}

/// A repository with one commit, an ignored file, and an untracked file.
fn repository(parent: &Path, name: &str) -> PathBuf {
    let root = parent.join(name);
    std::fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join(".gitignore"), "ignored/\n").unwrap();
    git(&root, &["add", ".gitignore"]);
    git(&root, &["commit", "-q", "-m", "init"]);
    std::fs::create_dir(root.join("ignored")).unwrap();
    std::fs::write(root.join("ignored").join("cache"), "ignored").unwrap();
    std::fs::write(root.join("untracked"), "untracked").unwrap();
    std::fs::create_dir(root.join("sub")).unwrap();
    root
}

// ── Configuration ───────────────────────────────────────────────────────────

fn os(value: &str) -> Option<OsString> {
    Some(OsString::from(value))
}

#[test]
fn the_directory_comes_from_the_override_then_state_home_then_home() {
    assert_eq!(
        configured_directory(os("/o/receipts"), os("/x"), os("/h")).unwrap(),
        PathBuf::from("/o/receipts")
    );
    assert_eq!(
        configured_directory(None, os("/x"), os("/h")).unwrap(),
        PathBuf::from("/x/cflx/client-command-receipts")
    );
    assert_eq!(
        configured_directory(None, None, os("/h")).unwrap(),
        PathBuf::from("/h/.local/state/cflx/client-command-receipts")
    );
    // An empty XDG_STATE_HOME is "unset" by the XDG specification.
    assert_eq!(
        configured_directory(None, os(""), os("/h")).unwrap(),
        PathBuf::from("/h/.local/state/cflx/client-command-receipts")
    );
}

#[test]
fn an_unusable_configured_value_never_falls_back_to_another_location() {
    let refused = |cause| Err(ReceiptFailure::new(Stage::Configuration, cause));
    for bad in ["", "relative/receipts", "./receipts", "~/receipts"] {
        assert_eq!(
            configured_directory(os(bad), os("/x"), os("/h")),
            refused(Cause::InvalidOverride),
            "override {bad:?}"
        );
    }
    for bad in ["relative-state", "./state"] {
        assert_eq!(
            configured_directory(None, os(bad), os("/h")),
            refused(Cause::InvalidStateHome),
            "state home {bad:?}"
        );
    }
    for home in [None, os(""), os("relative-home")] {
        assert_eq!(
            configured_directory(None, None, home),
            refused(Cause::NoHome)
        );
    }
}

#[test]
fn dot_components_and_oversized_paths_are_refused_not_normalized() {
    let refused = |cause| Err(ReceiptFailure::new(Stage::Configuration, cause));
    for bad in ["/a/../b", "/a/./b", "/..", "/a/b/.."] {
        assert_eq!(
            components_of(Path::new(bad)).map(|_| ()),
            refused(Cause::DotComponent),
            "{bad}"
        );
    }
    assert_eq!(
        components_of(Path::new("/")).map(|_| ()),
        refused(Cause::InvalidOverride)
    );
    let long = format!("/{}", "x".repeat(MAX_PATH_BYTES));
    assert_eq!(
        components_of(Path::new(&long)).map(|_| ()),
        refused(Cause::PathTooLong)
    );
    let deep = "/d".repeat(MAX_COMPONENTS + 1);
    assert_eq!(
        components_of(Path::new(&deep)).map(|_| ()),
        refused(Cause::PathTooLong)
    );
    // Repeated and trailing separators name the same components.
    assert_eq!(components_of(Path::new("//a///b/")).unwrap().len(), 2);
}

#[test]
fn a_dot_dot_override_is_refused_before_anything_is_created() {
    let root = scratch();
    let before = snapshot(root.path());
    let directory = root.path().join("a").join("..").join("receipts");
    let sink = ReceiptSink::for_test(&directory);
    sink.publish(None, A, HI, HI);
    assert_eq!(
        sink.outcomes(),
        vec![failure(Stage::Configuration, Cause::DotComponent)]
    );
    assert_eq!(snapshot(root.path()), before);
}

// ── A complete receipt ──────────────────────────────────────────────────────

#[test]
fn a_receipt_is_one_private_fixed_size_file_with_only_the_handle() {
    let root = scratch();
    let directory = root.path().join("state").join("cflx").join("receipts");
    let sink = ReceiptSink::for_test(&directory).with_receipt_id(RECEIPT_ID);
    sink.publish(None, A, HI, HO);

    let name = format!("receipt-v1-{RECEIPT_ID}.json");
    assert_eq!(sink.outcomes(), vec![Ok(name.clone())]);
    assert!(sink.warnings().is_empty());
    assert_eq!(receipts_in(&directory), vec![handle(A, HI, HO)]);
    // Every directory this publication created is private.
    assert_eq!(mode_of(&root.path().join("state")), 0o700);
    assert_eq!(mode_of(&root.path().join("state").join("cflx")), 0o700);

    let text = std::fs::read_to_string(directory.join(name)).unwrap();
    assert_eq!(
        text,
        format!(
            "{{\"schema\":\"cflx.client.command-receipt\",\"version\":1,\
             \"receipt_id\":\"{RECEIPT_ID}\",\"command_id\":\"{A}\",\
             \"expected_instance_id\":\"{HI}\",\"issued_by\":\"{HO}\",\
             \"scope\":\"handle_received_only\",\"not_authoritative\":true,\
             \"note\":\"{RECEIPT_NOTE}\"}}\n"
        )
    );
    assert_eq!(text.len(), RECEIPT_FILE_LEN);
}

#[test]
fn a_value_that_is_not_an_owner_issued_id_is_never_written_anywhere() {
    let secret = "sk-live-SECRET-do-not-leak";
    let rows: Vec<(String, String, String)> = vec![
        (String::new(), HI.into(), HI.into()),
        (A.to_uppercase(), HI.into(), HI.into()),
        (A[..31].to_string(), HI.into(), HI.into()),
        (format!("{A}0"), HI.into(), HI.into()),
        ("../../../../escape".into(), HI.into(), HI.into()),
        (format!("{}/", &A[..31]), HI.into(), HI.into()),
        (secret.into(), HI.into(), HI.into()),
        (A.into(), "i-test".into(), HI.into()),
        (A.into(), HI.into(), secret.into()),
        (A.into(), HI.into(), format!("{}\n", &HI[..31])),
    ];
    for (command, expected, issued) in rows {
        let root = scratch();
        let directory = root.path().join("receipts");
        let sink = ReceiptSink::for_test(&directory);
        sink.publish(None, &command, &expected, &issued);
        assert_eq!(
            sink.outcomes(),
            vec![failure(Stage::Identity, Cause::NonRecordableIdentity)],
            "{command:?} {expected:?} {issued:?}"
        );
        assert!(snapshot(root.path()).is_empty(), "nothing was created");
        // Not a failed save, so not a warning: there was no handle to keep.
        assert!(sink.warnings().is_empty());
    }
}

#[test]
fn a_warning_is_one_fixed_line_with_no_path_id_or_owner_text() {
    let root = scratch();
    let directory = root.path().join("receipts");
    std::fs::write(&directory, "a file where the directory should be").unwrap();
    let sink = ReceiptSink::for_test(&directory);
    for _ in 0..5 {
        sink.publish(None, A, HI, HO);
    }
    assert_eq!(sink.outcomes().len(), 5, "every publication was attempted");
    let warnings = sink.warnings();
    assert_eq!(
        warnings.len(),
        1,
        "one warning per invocation, not per failure"
    );
    assert_eq!(
        warnings[0],
        "cflx client: warning: command handle receipt was not durably saved (stage=directory, \
         cause=not_directory); the command and its result are unaffected and nothing was resent, \
         but this command ID cannot be recovered from a receipt if this process ends before its \
         final output; further receipt warnings from this invocation are not shown"
    );
    for hidden in [A, HI, HO, root.path().to_str().unwrap(), "receipts\""] {
        assert!(!warnings[0].contains(hidden), "{hidden}");
    }
    assert!(!warnings[0].contains('\n'));
    assert_eq!(
        std::fs::read_to_string(&directory).unwrap(),
        "a file where the directory should be"
    );
}

// ── No clobber, no shared file ──────────────────────────────────────────────

#[test]
fn an_existing_receipt_name_is_never_replaced() {
    let root = scratch();
    let directory = root.path().join("receipts");
    let first = ReceiptSink::for_test(&directory).with_receipt_id(RECEIPT_ID);
    first.publish(None, A, HI, HI);
    let name = format!("receipt-v1-{RECEIPT_ID}.json");
    let original = std::fs::read(directory.join(&name)).unwrap();

    let second = ReceiptSink::for_test(&directory).with_receipt_id(RECEIPT_ID);
    second.publish(None, A2, HI, HO);
    assert_eq!(
        second.outcomes(),
        vec![failure(Stage::Publish, Cause::AlreadyExists)]
    );
    assert_eq!(std::fs::read(directory.join(&name)).unwrap(), original);
    // The loser's pending file is gone and the winner is still one receipt.
    assert_eq!(receipts_in(&directory), vec![handle(A, HI, HI)]);
}

#[test]
fn an_existing_pending_name_is_neither_opened_nor_removed() {
    let root = scratch();
    let directory = root.path().join("receipts");
    ReceiptSink::for_test(&directory).publish(None, A, HI, HI);
    let pending = directory.join(format!(".pending-{RECEIPT_ID}.tmp"));
    let elsewhere = root.path().join("elsewhere");
    std::fs::write(&elsewhere, "not ours").unwrap();
    // A symbolic link under the pending name must not be written through.
    std::os::unix::fs::symlink(&elsewhere, &pending).unwrap();

    let sink = ReceiptSink::for_test(&directory).with_receipt_id(RECEIPT_ID);
    sink.publish(None, A2, HI, HI);
    assert_eq!(
        sink.outcomes(),
        vec![failure(Stage::OpenPending, Cause::AlreadyExists)]
    );
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "not ours");
    assert!(std::fs::symlink_metadata(&pending)
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(!directory
        .join(format!("receipt-v1-{RECEIPT_ID}.json"))
        .exists());
}

#[test]
fn concurrent_publications_produce_independent_complete_files() {
    let root = scratch();
    let directory = root.path().join("state").join("receipts");
    let threads = 16;
    let each = 4;
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(threads));
    let workers: Vec<_> = (0..threads)
        .map(|thread| {
            let directory = directory.clone();
            let barrier = std::sync::Arc::clone(&barrier);
            std::thread::spawn(move || {
                // One sink per thread, as separate CLI and MCP calls have.
                let sink = ReceiptSink::for_test(&directory);
                barrier.wait();
                for index in 0..each {
                    let command = format!("{:016x}{:016x}", thread, index);
                    sink.publish(None, &command, HI, HO);
                }
                assert!(sink.outcomes().iter().all(Result::is_ok));
                assert!(sink.warnings().is_empty());
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    let mut expected: Vec<_> = (0..threads)
        .flat_map(|thread| {
            (0..each).map(move |index| handle(&format!("{:016x}{:016x}", thread, index), HI, HO))
        })
        .collect();
    expected.sort();
    assert_eq!(receipts_in(&directory), expected);
}

// ── Where a receipt may not go ──────────────────────────────────────────────

/// Publish into `directory` and require a refusal that changed nothing under
/// `tree`.
fn assert_refused(tree: &Path, repo_root: Option<&Path>, directory: &Path, cause: Cause) {
    let before = snapshot(tree);
    let sink = ReceiptSink::for_test(directory);
    sink.publish(repo_root, A, HI, HI);
    assert_eq!(
        sink.outcomes(),
        vec![failure(Stage::Directory, cause)],
        "{}",
        directory.display()
    );
    assert_eq!(sink.warnings().len(), 1);
    assert_eq!(snapshot(tree), before, "{} changed", directory.display());
}

#[test]
fn a_symbolic_link_in_any_component_is_refused() {
    let root = scratch();
    let real = root.path().join("real");
    std::fs::create_dir(&real).unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::create_dir(real.join("inner")).unwrap();
    std::os::unix::fs::symlink(&real, root.path().join("alias")).unwrap();
    std::os::unix::fs::symlink("missing", root.path().join("dangling")).unwrap();

    // The final component is a link to a directory that would be acceptable.
    assert_refused(
        root.path(),
        None,
        &root.path().join("alias"),
        Cause::SymlinkComponent,
    );
    // An intermediate component is a link.
    assert_refused(
        root.path(),
        None,
        &root.path().join("alias").join("inner").join("receipts"),
        Cause::SymlinkComponent,
    );
    // A dangling link is not "missing": nothing is created through or over it.
    assert_refused(
        root.path(),
        None,
        &root.path().join("dangling"),
        Cause::SymlinkComponent,
    );
    assert_refused(
        root.path(),
        None,
        &root.path().join("dangling").join("receipts"),
        Cause::SymlinkComponent,
    );
}

#[test]
fn a_repository_its_metadata_and_its_worktrees_are_refused_before_any_write() {
    let root = scratch();
    let repo = repository(root.path(), "target");
    let linked = root.path().join("linked");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            linked.to_str().unwrap(),
            "-b",
            "side",
        ],
    );
    let other = repository(root.path(), "secondary");
    let bare = root.path().join("bare.git");
    git(
        root.path(),
        &["init", "-q", "--bare", bare.to_str().unwrap()],
    );

    let inside = Cause::InsideRepository;
    let rows: Vec<(PathBuf, Cause)> = vec![
        (repo.clone(), inside),
        (repo.join("receipts"), inside),
        (repo.join("sub").join("deep").join("receipts"), inside),
        (repo.join("ignored").join("receipts"), inside),
        (repo.join(".git"), inside),
        (repo.join(".git").join("receipts"), inside),
        (
            repo.join(".git").join("worktrees").join("linked").join("r"),
            inside,
        ),
        (linked.clone(), inside),
        (linked.join("receipts"), inside),
        (other.join("receipts"), inside),
        (other.join(".git").join("info").join("receipts"), inside),
        (bare.clone(), Cause::InsideGitMetadata),
        (bare.join("receipts"), Cause::InsideGitMetadata),
        (
            bare.join("objects").join("receipts"),
            Cause::InsideGitMetadata,
        ),
    ];
    for (directory, cause) in &rows {
        // With the connection's repository named, and without it: the marker
        // checks do not depend on knowing which repository is the target.
        assert_refused(root.path(), Some(&repo), directory, *cause);
        assert_refused(root.path(), None, directory, *cause);
        assert_refused(root.path(), Some(&linked), directory, *cause);
    }

    // A directory beside the repositories is acceptable.
    let outside = root.path().join("state").join("receipts");
    let sink = ReceiptSink::for_test(&outside);
    sink.publish(Some(&repo), A, HI, HI);
    assert_eq!(receipts_in(&outside), vec![handle(A, HI, HI)]);
}

#[test]
fn a_linked_worktree_without_its_marker_is_still_refused_by_identity() {
    let root = scratch();
    let repo = repository(root.path(), "target");
    let linked = root.path().join("linked");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            linked.to_str().unwrap(),
            "-b",
            "side",
        ],
    );
    // The registration in the common directory still names this worktree.
    std::fs::remove_file(linked.join(".git")).unwrap();

    assert_refused(
        root.path(),
        Some(&repo),
        &linked.join("receipts"),
        Cause::InsideRepository,
    );
}

#[test]
fn an_existing_directory_with_other_access_is_refused_and_never_repaired() {
    if effective_uid() == 0 {
        return;
    }
    let root = scratch();
    for mode in [0o755, 0o750, 0o770, 0o701, 0o777] {
        let directory = root.path().join(format!("shared-{mode:o}"));
        std::fs::create_dir(&directory).unwrap();
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(mode)).unwrap();
        std::fs::write(directory.join("unrelated"), "keep").unwrap();
        assert_refused(root.path(), None, &directory, Cause::UnsafeMode);
        assert_eq!(mode_of(&directory), mode, "the mode is left as found");
    }

    // An ancestor anyone may write to, without the sticky bit, is unsafe.
    let open = root.path().join("open");
    std::fs::create_dir(&open).unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert_refused(root.path(), None, &open.join("receipts"), Cause::UnsafeMode);
    // With the sticky bit it is the ordinary shared-temporary arrangement.
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o1777)).unwrap();
    let sink = ReceiptSink::for_test(&open.join("receipts"));
    sink.publish(None, A, HI, HI);
    assert_eq!(receipts_in(&open.join("receipts")), vec![handle(A, HI, HI)]);
    assert_eq!(mode_of(&open), 0o1777);
}

#[test]
fn a_non_directory_where_a_directory_is_needed_is_refused() {
    let root = scratch();
    std::fs::write(root.path().join("file"), "x").unwrap();
    assert_refused(
        root.path(),
        None,
        &root.path().join("file"),
        Cause::NotDirectory,
    );
    assert_refused(
        root.path(),
        None,
        &root.path().join("file").join("receipts"),
        Cause::NotDirectory,
    );
}

/// A real permission refusal from the kernel, not a simulated one.
#[test]
fn a_directory_that_cannot_be_written_fails_the_receipt_only() {
    if effective_uid() == 0 {
        return;
    }
    let root = scratch();
    let directory = root.path().join("receipts");
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o500)).unwrap();
    let sink = ReceiptSink::for_test(&directory);
    sink.publish(None, A, HI, HI);
    assert_eq!(
        sink.outcomes(),
        vec![failure(Stage::OpenPending, Cause::PermissionDenied)]
    );
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
    assert_eq!(mode_of(&directory), 0o500);
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();

    // A parent that cannot be written: the directory cannot be created.
    let locked = root.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let sink = ReceiptSink::for_test(&locked.join("receipts"));
    sink.publish(None, A, HI, HI);
    assert_eq!(
        sink.outcomes(),
        vec![failure(Stage::CreateDirectory, Cause::PermissionDenied)]
    );
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
}

// ── Simulated I/O failures ──────────────────────────────────────────────────

const FAULT_STAGES: [Stage; 7] = [
    Stage::Directory,
    Stage::OpenPending,
    Stage::Write,
    Stage::SyncFile,
    Stage::Publish,
    Stage::UnlinkPending,
    Stage::SyncDirectory,
];

/// Names in `dir` that a reader would take for a complete receipt, and the
/// rest.
fn names_in(dir: &Path) -> (Vec<String>, Vec<String>) {
    let mut complete = Vec::new();
    let mut other = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries {
            let name = entry.unwrap().file_name().to_str().unwrap().to_string();
            if name.starts_with("receipt-v1-") && name.ends_with(".json") {
                complete.push(name);
            } else {
                other.push(name);
            }
        }
    }
    (complete, other)
}

#[test]
fn a_failure_before_publication_leaves_nothing_that_looks_like_a_receipt() {
    for stage in FAULT_STAGES {
        let root = scratch();
        let directory = root.path().join("receipts");
        let sink = ReceiptSink::for_test(&directory).failing_at(stage);
        sink.publish(None, A, HI, HI);
        assert_eq!(sink.outcomes(), vec![failure(stage, Cause::IoError)]);
        assert_eq!(
            sink.warnings(),
            vec![expected_warning(stage, Cause::IoError)],
            "{stage:?}: the whole line, not just a count"
        );
        let (complete, other) = names_in(&directory);
        match stage {
            // The name was published before the simulated failure: the file
            // is complete, and only the durability claim was withheld.
            Stage::UnlinkPending => {
                assert_eq!(complete.len(), 1);
                assert_eq!(other.len(), 1, "the pending name was not removed");
            }
            Stage::SyncDirectory => {
                assert_eq!(complete.len(), 1);
                assert!(other.is_empty());
            }
            _ => {
                assert!(complete.is_empty(), "{stage:?}: {complete:?}");
                assert!(other.is_empty(), "{stage:?}: {other:?}");
            }
        }
        for name in complete {
            let text = std::fs::read_to_string(directory.join(name)).unwrap();
            assert_eq!(text.len(), RECEIPT_FILE_LEN, "a visible receipt is whole");
        }
    }
}

// ── The warning vocabulary, written out independently ───────────────────────
//
// The tables below are typed by hand from the published contract, not derived
// from `Stage::as_str` or `Cause::as_str`: a token that changes, grows a
// newline, or swallows neighbouring source text fails here by exact
// comparison. The two `*_row` functions have no wildcard arm, so a new variant
// does not compile until it has a row.

/// Each stage, its token, and whether a complete receipt is already visible
/// when a publication stops there.
const STAGE_ROWS: [(Stage, &str, bool); 10] = [
    (Stage::Identity, "identity", false),
    (Stage::Configuration, "configuration", false),
    (Stage::Directory, "directory", false),
    (Stage::CreateDirectory, "create_directory", false),
    (Stage::OpenPending, "open_pending", false),
    (Stage::Write, "write", false),
    (Stage::SyncFile, "sync_file", false),
    (Stage::Publish, "publish", false),
    (Stage::UnlinkPending, "unlink_pending", true),
    (Stage::SyncDirectory, "sync_directory", true),
];

const CAUSE_ROWS: [(Cause, &str); 20] = [
    (Cause::NonRecordableIdentity, "non_recordable_identity"),
    (Cause::InvalidOverride, "invalid_override"),
    (Cause::InvalidStateHome, "invalid_state_home"),
    (Cause::NoHome, "no_home"),
    (Cause::DotComponent, "dot_component"),
    (Cause::PathTooLong, "path_too_long"),
    (Cause::SymlinkComponent, "symlink_component"),
    (Cause::NotDirectory, "not_directory"),
    (Cause::InsideRepository, "inside_repository"),
    (Cause::InsideGitMetadata, "inside_git_metadata"),
    (Cause::UnsafeOwner, "unsafe_owner"),
    (Cause::UnsafeMode, "unsafe_mode"),
    (Cause::UnsafeFile, "unsafe_file"),
    (Cause::AlreadyExists, "already_exists"),
    (Cause::PermissionDenied, "permission_denied"),
    (Cause::StorageFull, "storage_full"),
    (Cause::ReadOnly, "read_only"),
    (Cause::NotFound, "not_found"),
    (Cause::IoError, "io_error"),
    (Cause::Other, "other"),
];

fn stage_row(stage: Stage) -> usize {
    match stage {
        Stage::Identity => 0,
        Stage::Configuration => 1,
        Stage::Directory => 2,
        Stage::CreateDirectory => 3,
        Stage::OpenPending => 4,
        Stage::Write => 5,
        Stage::SyncFile => 6,
        Stage::Publish => 7,
        Stage::UnlinkPending => 8,
        Stage::SyncDirectory => 9,
    }
}

fn cause_row(cause: Cause) -> usize {
    match cause {
        Cause::NonRecordableIdentity => 0,
        Cause::InvalidOverride => 1,
        Cause::InvalidStateHome => 2,
        Cause::NoHome => 3,
        Cause::DotComponent => 4,
        Cause::PathTooLong => 5,
        Cause::SymlinkComponent => 6,
        Cause::NotDirectory => 7,
        Cause::InsideRepository => 8,
        Cause::InsideGitMetadata => 9,
        Cause::UnsafeOwner => 10,
        Cause::UnsafeMode => 11,
        Cause::UnsafeFile => 12,
        Cause::AlreadyExists => 13,
        Cause::PermissionDenied => 14,
        Cause::StorageFull => 15,
        Cause::ReadOnly => 16,
        Cause::NotFound => 17,
        Cause::IoError => 18,
        Cause::Other => 19,
    }
}

/// The longest warning line the contract allows, in bytes.
const WARNING_MAX_BYTES: usize = 360;
/// The longest stage or cause token, in bytes.
const TOKEN_MAX_BYTES: usize = 24;

/// The whole expected line for one stage and cause, from literals only.
fn expected_warning(stage: Stage, cause: Cause) -> String {
    let (_, stage_word, visible) = STAGE_ROWS[stage_row(stage)];
    let (_, cause_word) = CAUSE_ROWS[cause_row(cause)];
    let consequence = if visible {
        "a complete receipt is visible and its durability is not confirmed"
    } else {
        "this command ID cannot be recovered from a receipt if this process ends before its \
         final output"
    };
    format!(
        "cflx client: warning: command handle receipt was not durably saved \
         (stage={stage_word}, cause={cause_word}); the command and its result are unaffected \
         and nothing was resent, but {consequence}; further receipt warnings from this \
         invocation are not shown"
    )
}

/// The shape every warning must have, checked without the tables: one line of
/// printable ASCII, bounded, with exactly two lowercase tokens in fixed text.
fn assert_closed_line(line: &str) {
    assert!(line.len() <= WARNING_MAX_BYTES, "{} bytes", line.len());
    assert!(
        line.bytes().all(|byte| (0x20..0x7f).contains(&byte)),
        "not one line of printable ASCII: {line:?}"
    );
    let rest = line
        .strip_prefix("cflx client: warning: command handle receipt was not durably saved (stage=")
        .unwrap_or_else(|| panic!("{line:?}"));
    let (stage_word, rest) = rest.split_once(", cause=").expect("a cause");
    let (cause_word, rest) = rest.split_once("); ").expect("the closing parenthesis");
    for word in [stage_word, cause_word] {
        assert!(
            !word.is_empty() && word.len() <= TOKEN_MAX_BYTES,
            "{word:?}"
        );
        assert!(
            word.bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_'),
            "not a closed token: {word:?}"
        );
    }
    assert!(
        rest == "the command and its result are unaffected and nothing was resent, but this \
                 command ID cannot be recovered from a receipt if this process ends before its \
                 final output; further receipt warnings from this invocation are not shown"
            || rest
                == "the command and its result are unaffected and nothing was resent, but a \
                    complete receipt is visible and its durability is not confirmed; further \
                    receipt warnings from this invocation are not shown",
        "{rest:?}"
    );
}

#[test]
fn every_stage_and_cause_pair_renders_one_closed_bounded_line() {
    for (index, (stage, _, _)) in STAGE_ROWS.iter().enumerate() {
        assert_eq!(stage_row(*stage), index, "{stage:?} is in its own row");
    }
    for (index, (cause, _)) in CAUSE_ROWS.iter().enumerate() {
        assert_eq!(cause_row(*cause), index, "{cause:?} is in its own row");
    }
    let mut words: Vec<&str> = STAGE_ROWS.iter().map(|row| row.1).collect();
    words.sort_unstable();
    words.dedup();
    assert_eq!(words.len(), STAGE_ROWS.len(), "stage tokens are distinct");
    let mut words: Vec<&str> = CAUSE_ROWS.iter().map(|row| row.1).collect();
    words.sort_unstable();
    words.dedup();
    assert_eq!(words.len(), CAUSE_ROWS.len(), "cause tokens are distinct");

    let mut pairs = 0;
    let mut longest = 0;
    for (stage, _, _) in STAGE_ROWS {
        for (cause, _) in CAUSE_ROWS {
            let line = ReceiptFailure::new(stage, cause).warning();
            assert_eq!(line, expected_warning(stage, cause), "{stage:?} {cause:?}");
            assert_closed_line(&line);
            longest = longest.max(line.len());
            pairs += 1;
        }
    }
    assert_eq!(pairs, 200, "every stage with every cause");
    assert_eq!(
        longest, 350,
        "the longest line: create_directory with non_recordable_identity"
    );
}

#[test]
fn every_operating_system_error_maps_to_one_closed_cause() {
    let rows: [(i32, Cause); 16] = [
        (libc::EACCES, Cause::PermissionDenied),
        (libc::EPERM, Cause::PermissionDenied),
        (libc::ENOSPC, Cause::StorageFull),
        (libc::EDQUOT, Cause::StorageFull),
        (libc::EROFS, Cause::ReadOnly),
        (libc::EEXIST, Cause::AlreadyExists),
        (libc::ENOENT, Cause::NotFound),
        (libc::ELOOP, Cause::SymlinkComponent),
        (libc::ENOTDIR, Cause::NotDirectory),
        (libc::EIO, Cause::IoError),
        (libc::EINVAL, Cause::Other),
        (libc::EBADF, Cause::Other),
        (libc::EMFILE, Cause::Other),
        (libc::ENAMETOOLONG, Cause::Other),
        (libc::EINTR, Cause::Other),
        (libc::ENOTEMPTY, Cause::Other),
    ];
    let mut lines = 0;
    for (errno, cause) in rows {
        let error = io::Error::from_raw_os_error(errno);
        assert_eq!(Cause::of(&error), cause, "errno {errno}");
        for (stage, _, _) in STAGE_ROWS {
            let line = ReceiptFailure::io(stage, &error).warning();
            assert_eq!(
                line,
                expected_warning(stage, cause),
                "errno {errno} {stage:?}"
            );
            assert_closed_line(&line);
            // The operating system's own text never reaches the line.
            assert!(!line.contains(&error.to_string()), "errno {errno}");
            assert!(!line.contains("os error"), "errno {errno}");
            lines += 1;
        }
    }
    assert_eq!(lines, 160);
    // An error with no errno at all is still one closed word.
    let synthetic = io::Error::other("free text\nwith a newline and /a/path");
    assert_eq!(Cause::of(&synthetic), Cause::Other);
    assert_closed_line(&ReceiptFailure::io(Stage::Write, &synthetic).warning());
}

// ── Every parent is synced on every publication; a failed sync is reported ──

fn identity_of(path: &Path) -> (u64, u64) {
    let meta = std::fs::symlink_metadata(path).unwrap();
    (meta.dev(), meta.ino())
}

/// Every directory that holds an entry on the way to `directory`: `/` first,
/// the receipt directory's parent last. One publication syncs exactly these.
fn parents_of(directory: &Path) -> Vec<(u64, u64)> {
    let mut parents: Vec<_> = directory.ancestors().skip(1).map(identity_of).collect();
    parents.reverse();
    parents
}

/// This records that each parent's sync was *reached*, in order, on the right
/// directory. That the kernel was really asked is shown by the process rows
/// and by a system-call trace outside this repository, and survival of power
/// loss by nothing here.
#[test]
fn every_created_component_has_its_parent_synced_before_success() {
    let root = scratch();
    let chain = ["a", "b", "c", "receipts"];
    let mut directory = root.path().to_path_buf();
    for name in chain {
        directory.push(name);
    }
    let sink = ReceiptSink::for_test(&directory);
    sink.publish(None, A, HI, HO);
    assert_eq!(sink.outcomes().len(), 1);
    assert!(sink.outcomes()[0].is_ok(), "{:?}", sink.outcomes());
    assert!(sink.warnings().is_empty());

    let mut parent = root.path().to_path_buf();
    for name in chain {
        parent.push(name);
        assert_eq!(mode_of(&parent), 0o700, "{name} is created private");
    }
    // Not only the parents of what was created: the directories above the
    // scratch root were there all along, and each is synced too.
    let parents = parents_of(&directory);
    assert!(parents.len() > chain.len());
    assert_eq!(parents[0], identity_of(Path::new("/")));
    assert_eq!(
        parents[parents.len() - chain.len()],
        identity_of(root.path())
    );
    assert_eq!(
        sink.parent_syncs(),
        parents,
        "one sync per entry on the path"
    );

    // Nothing was missing the second time, and every parent is synced again:
    // that a directory exists says nothing about whether its entry was synced.
    sink.publish(None, A2, HI, HO);
    assert!(sink.outcomes()[1].is_ok(), "{:?}", sink.outcomes());
    assert_eq!(sink.parent_syncs(), [parents.clone(), parents].concat());
    assert_eq!(receipts_in(&directory).len(), 2);

    // The same for a path this sink never created any part of — as left by
    // another publication that was killed, or is still busy, before its sync.
    let existing = root.path().join("left").join("existing");
    make_dir(existing.parent().unwrap(), 0o700);
    make_dir(&existing, 0o700);
    let sink = ReceiptSink::for_test(&existing);
    sink.publish(None, A, HI, HO);
    assert!(sink.outcomes()[0].is_ok());
    assert_eq!(sink.parent_syncs(), parents_of(&existing));
}

#[test]
fn a_failed_parent_sync_stops_the_publication_and_says_so() {
    let chain = ["a", "b", "c", "receipts"];
    // One parent per component of the receipt path, `/` being the first;
    // `above` of them are above the first level of the chain.
    let above = scratch().path().components().count() - 1;
    let depth = above + chain.len();
    // Every parent in turn, `/` included, with the chain missing beforehand
    // and with all of it already there.
    for (failing, existing) in (0..depth).flat_map(|failing| [(failing, false), (failing, true)]) {
        let row = format!("sync {failing}, existing {existing}");
        let root = scratch();
        let mut directory = root.path().to_path_buf();
        for name in chain {
            directory.push(name);
            if existing {
                make_dir(&directory, 0o700);
            }
        }
        let sink = ReceiptSink::for_test(&directory).failing_parent_sync(failing);
        sink.publish(None, A, HI, HO);
        assert_eq!(
            sink.outcomes(),
            vec![failure(Stage::CreateDirectory, Cause::IoError)],
            "{row}"
        );
        assert_eq!(
            sink.warnings(),
            vec![expected_warning(Stage::CreateDirectory, Cause::IoError)]
        );
        assert_eq!(
            sink.parent_syncs().len(),
            failing + 1,
            "{row}: it stopped there"
        );

        // What is left is exactly the directories made before the failed
        // sync, private and empty — the one whose own entry did not sync
        // included, because nothing is removed — and nothing deeper was ever
        // made. This is not "the filesystem is unchanged".
        let mut path = root.path().to_path_buf();
        let mut made = 0;
        for (level, name) in chain.iter().enumerate() {
            path.push(name);
            // The sync of this level's parent is number `above + level`.
            let reached = existing || above + level <= failing;
            assert_eq!(path.exists(), reached, "{row}: {name}");
            if reached {
                assert_eq!(mode_of(&path), 0o700, "{row}: {name}");
                made += 1;
            }
        }
        let left: Vec<_> = snapshot(root.path()).into_keys().collect();
        assert_eq!(left.len(), made, "{row}: {left:?}");

        // The next publication starts over and syncs every parent again.
        sink.publish(None, A2, HI, HO);
        assert!(sink.outcomes()[1].is_ok(), "{:?}", sink.outcomes());
        assert_eq!(parents_of(&directory).len(), depth);
        assert_eq!(sink.parent_syncs().len(), failing + 1 + depth, "{row}");
        assert_eq!(receipts_in(&directory), vec![handle(A2, HI, HO)]);
        assert_eq!(sink.warnings().len(), 1, "still one warning");
    }
}

// ── Ancestors another user could rearrange ──────────────────────────────────

#[test]
fn a_group_or_other_writable_ancestor_is_refused_with_nothing_written_below() {
    if effective_uid() == 0 {
        return;
    }
    let root = scratch();
    for mode in [
        0o770, 0o775, 0o720, 0o730, 0o702, 0o757, 0o777, 0o2775, 0o2770,
    ] {
        let shared = root.path().join(format!("shared-{mode:o}"));
        make_dir(&shared, mode);
        // Directly below it, several levels below it, and through a private
        // directory of ours that already sits inside it.
        make_dir(&shared.join("mine"), 0o700);
        for directory in [
            shared.join("receipts"),
            shared.join("x").join("y").join("receipts"),
            shared.join("mine").join("receipts"),
        ] {
            assert_refused(root.path(), None, &directory, Cause::UnsafeMode);
        }
        assert_eq!(mode_of(&shared), mode, "the mode is left as found");
        assert_eq!(
            std::fs::read_dir(&shared).unwrap().count(),
            1,
            "{mode:o}: only the directory that was already there"
        );
        assert_eq!(std::fs::read_dir(shared.join("mine")).unwrap().count(), 0);
    }

    // Sticky, only an entry's owner may rename it: the shared-temporary case.
    for mode in [0o1770, 0o1775, 0o1777] {
        let shared = root.path().join(format!("sticky-{mode:o}"));
        make_dir(&shared, mode);
        let directory = shared.join("mine").join("receipts");
        let sink = ReceiptSink::for_test(&directory);
        sink.publish(None, A, HI, HI);
        assert_eq!(receipts_in(&directory), vec![handle(A, HI, HI)], "{mode:o}");
        assert_eq!(mode_of(&shared), mode);
    }

    // No group or other write bit at all: the ordinary home directory shapes.
    for mode in [0o700, 0o750, 0o755, 0o711] {
        let plain = root.path().join(format!("plain-{mode:o}"));
        make_dir(&plain, mode);
        let directory = plain.join("receipts");
        let sink = ReceiptSink::for_test(&directory);
        sink.publish(None, A, HI, HI);
        assert_eq!(receipts_in(&directory), vec![handle(A, HI, HI)], "{mode:o}");
    }
}

/// A receipt directory owned by someone else is refused whatever its mode.
/// An *ancestor* owned by another unprivileged user cannot be arranged
/// without a second account, so that row is not claimed here.
#[test]
fn a_receipt_directory_owned_by_another_user_is_refused() {
    let foreign = Path::new("/usr");
    let Ok(meta) = std::fs::symlink_metadata(foreign) else {
        return;
    };
    if effective_uid() == 0 || meta.uid() != 0 || !meta.is_dir() {
        return;
    }
    let sink = ReceiptSink::for_test(foreign);
    sink.publish(None, A, HI, HI);
    assert_eq!(
        sink.outcomes(),
        vec![failure(Stage::Directory, Cause::UnsafeOwner)]
    );
    assert_eq!(
        sink.warnings(),
        vec![expected_warning(Stage::Directory, Cause::UnsafeOwner)]
    );
}

// ── The window between "missing" and "created" ──────────────────────────────

/// What appears under the awaited name inside the window.
#[derive(Debug, Clone, Copy)]
enum Intruder {
    Directory(u32),
    Symlink,
    File,
}

/// A sink whose walk finds `victim` missing and then, before it can create
/// it, finds `intruder` there instead. Not a sleep and not a second thread:
/// the action runs on the walk's own thread at the one point where the race
/// exists, so `mkdirat` deterministically reports that the name exists.
fn raced(directory: &Path, victim: &'static str, intruder: Intruder, bait: &Path) -> ReceiptSink {
    let bait = CString::new(bait.as_os_str().as_bytes()).unwrap();
    ReceiptSink::for_test(directory).at_missing_component(move |parent, name| {
        if name.to_bytes() != victim.as_bytes() {
            return;
        }
        // SAFETY: `name` and `bait` are NUL-terminated and outlive the calls;
        // `parent` is the walk's open descriptor.
        let made = unsafe {
            match intruder {
                Intruder::Directory(mode) => {
                    let made = libc::mkdirat(parent, name.as_ptr(), 0o700);
                    // Exactly `mode`, whatever the umask: on the new entry,
                    // which this test owns.
                    libc::fchmodat(parent, name.as_ptr(), mode as libc::mode_t, 0);
                    made
                }
                Intruder::Symlink => libc::symlinkat(bait.as_ptr(), parent, name.as_ptr()),
                Intruder::File => {
                    let fd = libc::openat(
                        parent,
                        name.as_ptr(),
                        libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
                        0o600 as libc::c_uint,
                    );
                    if fd >= 0 {
                        libc::close(fd);
                    }
                    fd.min(0)
                }
            }
        };
        assert_eq!(made, 0, "the intruder got there first");
    })
}

#[test]
fn a_component_that_appears_while_being_created_is_checked_like_any_other() {
    if effective_uid() == 0 {
        return;
    }
    let refused = [
        // An intermediate component nobody should trust.
        ("mid", Intruder::Directory(0o777), Cause::UnsafeMode),
        ("mid", Intruder::Directory(0o775), Cause::UnsafeMode),
        ("mid", Intruder::Directory(0o770), Cause::UnsafeMode),
        ("mid", Intruder::Directory(0o720), Cause::UnsafeMode),
        ("mid", Intruder::Symlink, Cause::SymlinkComponent),
        ("mid", Intruder::File, Cause::NotDirectory),
        // The receipt directory itself.
        ("receipts", Intruder::Directory(0o777), Cause::UnsafeMode),
        ("receipts", Intruder::Directory(0o755), Cause::UnsafeMode),
        ("receipts", Intruder::Directory(0o750), Cause::UnsafeMode),
        ("receipts", Intruder::Directory(0o701), Cause::UnsafeMode),
        ("receipts", Intruder::Symlink, Cause::SymlinkComponent),
        ("receipts", Intruder::File, Cause::NotDirectory),
    ];
    for (victim, intruder, cause) in refused {
        let row = format!("{victim} {intruder:?}");
        let root = scratch();
        let bait = root.path().join("bait");
        make_dir(&bait, 0o700);
        let base = root.path().join("base");
        make_dir(&base, 0o700);
        let directory = base.join("mid").join("receipts");
        let sink = raced(&directory, victim, intruder, &bait);
        sink.publish(None, A, HI, HO);

        assert_eq!(
            sink.outcomes(),
            vec![failure(Stage::Directory, cause)],
            "{row}"
        );
        assert_eq!(
            sink.warnings(),
            vec![expected_warning(Stage::Directory, cause)],
            "{row}"
        );
        // Nothing was written in or below what appeared, and nothing went
        // through the link.
        assert_eq!(std::fs::read_dir(&bait).unwrap().count(), 0, "{row}");
        let raced_path = if victim == "mid" {
            base.join("mid")
        } else {
            directory.clone()
        };
        let meta = std::fs::symlink_metadata(&raced_path).unwrap();
        match intruder {
            Intruder::Directory(mode) => {
                assert_eq!(meta.mode() & 0o7777, mode, "{row}: never repaired");
                assert_eq!(std::fs::read_dir(&raced_path).unwrap().count(), 0, "{row}");
            }
            Intruder::Symlink => assert!(meta.file_type().is_symlink(), "{row}"),
            Intruder::File => assert_eq!(meta.len(), 0, "{row}"),
        }
        // The directories above were synced as the walk passed them. The
        // parent in which the refused name appeared was not: a parent is
        // synced only for a component that passed its checks.
        let mut passed = parents_of(&raced_path);
        assert_eq!(
            passed.pop(),
            Some(identity_of(raced_path.parent().unwrap()))
        );
        assert_eq!(sink.parent_syncs(), passed, "{row}");
    }

    // A private directory of ours that appears first is the ordinary case of
    // two publications starting together: used, after the same checks.
    for victim in ["mid", "receipts"] {
        let root = scratch();
        let bait = root.path().join("bait");
        let directory = root.path().join("mid").join("receipts");
        let sink = raced(&directory, victim, Intruder::Directory(0o700), &bait);
        sink.publish(None, A, HI, HO);
        assert!(
            sink.outcomes()[0].is_ok(),
            "{victim}: {:?}",
            sink.outcomes()
        );
        assert!(sink.warnings().is_empty());
        assert_eq!(receipts_in(&directory), vec![handle(A, HI, HO)]);
        assert_eq!(
            sink.parent_syncs(),
            parents_of(&directory),
            "{victim}: a parent is synced whoever created the entry"
        );
    }

    // A directory someone else created is not ours to remove when the sync
    // of its parent then fails; nothing is, and nothing deeper is made.
    let root = scratch();
    let directory = root.path().join("mid").join("receipts");
    let sink = raced(&directory, "mid", Intruder::Directory(0o700), root.path())
        .failing_parent_sync(parents_of(root.path()).len());
    sink.publish(None, A, HI, HO);
    assert_eq!(
        sink.outcomes(),
        vec![failure(Stage::CreateDirectory, Cause::IoError)]
    );
    assert!(root.path().join("mid").is_dir(), "left alone");
    assert!(!directory.exists());
}

// ── The hook, through the unchanged callers ─────────────────────────────────

fn record(
    status: u16,
    command_id: &str,
    instance: &str,
    command_type: &str,
    state: CommandState,
    code: Option<ErrorCode>,
    revision: Option<u64>,
) -> Reply {
    Reply::Respond(
        status,
        record_with(
            command_id,
            instance,
            command_type,
            state,
            code,
            revision,
            None,
        ),
    )
}

fn stale(command_id: &str, command_type: &str) -> Reply {
    record(
        409,
        command_id,
        HI,
        command_type,
        CommandState::Failed,
        Some(ErrorCode::StaleRevision),
        None,
    )
}

fn succeeded(command_id: &str, command_type: &str) -> Reply {
    record(
        200,
        command_id,
        HI,
        command_type,
        CommandState::Succeeded,
        None,
        Some(2),
    )
}

fn still_running(command_id: &str, command_type: &str) -> Reply {
    record(
        202,
        command_id,
        HI,
        command_type,
        CommandState::Running,
        None,
        None,
    )
}

/// What one invocation produced, for comparison between sinks.
#[derive(Debug, Clone, PartialEq)]
struct Output {
    /// The default result line.
    rendered: String,
    exit: i32,
    /// The opt-in `command_evidence` projection.
    evidence: String,
    /// The request trace; consecutive repeats of one poll are folded so a
    /// deadline row compares equal whatever its poll count was.
    trace: Vec<String>,
}

struct Run {
    output: Output,
    outcomes: Vec<Result<String, ReceiptFailure>>,
    warnings: Vec<String>,
    posts: usize,
}

fn output_of(
    report: &crate::client::control::ControlReport,
    captured: &[Captured],
    timing_free: bool,
) -> Output {
    let mut rendered_trace = trace(captured);
    rendered_trace.dedup();
    Output {
        rendered: report.envelope.to_json_line(),
        exit: report.envelope.exit_code(),
        evidence: if timing_free {
            serde_json::to_string(&report.evidence()).unwrap()
        } else {
            String::new()
        },
        trace: rendered_trace,
    }
}

fn run_of(
    connection: &crate::client::session::Connection,
    report: &crate::client::control::ControlReport,
    captured: &[Captured],
    timing_free: bool,
) -> Run {
    Run {
        output: output_of(report, captured, timing_free),
        outcomes: connection.receipts_for_test().outcomes(),
        warnings: connection.receipts_for_test().warnings(),
        posts: posts(captured).len(),
    }
}

/// One caller family and its scripted owner.
#[derive(Clone)]
struct Case {
    owner: Owner,
    call: Call,
    bounds: SettlementBounds,
    /// Whether the request count is independent of poll timing.
    timing_free: bool,
}

#[derive(Clone)]
enum Call {
    Control(Action, Vec<&'static str>),
    RefreshApply,
    RefreshPreview,
}

fn generous() -> SettlementBounds {
    SettlementBounds {
        ordinary: Duration::from_secs(20),
        refresh: Duration::from_secs(20),
    }
}

impl Case {
    fn control(owner: Owner, action: Action, targets: &[&'static str]) -> Self {
        Self {
            owner,
            call: Call::Control(action, targets.to_vec()),
            bounds: generous(),
            timing_free: true,
        }
    }

    fn refresh(owner: Owner) -> Self {
        Self {
            owner,
            call: Call::RefreshApply,
            bounds: generous(),
            timing_free: true,
        }
    }

    fn at_deadline(mut self) -> Self {
        self.bounds = short_bounds();
        self.timing_free = false;
        self
    }

    async fn run(&self, sink: ReceiptSink) -> Run {
        let peer = Peer::start(self.owner.clone().script());
        let connection = peer.connection().with_receipts_for_test(sink);
        let report = match &self.call {
            Call::Control(action, targets) => {
                let targets: Vec<String> = targets.iter().map(|id| id.to_string()).collect();
                guarded(run_reported(&connection, *action, &targets, self.bounds)).await
            }
            Call::RefreshApply => {
                guarded(refresh::run_reported(
                    &connection,
                    "alpha",
                    "develop",
                    refresh::Form::Apply {
                        expected_source: "a".repeat(40),
                        expected_head: "b".repeat(40),
                    },
                    self.bounds,
                ))
                .await
            }
            Call::RefreshPreview => {
                guarded(refresh::run_reported(
                    &connection,
                    "alpha",
                    "develop",
                    refresh::Form::Preview,
                    self.bounds,
                ))
                .await
            }
        };
        let captured = peer.finish().await;
        run_of(&connection, &report, &captured, self.timing_free)
    }

    /// Run with receipts on and compare with a run that publishes nothing.
    ///
    /// Returns the receipts written and the unchanged output.
    async fn check(&self, row: &str, expected: &[(String, String, String)]) -> Output {
        let baseline = self.run(ReceiptSink::discard_for_test()).await;
        let root = scratch();
        let directory = root.path().join("state").join("receipts");
        let with = self.run(ReceiptSink::for_test(&directory)).await;

        assert_eq!(with.output, baseline.output, "{row}: output and requests");
        assert!(with.warnings.is_empty(), "{row}: {:?}", with.warnings);
        assert!(with.outcomes.iter().all(Result::is_ok), "{row}");
        if expected.is_empty() {
            assert!(with.outcomes.is_empty(), "{row}: nothing was published");
            assert!(
                snapshot(root.path()).is_empty(),
                "{row}: not even the directory was created"
            );
        } else {
            let mut sorted = expected.to_vec();
            sorted.sort();
            assert_eq!(receipts_in(&directory), sorted, "{row}: receipts");
            assert_eq!(with.outcomes.len(), expected.len(), "{row}");
        }
        assert!(
            with.outcomes.len() <= with.posts,
            "{row}: never more receipts than POSTs"
        );
        baseline.output
    }
}

fn lifecycle_passes(count: usize) -> Vec<Obs> {
    (0..count).map(|_| Obs::lifecycle().on(HI)).collect()
}

/// The admitted-stale exhaustion of each family: every attempt was admitted
/// under its own ID, and the unchanged result names none of them.
#[tokio::test]
async fn every_family_keeps_the_handles_its_stale_exhaustion_drops() {
    let single = || Obs::single().on(HI);
    let marks = || Obs::marks(&["alpha"]).on(HI);
    let refresh = || Obs::refresh().on(HI);
    let cases = [
        (
            "lifecycle start",
            Case::control(
                Owner::new(
                    lifecycle_passes(3),
                    vec![stale(A, "start"), stale(A2, "start"), stale(A3, "start")],
                ),
                Action::Start,
                &[],
            ),
        ),
        (
            "lifecycle stop",
            Case::control(
                Owner::new(
                    lifecycle_passes(3),
                    vec![stale(A, "stop"), stale(A2, "stop"), stale(A3, "stop")],
                ),
                Action::Stop,
                &[],
            ),
        ),
        (
            "target lifecycle",
            Case::control(
                Owner::new(
                    vec![single(), single(), single()],
                    vec![
                        stale(A, "force_stop_change"),
                        stale(A2, "force_stop_change"),
                        stale(A3, "force_stop_change"),
                    ],
                ),
                Action::ForceStopChange,
                &["alpha"],
            ),
        ),
        (
            "mark",
            Case::control(
                Owner::new(
                    vec![marks(), marks(), marks()],
                    vec![
                        stale(A, "set_execution_mark"),
                        stale(A2, "set_execution_mark"),
                        stale(A3, "set_execution_mark"),
                    ],
                ),
                Action::Mark,
                &["alpha"],
            ),
        ),
        (
            "unmark",
            Case::control(
                Owner::new(
                    vec![
                        marks().marked("alpha"),
                        marks().marked("alpha"),
                        marks().marked("alpha"),
                    ],
                    vec![
                        stale(A, "set_execution_mark"),
                        stale(A2, "set_execution_mark"),
                        stale(A3, "set_execution_mark"),
                    ],
                ),
                Action::Unmark,
                &["alpha"],
            ),
        ),
        (
            "refresh apply",
            Case::refresh(Owner::new(
                vec![refresh(), refresh(), refresh()],
                vec![
                    stale(A, "refresh_proposal"),
                    stale(A2, "refresh_proposal"),
                    stale(A3, "refresh_proposal"),
                ],
            )),
        ),
    ];
    for (row, case) in cases {
        let baseline = case.run(ReceiptSink::discard_for_test()).await;
        let admitted = baseline.posts;
        assert!(admitted >= 1, "{row}: at least one command was admitted");
        let ids = [A, A2, A3];
        let expected: Vec<_> = ids[..admitted]
            .iter()
            .map(|id| handle(id, HI, HI))
            .collect();
        let output = case.check(row, &expected).await;
        // The legacy line is unchanged, and it is the receipts — not that
        // line — that still hold every admitted ID.
        let named = ids[..admitted]
            .iter()
            .filter(|id| output.rendered.contains(**id))
            .count();
        assert!(
            named < admitted,
            "{row}: the default result drops an admitted ID: {}",
            output.rendered
        );
    }
}

#[tokio::test]
async fn later_observation_and_restart_exits_leave_the_original_handle() {
    // The owner is replaced between the admitted stale failure and the
    // re-observation.
    Case::control(
        Owner::new(
            vec![Obs::lifecycle().on(HI), Obs::lifecycle().on(HO)],
            vec![stale(A, "start")],
        ),
        Action::Start,
        &[],
    )
    .check("restart at re-observation", &[handle(A, HI, HI)])
    .await;

    // The re-observation itself fails.
    Case::control(
        Owner::new(
            vec![
                Obs::lifecycle().on(HI),
                Obs::lifecycle().on(HI).failing_state(),
            ],
            vec![stale(A, "start")],
        ),
        Action::Start,
        &[],
    )
    .check("re-observation failure", &[handle(A, HI, HI)])
    .await;

    // Another incarnation answers the POST itself: the receipt names both the
    // incarnation that was expected and the one that issued the ID.
    let output = Case::control(
        Owner::new(
            vec![Obs::lifecycle().on(HI)],
            vec![record(
                202,
                A,
                HO,
                "start",
                CommandState::Running,
                None,
                None,
            )],
        ),
        Action::Start,
        &[],
    )
    .check("restart in the POST record", &[handle(A, HI, HO)])
    .await;
    assert!(
        output.rendered.contains("owner_restarted"),
        "{}",
        output.rendered
    );

    // Still running at the deadline, for the target-scoped and refresh
    // callers.
    Case::control(
        Owner::new(
            vec![Obs::single().on(HI)],
            vec![still_running(A, "force_stop_change")],
        )
        .get(A, vec![readback(still_running(A, "force_stop_change"))])
        .repeating(),
        Action::ForceStopChange,
        &["alpha"],
    )
    .at_deadline()
    .check("target running at deadline", &[handle(A, HI, HI)])
    .await;
    Case::refresh(
        Owner::new(
            vec![Obs::refresh().on(HI)],
            vec![still_running(A, "refresh_proposal")],
        )
        .get(A, vec![readback(still_running(A, "refresh_proposal"))])
        .repeating(),
    )
    .at_deadline()
    .check("refresh running at deadline", &[handle(A, HI, HI)])
    .await;

    // The record cannot be read back at all.
    Case::control(
        Owner::new(
            vec![Obs::lifecycle().on(HI)],
            vec![still_running(A, "stop")],
        )
        .get(A, vec![Reply::Drop]),
        Action::Stop,
        &[],
    )
    .check("readback transport loss", &[handle(A, HI, HI)])
    .await;
}

#[tokio::test]
async fn only_the_post_record_is_kept_never_a_readback_replacement() {
    // A same-incarnation readback names another command, settled.
    let output = Case::control(
        Owner::new(
            vec![Obs::lifecycle().on(HI)],
            vec![still_running(A, "start")],
        )
        .get(A, vec![readback(succeeded(FOREIGN, "start"))]),
        Action::Start,
        &[],
    )
    .check("foreign readback", &[handle(A, HI, HI)])
    .await;
    assert!(
        !output.rendered.contains("\"ok\":true"),
        "{}",
        output.rendered
    );

    // A readback from another incarnation, naming another command.
    Case::control(
        Owner::new(
            vec![Obs::lifecycle().on(HI)],
            vec![still_running(A, "start")],
        )
        .get(
            A,
            vec![readback(record(
                200,
                FOREIGN,
                HO,
                "start",
                CommandState::Succeeded,
                None,
                Some(2),
            ))],
        ),
        Action::Start,
        &[],
    )
    .check("foreign readback from another owner", &[handle(A, HI, HI)])
    .await;

    // A record that is already settled in the POST answer is kept as well: a
    // receipt is written for every POST record, not only for dropped ones.
    Case::control(
        Owner::new(vec![Obs::lifecycle().on(HI)], vec![succeeded(A, "start")]),
        Action::Start,
        &[],
    )
    .check("settled in the POST record", &[handle(A, HI, HI)])
    .await;
}

#[tokio::test]
async fn several_marks_keep_one_receipt_per_admitted_target() {
    let three = || Obs::marks(&["alpha", "beta", "gamma"]).on(HI);
    Case::control(
        Owner::new(
            vec![three()],
            vec![
                succeeded(ALPHA_ID, "set_execution_mark"),
                succeeded(BETA_ID, "set_execution_mark"),
                succeeded(GAMMA_ID, "set_execution_mark"),
            ],
        ),
        Action::Mark,
        &["alpha", "beta", "gamma"],
    )
    .check(
        "three marks",
        &[
            handle(ALPHA_ID, HI, HI),
            handle(BETA_ID, HI, HI),
            handle(GAMMA_ID, HI, HI),
        ],
    )
    .await;

    // The second target's record is lost on readback: the third is never
    // submitted, and both admitted IDs are kept.
    let lost = Case::control(
        Owner::new(
            vec![three()],
            vec![
                succeeded(ALPHA_ID, "set_execution_mark"),
                still_running(BETA_ID, "set_execution_mark"),
            ],
        )
        .get(
            BETA_ID,
            vec![Reply::Respond(404, api_error(ErrorCode::NotFound, None))],
        ),
        Action::Mark,
        &["alpha", "beta", "gamma"],
    );
    let run = lost.run(ReceiptSink::discard_for_test()).await;
    assert_eq!(run.posts, 2, "the third target is never submitted");
    lost.check(
        "partial marks",
        &[handle(ALPHA_ID, HI, HI), handle(BETA_ID, HI, HI)],
    )
    .await;

    // A foreign readback on the second target.
    Case::control(
        Owner::new(
            vec![three()],
            vec![
                succeeded(ALPHA_ID, "set_execution_mark"),
                still_running(BETA_ID, "set_execution_mark"),
            ],
        )
        .get(
            BETA_ID,
            vec![readback(succeeded(FOREIGN, "set_execution_mark"))],
        ),
        Action::Mark,
        &["alpha", "beta", "gamma"],
    )
    .check(
        "foreign readback on the second mark",
        &[handle(ALPHA_ID, HI, HI), handle(BETA_ID, HI, HI)],
    )
    .await;
}

#[tokio::test]
async fn nothing_is_written_when_no_command_record_answered_the_post() {
    let lifecycle = |posts: Vec<Reply>| {
        Case::control(Owner::new(lifecycle_passes(3), posts), Action::Start, &[])
    };
    let rows = [
        (
            "pre-admission stale",
            lifecycle(vec![
                refusal(409, ErrorCode::StaleRevision, Some(7)),
                refusal(409, ErrorCode::StaleRevision, Some(7)),
                refusal(409, ErrorCode::StaleRevision, Some(7)),
            ]),
        ),
        (
            "pre-admission refusal",
            lifecycle(vec![refusal(409, ErrorCode::LifecycleConflict, None)]),
        ),
        ("post answer lost", lifecycle(vec![Reply::Drop])),
        (
            "credentials refused",
            lifecycle(vec![refusal(401, ErrorCode::Unauthorized, None)]),
        ),
        (
            "an object that is not a record",
            lifecycle(vec![Reply::Respond(200, "{}".to_string())]),
        ),
        (
            "an empty body",
            lifecycle(vec![Reply::Respond(200, String::new())]),
        ),
        (
            "a truncated record",
            lifecycle(vec![Reply::Respond(
                202,
                format!("{{\"command_id\":\"{A}\",\"instance_id\":\"{HI}\""),
            )]),
        ),
        (
            "not command capable",
            Case::control(
                Owner::new(vec![Obs::lifecycle().on(HI).not_capable()], vec![]),
                Action::Start,
                &[],
            ),
        ),
        (
            "refresh preview",
            Case {
                owner: Owner::new(vec![Obs::refresh().on(HI)], vec![]),
                call: Call::RefreshPreview,
                bounds: generous(),
                timing_free: true,
            },
        ),
    ];
    for (row, case) in rows {
        case.check(row, &[]).await;
    }
}

#[tokio::test]
async fn an_identity_that_cannot_be_recorded_changes_nothing_and_writes_nothing() {
    let secret = "sk-live-SECRET-do-not-leak";
    let rows = [
        // The harness's own non-owner-shaped incarnation.
        (
            "free-text incarnation",
            Owner::new(vec![Obs::lifecycle()], vec![settled_ok(A, "start", 2)]),
        ),
        (
            "a path as the command ID",
            Owner::new(
                vec![Obs::lifecycle().on(HI)],
                vec![succeeded("../../../../escape", "start")],
            ),
        ),
        (
            "a secret as the command ID",
            Owner::new(
                vec![Obs::lifecycle().on(HI)],
                vec![succeeded(secret, "start")],
            ),
        ),
        (
            "an empty command ID",
            Owner::new(vec![Obs::lifecycle().on(HI)], vec![succeeded("", "start")]),
        ),
    ];
    for (row, owner) in rows {
        let case = Case::control(owner, Action::Start, &[]);
        let baseline = case.run(ReceiptSink::discard_for_test()).await;
        let root = scratch();
        let with = case
            .run(ReceiptSink::for_test(&root.path().join("receipts")))
            .await;
        assert_eq!(with.output, baseline.output, "{row}");
        assert_eq!(
            with.outcomes,
            vec![failure(Stage::Identity, Cause::NonRecordableIdentity)],
            "{row}"
        );
        assert!(with.warnings.is_empty(), "{row}: {:?}", with.warnings);
        assert!(
            snapshot(root.path()).is_empty(),
            "{row}: nothing was created"
        );
    }
}

/// Simulated failures at every stage, and two real refusals, under the
/// family whose result depends most on what happens after the POST.
#[tokio::test]
async fn a_failed_receipt_changes_no_output_request_or_retry() {
    let case = Case::control(
        Owner::new(
            lifecycle_passes(3),
            vec![
                stale(A, "start"),
                stale(A2, "start"),
                succeeded(A3, "start"),
            ],
        ),
        Action::Start,
        &[],
    );
    let marks = Case::control(
        Owner::new(
            vec![Obs::marks(&["alpha", "beta"]).on(HI)],
            vec![
                succeeded(ALPHA_ID, "set_execution_mark"),
                succeeded(BETA_ID, "set_execution_mark"),
            ],
        ),
        Action::Mark,
        &["alpha", "beta"],
    );
    let refresh = Case::refresh(Owner::new(
        vec![Obs::refresh().on(HI)],
        vec![succeeded(A, "refresh_proposal")],
    ));
    let single = Case::control(
        Owner::new(
            vec![Obs::single().on(HI)],
            vec![succeeded(A, "force_stop_change")],
        ),
        Action::ForceStopChange,
        &["alpha"],
    );

    for (row, case) in [
        ("lifecycle", &case),
        ("marks", &marks),
        ("refresh", &refresh),
        ("target lifecycle", &single),
    ] {
        let baseline = case.run(ReceiptSink::discard_for_test()).await;
        assert!(baseline.output.rendered.contains("\"ok\":true"), "{row}");
        for stage in FAULT_STAGES {
            let root = scratch();
            let sink = ReceiptSink::for_test(&root.path().join("receipts")).failing_at(stage);
            let with = case.run(sink).await;
            assert_eq!(with.output, baseline.output, "{row} {stage:?}");
            assert_eq!(with.posts, baseline.posts, "{row} {stage:?}: no resend");
            assert_eq!(with.outcomes.len(), baseline.posts, "{row} {stage:?}");
            assert!(
                with.outcomes
                    .iter()
                    .all(|outcome| *outcome == failure(stage, Cause::IoError)),
                "{row} {stage:?}"
            );
            assert_eq!(
                with.warnings,
                vec![expected_warning(stage, Cause::IoError)],
                "{row} {stage:?}: one warning, the whole line"
            );
        }

        // A parent that could not be synced after a directory was created:
        // that publication is not saved and says so; the result is the same.
        let root = scratch();
        let sink =
            ReceiptSink::for_test(&root.path().join("new").join("receipts")).failing_parent_sync(0);
        let with = case.run(sink).await;
        assert_eq!(with.output, baseline.output, "{row}: parent sync");
        assert_eq!(with.posts, baseline.posts, "{row}: parent sync, no resend");
        assert_eq!(with.outcomes.len(), baseline.posts, "{row}: parent sync");
        assert_eq!(
            with.outcomes[0],
            failure(Stage::CreateDirectory, Cause::IoError),
            "{row}"
        );
        assert!(with.outcomes[1..].iter().all(Result::is_ok), "{row}");
        assert_eq!(
            with.warnings,
            vec![expected_warning(Stage::CreateDirectory, Cause::IoError)],
            "{row}"
        );

        if effective_uid() == 0 {
            continue;
        }
        // Real refusals: a directory that cannot be written, and one that
        // would be inside a repository.
        let root = scratch();
        let locked = root.path().join("receipts");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        let with = case.run(ReceiptSink::for_test(&locked)).await;
        assert_eq!(with.output, baseline.output, "{row}: unwritable directory");
        assert!(with
            .outcomes
            .iter()
            .all(|outcome| *outcome == failure(Stage::OpenPending, Cause::PermissionDenied)));
        assert_eq!(with.warnings.len(), 1);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[tokio::test]
async fn a_receipt_directory_inside_the_connection_repository_is_refused_unwritten() {
    let root = scratch();
    let repo = repository(root.path(), "target");
    let case = Case::control(
        Owner::new(vec![Obs::lifecycle().on(HI)], vec![succeeded(A, "start")]),
        Action::Start,
        &[],
    );
    let baseline = case.run(ReceiptSink::discard_for_test()).await;

    let before = snapshot(root.path());
    let peer = Peer::start(case.owner.clone().script());
    let connection = peer
        .connection()
        .with_repo_root_for_test(&repo)
        .with_receipts_for_test(ReceiptSink::for_test(
            &repo.join("ignored").join("receipts"),
        ));
    let report = guarded(run_reported(&connection, Action::Start, &[], generous())).await;
    let captured = peer.finish().await;
    let with = run_of(&connection, &report, &captured, true);

    assert_eq!(with.output, baseline.output);
    assert_eq!(
        with.outcomes,
        vec![failure(Stage::Directory, Cause::InsideRepository)]
    );
    assert_eq!(with.warnings.len(), 1);
    assert_eq!(snapshot(root.path()), before, "the repository is untouched");
}

/// Receipts are never an input: removing them, or leaving old ones behind,
/// changes no request and no result.
#[tokio::test]
async fn deleting_or_keeping_receipts_changes_no_later_invocation() {
    let case = Case::control(
        Owner::new(
            lifecycle_passes(3),
            vec![stale(A, "start"), stale(A2, "start"), stale(A3, "start")],
        ),
        Action::Start,
        &[],
    );
    let root = scratch();
    let directory = root.path().join("receipts");

    let first = case.run(ReceiptSink::for_test(&directory)).await;
    let written = receipts_in(&directory);
    assert_eq!(written.len(), first.posts);

    // Old receipts for the very same IDs are present: same requests, same
    // result, and the old files are still there, byte for byte.
    let kept = snapshot(&directory);
    let second = case.run(ReceiptSink::for_test(&directory)).await;
    assert_eq!(second.output, first.output);
    assert_eq!(second.posts, first.posts);
    let after = snapshot(&directory);
    for (path, entry) in &kept {
        assert_eq!(after.get(path), Some(entry), "an old receipt was altered");
    }
    assert_eq!(after.len(), kept.len() * 2, "new files beside the old ones");

    // Every receipt is deleted, then the directory itself.
    for entry in std::fs::read_dir(&directory).unwrap() {
        std::fs::remove_file(entry.unwrap().path()).unwrap();
    }
    let third = case.run(ReceiptSink::for_test(&directory)).await;
    assert_eq!(third.output, first.output);
    assert_eq!(third.posts, first.posts);
    std::fs::remove_dir_all(&directory).unwrap();
    let fourth = case.run(ReceiptSink::for_test(&directory)).await;
    assert_eq!(fourth.output, first.output);
    assert_eq!(fourth.posts, first.posts);
    assert_eq!(receipts_in(&directory), written);
}

/// Two invocations at once into one directory, as a CLI call and an MCP tool
/// call would be.
#[tokio::test]
async fn simultaneous_invocations_write_separate_receipts() {
    let root = scratch();
    let directory = root.path().join("receipts");
    let one = Case::control(
        Owner::new(vec![Obs::lifecycle().on(HI)], vec![succeeded(A, "start")]),
        Action::Start,
        &[],
    );
    let two = Case::control(
        Owner::new(
            vec![Obs::lifecycle().on(HO)],
            vec![record(
                200,
                A,
                HO,
                "stop",
                CommandState::Succeeded,
                None,
                Some(2),
            )],
        ),
        Action::Stop,
        &[],
    );
    let (first, second) = tokio::join!(
        one.run(ReceiptSink::for_test(&directory)),
        two.run(ReceiptSink::for_test(&directory))
    );
    assert!(first.warnings.is_empty() && second.warnings.is_empty());
    // The same command ID from two owners is two receipts, not one file.
    assert_eq!(
        receipts_in(&directory),
        vec![handle(A, HI, HI), handle(A, HO, HO)]
    );
}

/// The secret a connection presents never reaches a receipt.
#[tokio::test]
async fn a_receipt_carries_no_token_key_change_name_or_owner_text() {
    let root = scratch();
    let directory = root.path().join("receipts");
    let case = Case::control(
        Owner::new(
            vec![Obs::marks(&["alpha"]).on(HI)],
            vec![record(
                409,
                A,
                HI,
                "set_execution_mark",
                CommandState::Failed,
                Some(ErrorCode::TargetIneligible),
                None,
            )],
        ),
        Action::Mark,
        &["alpha"],
    );
    let run = case.run(ReceiptSink::for_test(&directory)).await;
    assert_eq!(run.outcomes.len(), 1);
    assert_eq!(receipts_in(&directory), vec![handle(A, HI, HI)]);
    let name = run.outcomes[0].clone().unwrap();
    let text = std::fs::read_to_string(directory.join(&name)).unwrap();
    for hidden in [
        TOKEN,
        "alpha",
        "set_execution_mark",
        "scripted failure detail",
        "corr-scripted",
        "key-scripted",
        "cflx-client-",
        "2026-",
        "target_ineligible",
        "owner.sock",
        root.path().to_str().unwrap(),
    ] {
        assert!(
            !text.contains(hidden),
            "the receipt leaked {hidden:?}: {text}"
        );
        assert!(!name.contains(hidden), "the name leaked {hidden:?}");
    }
}
