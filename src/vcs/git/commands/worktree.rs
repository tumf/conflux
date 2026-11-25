//! Git worktree operations.
//!
//! This module provides functions for creating, managing, and querying Git worktrees.

use super::basic::run_git;
use crate::vcs::{VcsError, VcsResult};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;
use tracing::{debug, info, warn};

#[derive(Debug, Clone, Copy, Default)]
pub struct WorktreeRemoveOptions {
    pub skip_teardown: bool,
}

/// Repository evidence collected before launching a user command in a TUI-created worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeCommandCwdFacts {
    pub path_exists: bool,
    pub is_directory: bool,
    pub has_git_metadata: bool,
    pub resolved_toplevel: Option<PathBuf>,
    pub registered_worktrees: Vec<RegisteredWorktreePath>,
}

/// A path reported by `git worktree list --porcelain` for the base repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredWorktreePath {
    pub path: PathBuf,
    pub is_main: bool,
}

/// Actionable failure reason for suppressing a worktree command launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeCommandCwdValidationError {
    MissingPath { path: PathBuf },
    NotDirectory { path: PathBuf },
    MissingGitMetadata { path: PathBuf },
    MissingResolvedToplevel { path: PathBuf },
    ToplevelMismatch { expected: PathBuf, actual: PathBuf },
    NotRegistered { path: PathBuf },
    MainWorktree { path: PathBuf },
}

impl fmt::Display for WorktreeCommandCwdValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingPath { path } => write!(f, "path does not exist: {}", path.display()),
            Self::NotDirectory { path } => write!(f, "path is not a directory: {}", path.display()),
            Self::MissingGitMetadata { path } => {
                write!(
                    f,
                    "path does not contain usable Git metadata: {}",
                    path.display()
                )
            }
            Self::MissingResolvedToplevel { path } => {
                write!(
                    f,
                    "failed to resolve Git toplevel for path: {}",
                    path.display()
                )
            }
            Self::ToplevelMismatch { expected, actual } => write!(
                f,
                "Git toplevel mismatch: expected {}, got {}",
                expected.display(),
                actual.display()
            ),
            Self::NotRegistered { path } => write!(
                f,
                "path is not registered in git worktree list for the base repo: {}",
                path.display()
            ),
            Self::MainWorktree { path } => write!(
                f,
                "path resolves to the main worktree, not a TUI-created worktree: {}",
                path.display()
            ),
        }
    }
}

pub type WorktreeCommandCwdValidationResult<T> =
    std::result::Result<T, WorktreeCommandCwdValidationError>;

/// Validate collected command-cwd facts without touching filesystem or Git state.
pub fn validate_worktree_command_cwd_facts(
    worktree_path: &Path,
    facts: &WorktreeCommandCwdFacts,
) -> WorktreeCommandCwdValidationResult<()> {
    if !facts.path_exists {
        return Err(WorktreeCommandCwdValidationError::MissingPath {
            path: worktree_path.to_path_buf(),
        });
    }

    if !facts.is_directory {
        return Err(WorktreeCommandCwdValidationError::NotDirectory {
            path: worktree_path.to_path_buf(),
        });
    }

    if !facts.has_git_metadata {
        return Err(WorktreeCommandCwdValidationError::MissingGitMetadata {
            path: worktree_path.to_path_buf(),
        });
    }

    let Some(resolved_toplevel) = &facts.resolved_toplevel else {
        return Err(WorktreeCommandCwdValidationError::MissingResolvedToplevel {
            path: worktree_path.to_path_buf(),
        });
    };

    if resolved_toplevel != worktree_path {
        return Err(WorktreeCommandCwdValidationError::ToplevelMismatch {
            expected: worktree_path.to_path_buf(),
            actual: resolved_toplevel.clone(),
        });
    }

    match facts
        .registered_worktrees
        .iter()
        .find(|registered| registered.path == worktree_path)
    {
        Some(registered) if registered.is_main => {
            Err(WorktreeCommandCwdValidationError::MainWorktree {
                path: worktree_path.to_path_buf(),
            })
        }
        Some(_) => Ok(()),
        None => Err(WorktreeCommandCwdValidationError::NotRegistered {
            path: worktree_path.to_path_buf(),
        }),
    }
}

fn canonicalize_if_possible(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Validate that a path is safe to use as cwd for a user worktree command.
pub async fn validate_worktree_command_cwd<P1: AsRef<Path>, P2: AsRef<Path>>(
    repo_root: P1,
    worktree_path: P2,
) -> VcsResult<()> {
    let repo_root = repo_root.as_ref();
    let worktree_path = worktree_path.as_ref();
    let expected_path = canonicalize_if_possible(worktree_path);

    let metadata = std::fs::metadata(worktree_path);
    let (path_exists, is_directory) = match metadata {
        Ok(metadata) => (true, metadata.is_dir()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (false, false),
        Err(err) => return Err(VcsError::Io(err)),
    };

    let (has_git_metadata, resolved_toplevel) = if path_exists && is_directory {
        let has_git_metadata = run_git(&["rev-parse", "--git-dir"], worktree_path)
            .await
            .is_ok();
        let resolved_toplevel = run_git(&["rev-parse", "--show-toplevel"], worktree_path)
            .await
            .ok()
            .map(|path| canonicalize_if_possible(Path::new(&path)));
        (has_git_metadata, resolved_toplevel)
    } else {
        (false, None)
    };

    let registered_worktrees = list_worktrees(repo_root)
        .await?
        .into_iter()
        .map(
            |(path, _head, _branch, _is_detached, is_main)| RegisteredWorktreePath {
                path: canonicalize_if_possible(Path::new(&path)),
                is_main,
            },
        )
        .collect();

    let facts = WorktreeCommandCwdFacts {
        path_exists,
        is_directory,
        has_git_metadata,
        resolved_toplevel,
        registered_worktrees,
    };

    validate_worktree_command_cwd_facts(&expected_path, &facts).map_err(|err| {
        VcsError::git_command(format!(
            "Worktree command cwd validation failed for {}: {}",
            worktree_path.display(),
            err
        ))
    })
}

/// Classification of worktree add failures based on stderr output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeAddFailure {
    /// Destination path already exists (ownership unknown; never cleaned up)
    PathExists,
    /// Branch is already checked out in another worktree
    BranchDuplicate,
    /// Branch already exists (but not checked out in any worktree)
    BranchExists,
    /// Invalid reference (base commit/branch doesn't exist)
    InvalidReference,
    /// Permission denied
    PermissionDenied,
    /// Unknown/other error
    Unknown,
}

impl WorktreeAddFailure {
    /// Classify the failure based on stderr output.
    pub fn classify(stderr: &str) -> Self {
        let stderr_lower = stderr.to_lowercase();

        // Check for branch duplicate first (more specific pattern)
        if stderr_lower.contains("is already checked out")
            || (stderr_lower.contains("already checked out") && stderr_lower.contains("at"))
        {
            Self::BranchDuplicate
        } else if stderr_lower.contains("a branch named") && stderr_lower.contains("already exists")
        {
            // Branch exists but not checked out in any worktree
            Self::BranchExists
        } else if stderr_lower.contains("already exists")
            || stderr_lower.contains("path already exists")
        {
            Self::PathExists
        } else if stderr_lower.contains("invalid reference")
            || stderr_lower.contains("not a valid")
            || stderr_lower.contains("unknown revision")
            || stderr_lower.contains("bad revision")
        {
            Self::InvalidReference
        } else if stderr_lower.contains("permission denied")
            || stderr_lower.contains("operation not permitted")
        {
            Self::PermissionDenied
        } else {
            Self::Unknown
        }
    }

    /// Get a human-readable description of the failure.
    pub fn description(&self) -> &'static str {
        match self {
            Self::PathExists => "path already exists",
            Self::BranchDuplicate => "branch is already checked out in another worktree",
            Self::BranchExists => "branch already exists (not checked out in any worktree)",
            Self::InvalidReference => "invalid reference (base commit/branch not found)",
            Self::PermissionDenied => "permission denied",
            Self::Unknown => "unknown error",
        }
    }
}

/// Create a new worktree at the specified path.
///
/// Creates a new branch with the given name based on the commit.
///
/// A path collision (`WorktreeAddFailure::PathExists`) is terminal: the original
/// classified Git failure is returned together with the conflicting destination,
/// and nothing at that destination — nor the repository's worktree registry — is
/// pruned, removed, moved, overwritten, or retried. Git registration says nothing
/// about who owns an existing entry, so choosing another destination or
/// investigating ownership is left to the operator.
///
/// The only automatic follow-up is the guarded `BranchExists` attach: when the
/// branch already exists and is not checked out in any worktree, the existing
/// branch is attached at the same destination.
pub async fn worktree_add<P: AsRef<Path>>(
    cwd: P,
    worktree_path: &str,
    branch_name: &str,
    base_commit: &str,
) -> VcsResult<()> {
    let mut git = RepoGit(cwd.as_ref());
    worktree_add_with(&mut git, worktree_path, branch_name, base_commit).await
}

/// Git access used by [`worktree_add`]. Production runs real Git in the
/// repository; tests substitute scripted responses and record every invocation.
trait WorktreeAddGit {
    async fn git(&mut self, args: &[&str]) -> VcsResult<String>;
}

struct RepoGit<'a>(&'a Path);

impl WorktreeAddGit for RepoGit<'_> {
    async fn git(&mut self, args: &[&str]) -> VcsResult<String> {
        run_git(args, self.0).await
    }
}

async fn worktree_add_with<G: WorktreeAddGit>(
    git: &mut G,
    worktree_path: &str,
    branch_name: &str,
    base_commit: &str,
) -> VcsResult<()> {
    debug!(
        "Creating worktree at {} with branch {} from {}",
        worktree_path, branch_name, base_commit
    );

    let err = match git
        .git(&[
            "worktree",
            "add",
            worktree_path,
            "-b",
            branch_name,
            base_commit,
        ])
        .await
    {
        Ok(_) => return Ok(()),
        Err(err) => err,
    };

    let classification = match &err {
        VcsError::Command { stderr, .. } => {
            WorktreeAddFailure::classify(stderr.as_deref().unwrap_or(""))
        }
        _ => WorktreeAddFailure::Unknown,
    };
    debug!(
        "Worktree add failed with classification: {:?} ({})",
        classification,
        classification.description()
    );

    match classification {
        WorktreeAddFailure::PathExists => {
            warn!(
                "Worktree destination {} already exists; refusing to modify it (no cleanup was attempted)",
                worktree_path
            );
            Err(refuse_path_collision(err, worktree_path))
        }
        WorktreeAddFailure::BranchExists => {
            attach_existing_branch(git, err, worktree_path, branch_name).await
        }
        other => Err(enhance_error_with_classification(err, other)),
    }
}

/// Guarded `BranchExists` recovery: attach the existing branch at the same
/// destination only when it is not checked out in any worktree. Never cleans up.
async fn attach_existing_branch<G: WorktreeAddGit>(
    git: &mut G,
    err: VcsError,
    worktree_path: &str,
    branch_name: &str,
) -> VcsResult<()> {
    let classification = WorktreeAddFailure::BranchExists;
    let listing = match git.git(&["worktree", "list", "--porcelain"]).await {
        Ok(listing) => listing,
        Err(e) => {
            warn!("Failed to check if branch is checked out: {}", e);
            return Err(enhance_error_with_classification(err, classification));
        }
    };
    let is_checked_out = parse_worktree_list(&listing)
        .into_iter()
        .any(|(_, _, branch, is_detached, _)| !is_detached && branch == branch_name);

    if is_checked_out {
        debug!(
            "Branch {} is checked out in another worktree, cannot attach",
            branch_name
        );
        return Err(enhance_error_with_classification(err, classification));
    }

    info!(
        "Branch {} exists but not checked out, attempting to attach existing branch",
        branch_name
    );
    match git
        .git(&["worktree", "add", worktree_path, branch_name])
        .await
    {
        Ok(_) => {
            info!("Worktree add succeeded by attaching existing branch");
            Ok(())
        }
        Err(retry_err) => {
            warn!("Failed to attach existing branch");
            Err(enhance_error_with_retry_info(
                err,
                retry_err,
                classification,
            ))
        }
    }
}

/// Check if a branch is checked out in any worktree.
#[cfg(test)]
async fn is_branch_checked_out<P: AsRef<Path>>(cwd: P, branch_name: &str) -> VcsResult<bool> {
    let worktrees = list_worktrees(cwd).await?;
    Ok(worktrees
        .into_iter()
        .any(|(_, _, branch, is_detached, _)| !is_detached && branch == branch_name))
}

/// Terminal path-collision refusal: keep the original Git failure (command,
/// stderr, stdout) and add the classification, the conflicting destination, and
/// the fact that no cleanup was attempted.
fn refuse_path_collision(err: VcsError, worktree_path: &str) -> VcsError {
    match err {
        VcsError::Command {
            backend,
            message,
            command,
            working_dir,
            stderr,
            stdout,
        } => VcsError::Command {
            backend,
            message: format!(
                "{} (classified as: {}). Worktree destination '{}' already exists; \
                 no cleanup was attempted and the existing entry was left untouched. \
                 Choose another destination or investigate who owns that path.",
                message,
                WorktreeAddFailure::PathExists.description(),
                worktree_path
            ),
            command,
            working_dir,
            stderr,
            stdout,
        },
        other => other,
    }
}

/// Enhance error with classification information.
fn enhance_error_with_classification(
    err: VcsError,
    classification: WorktreeAddFailure,
) -> VcsError {
    match err {
        VcsError::Command {
            backend,
            message,
            command,
            working_dir,
            stderr,
            stdout,
        } => VcsError::Command {
            backend,
            message: format!(
                "{} (classified as: {})",
                message,
                classification.description()
            ),
            command,
            working_dir,
            stderr,
            stdout,
        },
        other => other,
    }
}

/// Enhance error with retry information.
fn enhance_error_with_retry_info(
    original_err: VcsError,
    retry_err: VcsError,
    classification: WorktreeAddFailure,
) -> VcsError {
    match (original_err, retry_err) {
        (
            VcsError::Command {
                backend,
                message: orig_msg,
                command,
                working_dir,
                stderr: orig_stderr,
                stdout: orig_stdout,
            },
            VcsError::Command {
                message: retry_msg,
                stderr: retry_stderr,
                ..
            },
        ) => VcsError::Command {
            backend,
            message: format!(
                "{} (classified as: {}). Existing-branch attach also failed: {}",
                orig_msg,
                classification.description(),
                retry_msg
            ),
            command,
            working_dir,
            stderr: Some(format!(
                "Original: {}\nRetry: {}",
                orig_stderr.unwrap_or_default(),
                retry_stderr.unwrap_or_default()
            )),
            stdout: orig_stdout,
        },
        (orig, _) => orig,
    }
}

/// Create a new detached worktree at the specified path.
///
/// DEPRECATED: Use worktree_add with a branch name instead to avoid detached HEAD state.
#[allow(dead_code)]
pub async fn worktree_add_detached<P: AsRef<Path>>(
    cwd: P,
    worktree_path: &str,
    base_commit: &str,
) -> VcsResult<()> {
    debug!(
        "Creating detached worktree at {} from {}",
        worktree_path, base_commit
    );
    run_git(
        &["worktree", "add", "--detach", worktree_path, base_commit],
        cwd,
    )
    .await?;
    Ok(())
}

/// Remove a worktree.
#[allow(dead_code)]
pub async fn worktree_remove<P: AsRef<Path>>(cwd: P, worktree_path: &str) -> VcsResult<()> {
    worktree_remove_with_options(cwd, worktree_path, WorktreeRemoveOptions::default()).await
}

/// Remove a worktree with teardown behavior options.
pub async fn worktree_remove_with_options<P: AsRef<Path>>(
    cwd: P,
    worktree_path: &str,
    options: WorktreeRemoveOptions,
) -> VcsResult<()> {
    let cwd_ref = cwd.as_ref();
    if options.skip_teardown {
        info!(
            worktree_path = %worktree_path,
            "Skipping .wt/teardown due to explicit skip_teardown option"
        );
    } else {
        run_worktree_teardown(cwd_ref, worktree_path).await?;
    }

    worktree_remove_forced(cwd_ref, worktree_path).await
}

/// Remove a worktree without running teardown.
///
/// Teardown is arbitrary operator code and can change the very facts a deletion
/// was authorized from, so a caller that must re-observe between the two phases
/// drives them separately instead of through
/// [`worktree_remove_with_options`].
pub async fn worktree_remove_forced<P: AsRef<Path>>(cwd: P, worktree_path: &str) -> VcsResult<()> {
    debug!("Removing worktree at {}", worktree_path);
    run_git(&["worktree", "remove", worktree_path, "--force"], cwd).await?;
    Ok(())
}

/// List all worktrees with detailed information.
///
/// Parses the porcelain format output from `git worktree list --porcelain`.
/// Returns a Vec of tuples: (path, head, branch, is_detached, is_main)
pub async fn list_worktrees<P: AsRef<Path>>(
    cwd: P,
) -> VcsResult<Vec<(String, String, String, bool, bool)>> {
    let output = run_git(&["worktree", "list", "--porcelain"], &cwd).await?;
    Ok(parse_worktree_list(&output))
}

/// Parse `git worktree list --porcelain` output into
/// (path, head, branch, is_detached, is_main) tuples.
fn parse_worktree_list(output: &str) -> Vec<(String, String, String, bool, bool)> {
    let mut worktrees = Vec::new();
    let mut current_path: Option<String> = None;
    let mut current_head: Option<String> = None;
    let mut current_branch: Option<String> = None;
    let mut is_detached = false;
    let mut is_first = true; // First worktree is always the main one

    for line in output.lines() {
        let line = line.trim();

        if line.is_empty() {
            // Empty line signals end of current worktree entry
            if let (Some(path), Some(head)) = (current_path.take(), current_head.take()) {
                let branch = current_branch.take().unwrap_or_default();
                worktrees.push((path, head, branch, is_detached, is_first));
                is_first = false;
                is_detached = false;
            }
        } else if let Some(stripped) = line.strip_prefix("worktree ") {
            current_path = Some(stripped.to_string());
        } else if let Some(stripped) = line.strip_prefix("HEAD ") {
            current_head = Some(stripped.to_string());
        } else if let Some(stripped) = line.strip_prefix("branch ") {
            current_branch = Some(stripped.trim_start_matches("refs/heads/").to_string());
        } else if line == "detached" {
            is_detached = true;
        }
    }

    // Handle the last entry if there's no trailing newline
    if let (Some(path), Some(head)) = (current_path, current_head) {
        let branch = current_branch.unwrap_or_default();
        worktrees.push((path, head, branch, is_detached, is_first));
    }

    worktrees
}

/// One registered worktree, reduced to the facts branch-identity validation needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeRecord {
    /// Absolute path as reported by `git worktree list --porcelain`.
    pub path: PathBuf,
    /// Commit currently checked out.
    pub head: String,
    /// Checked-out branch name, empty when detached.
    pub branch: String,
    /// Whether the worktree is in detached-HEAD state.
    pub detached: bool,
}

/// Outcome of validating a supplied archive worktree path against Git metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeIdentity {
    /// The supplied path is registered in this repository on the expected branch.
    Supplied {
        /// Registered worktree path.
        path: PathBuf,
        /// Branch tip commit.
        tip: String,
    },
    /// The supplied path is gone and exactly one registered worktree holds the branch.
    Rediscovered {
        /// Registered worktree path.
        path: PathBuf,
        /// Branch tip commit.
        tip: String,
    },
    /// Identity could not be proven; no worktree evidence may be used.
    Unsafe {
        /// Human-readable reason, suitable for resolve continuation guidance.
        reason: String,
    },
}

impl WorktreeIdentity {
    /// Validated path and branch tip, or `None` when identity is unsafe.
    pub fn resolved(&self) -> Option<(&Path, &str)> {
        match self {
            Self::Supplied { path, tip } | Self::Rediscovered { path, tip } => {
                Some((path.as_path(), tip.as_str()))
            }
            Self::Unsafe { .. } => None,
        }
    }
}

/// Classify worktree identity from already-collected repository metadata.
///
/// Kept free of process and filesystem access so the fail-closed decision table
/// is directly unit-testable: rediscovery is allowed only for a path that no
/// longer exists, and never resolves a registered-but-mismatched path.
pub fn classify_worktree_identity(
    records: &[WorktreeRecord],
    supplied_path: &Path,
    supplied_exists: bool,
    expected_branch: &str,
) -> WorktreeIdentity {
    let supplied_canonical = canonicalize_if_possible(supplied_path);
    let registered: Vec<&WorktreeRecord> = records
        .iter()
        .filter(|record| canonicalize_if_possible(&record.path) == supplied_canonical)
        .collect();

    if registered.len() > 1 {
        return WorktreeIdentity::Unsafe {
            reason: format!(
                "Worktree path '{}' is registered more than once; refusing ambiguous evidence",
                supplied_path.display()
            ),
        };
    }

    if let Some(record) = registered.first() {
        if record.detached {
            return WorktreeIdentity::Unsafe {
                reason: format!(
                    "Worktree '{}' has a detached HEAD; expected branch '{}'",
                    supplied_path.display(),
                    expected_branch
                ),
            };
        }
        if record.branch != expected_branch {
            return WorktreeIdentity::Unsafe {
                reason: format!(
                    "Worktree '{}' has branch '{}' checked out; expected '{}'",
                    supplied_path.display(),
                    record.branch,
                    expected_branch
                ),
            };
        }
        if record.head.trim().is_empty() {
            return WorktreeIdentity::Unsafe {
                reason: format!(
                    "Worktree '{}' reported no HEAD commit for branch '{}'",
                    supplied_path.display(),
                    expected_branch
                ),
            };
        }
        return WorktreeIdentity::Supplied {
            path: record.path.clone(),
            tip: record.head.trim().to_string(),
        };
    }

    if supplied_exists {
        return WorktreeIdentity::Unsafe {
            reason: format!(
                "Worktree path '{}' exists but is not registered in this repository; expected branch '{}'",
                supplied_path.display(),
                expected_branch
            ),
        };
    }

    let candidates: Vec<&WorktreeRecord> = records
        .iter()
        .filter(|record| !record.detached && record.branch == expected_branch)
        .collect();

    match candidates.as_slice() {
        [record] if !record.head.trim().is_empty() => WorktreeIdentity::Rediscovered {
            path: record.path.clone(),
            tip: record.head.trim().to_string(),
        },
        [_] => WorktreeIdentity::Unsafe {
            reason: format!(
                "Rediscovered worktree for branch '{}' reported no HEAD commit",
                expected_branch
            ),
        },
        [] => WorktreeIdentity::Unsafe {
            reason: format!(
                "No registered worktree for branch '{}' (supplied path '{}' is gone)",
                expected_branch,
                supplied_path.display()
            ),
        },
        _ => WorktreeIdentity::Unsafe {
            reason: format!(
                "Multiple registered worktrees hold branch '{}'; refusing ambiguous evidence",
                expected_branch
            ),
        },
    }
}

/// Collect registered worktrees as [`WorktreeRecord`]s.
pub async fn worktree_records<P: AsRef<Path>>(repo_root: P) -> VcsResult<Vec<WorktreeRecord>> {
    let worktrees = list_worktrees(repo_root).await?;
    Ok(worktrees
        .into_iter()
        .map(|(path, head, branch, detached, _is_main)| WorktreeRecord {
            path: PathBuf::from(path),
            head,
            branch,
            detached,
        })
        .collect())
}

/// Validate a supplied archive worktree path against repository Git metadata.
///
/// Fails closed: a Git error, a missing registration, a detached HEAD, a
/// different branch, or an ambiguous match all produce
/// [`WorktreeIdentity::Unsafe`] rather than a usable path.
pub async fn validate_worktree_identity<P: AsRef<Path>>(
    repo_root: P,
    supplied_path: &Path,
    expected_branch: &str,
) -> WorktreeIdentity {
    let records = match worktree_records(repo_root).await {
        Ok(records) => records,
        Err(error) => {
            return WorktreeIdentity::Unsafe {
                reason: format!(
                    "Failed to read worktree metadata for branch '{}': {}",
                    expected_branch, error
                ),
            }
        }
    };

    classify_worktree_identity(
        &records,
        supplied_path,
        supplied_path.exists(),
        expected_branch,
    )
}

/// Check if a path is a git worktree (not the main repository).
///
/// A worktree is considered valid if:
/// 1. The path is listed in `git worktree list --porcelain` output
/// 2. The path is NOT the first worktree (main repository)
///
/// This is used to prevent parallel apply operations from running in the base repository,
/// which would pollute the working tree with unintended changes.
///
/// # Arguments
/// * `repo_root` - Repository root directory (main worktree)
/// * `path` - Path to check if it's a worktree
///
/// # Returns
/// * `Ok(true)` if the path is a valid worktree (not the main repository)
/// * `Ok(false)` if the path is the main repository or not a worktree
/// * `Err(VcsError)` if git command fails
pub async fn is_worktree<P1: AsRef<Path>, P2: AsRef<Path>>(
    repo_root: P1,
    path: P2,
) -> VcsResult<bool> {
    let path = path.as_ref();
    let worktrees = list_worktrees(repo_root).await?;

    // Normalize the path for comparison
    let normalized_path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());

    for (worktree_path, _head, _branch, _is_detached, is_main) in worktrees {
        let worktree_path_buf = PathBuf::from(&worktree_path);
        let normalized_worktree = worktree_path_buf
            .canonicalize()
            .unwrap_or(worktree_path_buf);

        if normalized_path == normalized_worktree {
            // Found the path in worktree list
            // Return true only if it's NOT the main worktree
            return Ok(!is_main);
        }
    }

    // Path not found in worktree list
    Ok(false)
}

/// Count commits ahead of base branch.
///
/// Returns the number of commits that `worktree_branch` has ahead of `base_branch`.
/// Uses `git rev-list --count <base>..<worktree_branch>` to get the count.
///
/// # Arguments
/// * `cwd` - Working directory (can be worktree or main repo)
/// * `base_branch` - Base branch name (e.g., "main", "master")
/// * `worktree_branch` - Worktree branch name
///
/// # Returns
/// The number of commits ahead, or 0 if branches are at the same commit or on error.
pub async fn count_commits_ahead<P: AsRef<Path>>(
    cwd: P,
    base_branch: &str,
    worktree_branch: &str,
) -> VcsResult<usize> {
    let range = format!("{}..{}", base_branch, worktree_branch);
    let output = run_git(&["rev-list", "--count", &range], cwd).await?;
    let count = output
        .trim()
        .parse::<usize>()
        .map_err(|e| VcsError::git_command(format!("Invalid count: {}", e)))?;
    Ok(count)
}

/// True exactly when [`run_worktree_teardown`] would execute `.wt/teardown`.
///
/// The same follow-symlink `exists` / `is_file` / execute-bit checks the runner
/// makes, so a preview's `teardown_script_present` cannot disagree with what
/// the delete actually does.
pub fn teardown_script_would_run(worktree_path: &Path) -> bool {
    let teardown_script = worktree_path.join(".wt").join("teardown");
    if !teardown_script.exists() || !teardown_script.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(&teardown_script)
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Execute the worktree teardown script if it exists and is executable.
///
/// Checks for `<worktree>/.wt/teardown` and executes it in the worktree directory.
/// Sets the `ROOT_WORKTREE_PATH` environment variable to the repository root path.
///
/// # Arguments
/// * `repo_root` - Path to the repository root directory
/// * `worktree_path` - Path to the worktree directory being removed
///
/// # Returns
/// Ok(()) if teardown script doesn't exist or executes successfully, Err() if teardown script fails.
pub async fn run_worktree_teardown<P1: AsRef<Path>, P2: AsRef<Path>>(
    repo_root: P1,
    worktree_path: P2,
) -> VcsResult<()> {
    let repo_root = repo_root.as_ref();
    let worktree_path = worktree_path.as_ref();
    let teardown_script = worktree_path.join(".wt").join("teardown");

    if !teardown_script.exists() {
        debug!(
            worktree = %worktree_path.display(),
            teardown_script = %teardown_script.display(),
            "Teardown script not found, skipping"
        );
        return Ok(());
    }

    if !teardown_script.is_file() {
        debug!(
            worktree = %worktree_path.display(),
            teardown_script = %teardown_script.display(),
            "Teardown path exists but is not a regular file, skipping"
        );
        return Ok(());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = std::fs::metadata(&teardown_script).map_err(|e| {
            VcsError::git_command(format!(
                "Failed to read teardown script metadata at {}: {}",
                teardown_script.display(),
                e
            ))
        })?;
        let mode = metadata.permissions().mode();
        if mode & 0o111 == 0 {
            debug!(
                worktree = %worktree_path.display(),
                teardown_script = %teardown_script.display(),
                mode = format_args!("{:o}", mode),
                "Teardown script is not executable, skipping"
            );
            return Ok(());
        }
    }

    info!(
        worktree = %worktree_path.display(),
        teardown_script = %teardown_script.display(),
        "Executing worktree teardown script"
    );

    let output = Command::new(&teardown_script)
        .current_dir(worktree_path)
        .env("ROOT_WORKTREE_PATH", repo_root)
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| {
            VcsError::git_command(format!(
                "Failed to execute teardown script {}: {}",
                teardown_script.display(),
                e
            ))
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let exit_code = output.status.code().unwrap_or(-1);
        return Err(VcsError::git_command(format!(
            "Teardown script failed with exit code {} at {}\nstdout: {}\nstderr: {}",
            exit_code,
            teardown_script.display(),
            stdout,
            stderr
        )));
    }

    info!(
        worktree = %worktree_path.display(),
        teardown_script = %teardown_script.display(),
        "Worktree teardown script completed successfully"
    );
    Ok(())
}

/// Bounded observability record for one `.wt/setup` invocation.
///
/// Deliberately observability only: nothing in it is a workflow-control input.
/// Preparation routing is decided by the setup command's exit status, never by
/// how long it took or what it printed, so an elapsed time that looks slow can
/// never change which phase runs next.
///
/// It exists as a return value rather than as tracing output alone so the
/// start/completion contract is assertable instead of grep-able.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorktreeSetupReport {
    /// True when a `.wt/setup` script existed and was executed.
    pub ran: bool,
    /// Ordered diagnostics emitted for this invocation.
    ///
    /// Bounded to one start diagnostic plus one completion diagnostic; a
    /// failure reports its single diagnostic through the returned error
    /// instead, so no invocation can emit a duplicate lifecycle line.
    pub diagnostics: Vec<String>,
    /// Wall-clock duration of the setup command, when it ran to completion.
    pub elapsed: Option<std::time::Duration>,
}

/// The single start diagnostic for one `.wt/setup` invocation.
pub fn worktree_setup_start_diagnostic(worktree_path: &Path) -> String {
    format!("Worktree setup started: .wt/setup in {:?}", worktree_path)
}

/// The single completion diagnostic, carrying elapsed duration.
pub fn worktree_setup_completed_diagnostic(
    worktree_path: &Path,
    elapsed: std::time::Duration,
) -> String {
    format!(
        "Worktree setup completed in {:.1}s: .wt/setup in {:?}",
        elapsed.as_secs_f64(),
        worktree_path
    )
}

/// The single failure diagnostic, naming the failed preparation step.
fn worktree_setup_failed_diagnostic(
    worktree_path: &Path,
    elapsed: std::time::Duration,
    exit_code: i32,
    stdout: &str,
    stderr: &str,
) -> String {
    format!(
        "Worktree setup failed after {:.1}s: .wt/setup in {:?} exited with code {}\nstdout: {}\nstderr: {}",
        elapsed.as_secs_f64(),
        worktree_path,
        exit_code,
        stdout,
        stderr
    )
}

/// Execute the worktree setup script if it exists.
///
/// Checks for `.wt/setup` in the repository root and executes it in the worktree directory.
/// Sets the `ROOT_WORKTREE_PATH` environment variable to the repository root path.
///
/// # Arguments
/// * `repo_root` - Path to the repository root directory
/// * `worktree_path` - Path to the newly created worktree directory
///
/// # Returns
/// The invocation's [`WorktreeSetupReport`] when the script is absent or
/// succeeds; `Err` carrying the actionable failure diagnostic when it fails.
pub async fn run_worktree_setup<P1: AsRef<Path>, P2: AsRef<Path>>(
    repo_root: P1,
    worktree_path: P2,
) -> VcsResult<WorktreeSetupReport> {
    let repo_root = repo_root.as_ref();
    let worktree_path = worktree_path.as_ref();

    // Check if .wt/setup exists in the repository root
    let setup_script = repo_root.join(".wt").join("setup");

    if !setup_script.exists() {
        debug!(
            "Setup script not found at {:?}, skipping setup",
            setup_script
        );
        return Ok(WorktreeSetupReport::default());
    }

    info!(
        "Found setup script at {:?}, executing in worktree {:?}",
        setup_script, worktree_path
    );

    // Make sure the script is executable (Unix only)
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = std::fs::metadata(&setup_script).map_err(|e| {
            VcsError::git_command(format!("Failed to read setup script metadata: {}", e))
        })?;
        let mut permissions = metadata.permissions();
        // Add execute permission for owner, group, and others
        permissions.set_mode(permissions.mode() | 0o111);
        std::fs::set_permissions(&setup_script, permissions).map_err(|e| {
            VcsError::git_command(format!("Failed to set setup script permissions: {}", e))
        })?;
    }

    // Execute the setup script
    debug!(
        module = module_path!(),
        "Executing setup script: {:?} (cwd: {:?}, env: ROOT_WORKTREE_PATH={:?})",
        setup_script,
        worktree_path,
        repo_root
    );

    // The start diagnostic is emitted before the command so a setup that runs
    // for minutes is visibly alive from its first moment rather than only once
    // it returns.
    let start_diagnostic = worktree_setup_start_diagnostic(worktree_path);
    info!("{}", start_diagnostic);

    let started_at = std::time::Instant::now();
    let output = Command::new(&setup_script)
        .current_dir(worktree_path)
        .env("ROOT_WORKTREE_PATH", repo_root)
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| VcsError::git_command(format!("Failed to execute setup script: {}", e)))?;
    let elapsed = started_at.elapsed();

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let exit_code = output.status.code().unwrap_or(-1);
        let failure_diagnostic =
            worktree_setup_failed_diagnostic(worktree_path, elapsed, exit_code, &stdout, &stderr);
        warn!("{}", failure_diagnostic);
        return Err(VcsError::git_command(failure_diagnostic));
    }

    let completed_diagnostic = worktree_setup_completed_diagnostic(worktree_path, elapsed);
    info!("{}", completed_diagnostic);

    Ok(WorktreeSetupReport {
        ran: true,
        diagnostics: vec![start_diagnostic, completed_diagnostic],
        elapsed: Some(elapsed),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn valid_cwd_facts(path: &Path) -> WorktreeCommandCwdFacts {
        WorktreeCommandCwdFacts {
            path_exists: true,
            is_directory: true,
            has_git_metadata: true,
            resolved_toplevel: Some(path.to_path_buf()),
            registered_worktrees: vec![RegisteredWorktreePath {
                path: path.to_path_buf(),
                is_main: false,
            }],
        }
    }

    #[test]
    fn validate_worktree_command_cwd_facts_accepts_valid_registered_worktree() {
        let path = PathBuf::from("/repo/wt");
        let facts = valid_cwd_facts(&path);

        assert_eq!(validate_worktree_command_cwd_facts(&path, &facts), Ok(()));
    }

    #[test]
    fn validate_worktree_command_cwd_facts_rejects_missing_path() {
        let path = PathBuf::from("/repo/wt");
        let mut facts = valid_cwd_facts(&path);
        facts.path_exists = false;

        assert!(matches!(
            validate_worktree_command_cwd_facts(&path, &facts),
            Err(WorktreeCommandCwdValidationError::MissingPath { path: failed }) if failed == path
        ));
    }

    #[test]
    fn validate_worktree_command_cwd_facts_rejects_non_directory() {
        let path = PathBuf::from("/repo/wt");
        let mut facts = valid_cwd_facts(&path);
        facts.is_directory = false;

        assert!(matches!(
            validate_worktree_command_cwd_facts(&path, &facts),
            Err(WorktreeCommandCwdValidationError::NotDirectory { path: failed }) if failed == path
        ));
    }

    #[test]
    fn validate_worktree_command_cwd_facts_rejects_non_git_path() {
        let path = PathBuf::from("/repo/wt");
        let mut facts = valid_cwd_facts(&path);
        facts.has_git_metadata = false;

        assert!(matches!(
            validate_worktree_command_cwd_facts(&path, &facts),
            Err(WorktreeCommandCwdValidationError::MissingGitMetadata { path: failed }) if failed == path
        ));
    }

    #[test]
    fn validate_worktree_command_cwd_facts_rejects_toplevel_mismatch() {
        let path = PathBuf::from("/repo/wt");
        let mut facts = valid_cwd_facts(&path);
        facts.resolved_toplevel = Some(PathBuf::from("/repo/other"));

        assert!(matches!(
            validate_worktree_command_cwd_facts(&path, &facts),
            Err(WorktreeCommandCwdValidationError::ToplevelMismatch { expected, actual })
                if expected == path && actual == Path::new("/repo/other")
        ));
    }

    #[test]
    fn validate_worktree_command_cwd_facts_rejects_unregistered_path() {
        let path = PathBuf::from("/repo/wt");
        let mut facts = valid_cwd_facts(&path);
        facts.registered_worktrees.clear();

        assert!(matches!(
            validate_worktree_command_cwd_facts(&path, &facts),
            Err(WorktreeCommandCwdValidationError::NotRegistered { path: failed }) if failed == path
        ));
    }

    #[test]
    fn validate_worktree_command_cwd_facts_rejects_main_worktree() {
        let path = PathBuf::from("/repo/wt");
        let mut facts = valid_cwd_facts(&path);
        facts.registered_worktrees[0].is_main = true;

        assert!(matches!(
            validate_worktree_command_cwd_facts(&path, &facts),
            Err(WorktreeCommandCwdValidationError::MainWorktree { path: failed }) if failed == path
        ));
    }

    #[tokio::test]
    async fn validate_worktree_command_cwd_accepts_real_materialized_worktree() {
        let temp_dir = TempDir::new().unwrap();
        init_git_repo_with_commit(temp_dir.path()).await;
        let worktree_path = temp_dir.path().join("worktrees").join("valid-wt");
        std::fs::create_dir_all(worktree_path.parent().unwrap()).unwrap();
        worktree_add(
            temp_dir.path(),
            worktree_path.to_str().unwrap(),
            "valid-wt-branch",
            "HEAD",
        )
        .await
        .unwrap();

        let result = validate_worktree_command_cwd(temp_dir.path(), &worktree_path).await;

        assert!(
            result.is_ok(),
            "expected valid worktree cwd, got {result:?}"
        );
        let _ = worktree_remove(temp_dir.path(), worktree_path.to_str().unwrap()).await;
    }

    async fn init_git_repo_with_commit(repo: &Path) {
        let init = Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(repo)
            .output()
            .await
            .unwrap();
        assert!(init.status.success(), "git init failed: {init:?}");
        Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(repo)
            .output()
            .await
            .unwrap();
        Command::new("git")
            .args(["config", "user.name", "Test User"])
            .current_dir(repo)
            .output()
            .await
            .unwrap();
        std::fs::write(repo.join("README.md"), "test").unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(repo)
            .output()
            .await
            .unwrap();
        let commit = Command::new("git")
            .args(["commit", "-m", "Initial commit"])
            .current_dir(repo)
            .output()
            .await
            .unwrap();
        assert!(commit.status.success(), "git commit failed: {commit:?}");
    }

    #[test]
    fn test_worktree_add_error_classification() {
        // Test PathExists
        let stderr = "fatal: '/path/to/worktree' already exists";
        assert_eq!(
            WorktreeAddFailure::classify(stderr),
            WorktreeAddFailure::PathExists
        );

        // Test BranchDuplicate
        let stderr = "fatal: 'my-branch' is already checked out at '/other/path'";
        assert_eq!(
            WorktreeAddFailure::classify(stderr),
            WorktreeAddFailure::BranchDuplicate
        );

        // Test BranchExists
        let stderr = "fatal: a branch named 'my-branch' already exists";
        assert_eq!(
            WorktreeAddFailure::classify(stderr),
            WorktreeAddFailure::BranchExists
        );

        // Test InvalidReference
        let stderr = "fatal: invalid reference: nonexistent-branch";
        assert_eq!(
            WorktreeAddFailure::classify(stderr),
            WorktreeAddFailure::InvalidReference
        );

        // Test PermissionDenied
        let stderr = "fatal: could not create worktree: Permission denied";
        assert_eq!(
            WorktreeAddFailure::classify(stderr),
            WorktreeAddFailure::PermissionDenied
        );

        // Test Unknown
        let stderr = "fatal: some other error";
        assert_eq!(
            WorktreeAddFailure::classify(stderr),
            WorktreeAddFailure::Unknown
        );
    }

    // ---------------------------------------------------------------------
    // Worktree-add path-collision refusal (verification-id: collision-refusal)
    // ---------------------------------------------------------------------

    /// Scripted Git for `worktree_add_with`: returns queued responses in order
    /// and records every invocation, so a test can prove which Git commands
    /// recovery did (and did not) issue.
    struct ScriptedGit {
        responses: std::collections::VecDeque<VcsResult<String>>,
        calls: Vec<Vec<String>>,
    }

    impl ScriptedGit {
        fn new(responses: Vec<VcsResult<String>>) -> Self {
            Self {
                responses: responses.into(),
                calls: Vec::new(),
            }
        }
    }

    impl WorktreeAddGit for ScriptedGit {
        async fn git(&mut self, args: &[&str]) -> VcsResult<String> {
            self.calls
                .push(args.iter().map(|arg| arg.to_string()).collect());
            self.responses
                .pop_front()
                .unwrap_or_else(|| panic!("unexpected extra git invocation: {args:?}"))
        }
    }

    fn git_failure(args: &[&str], stderr: &str) -> VcsError {
        VcsError::Command {
            backend: crate::vcs::VcsBackend::Git,
            message: "git command failed".to_string(),
            command: Some(format!("git {}", args.join(" "))),
            working_dir: Some(PathBuf::from("/repo")),
            stderr: Some(stderr.to_string()),
            stdout: Some("original-stdout".to_string()),
        }
    }

    fn add_new_args<'a>(path: &'a str, branch: &'a str) -> Vec<&'a str> {
        vec!["worktree", "add", path, "-b", branch, "HEAD"]
    }

    fn owned(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| arg.to_string()).collect()
    }

    /// Recursive, link-aware snapshot of every entry under `root`: relative
    /// path, kind, bytes (files), link target (symlinks), and inode identity.
    fn snapshot(root: &Path) -> Vec<(PathBuf, String, Vec<u8>, u64)> {
        use std::os::unix::fs::MetadataExt;
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(path) = stack.pop() {
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let rel = path.strip_prefix(root).unwrap().to_path_buf();
            if meta.file_type().is_symlink() {
                let target = std::fs::read_link(&path).unwrap();
                out.push((
                    rel,
                    "symlink".into(),
                    target.to_string_lossy().into_owned().into_bytes(),
                    meta.ino(),
                ));
            } else if meta.is_dir() {
                out.push((rel, "dir".into(), Vec::new(), meta.ino()));
                for entry in std::fs::read_dir(&path).unwrap() {
                    stack.push(entry.unwrap().path());
                }
            } else {
                out.push((
                    rel,
                    "file".into(),
                    std::fs::read(&path).unwrap(),
                    meta.ino(),
                ));
            }
        }
        out.sort();
        out
    }

    #[derive(Clone, Copy, Debug)]
    enum Destination {
        Directory,
        RegularFile,
        SymlinkToDirectory,
    }

    /// Builds a colliding destination with sentinel content inside `base`.
    /// Returns (destination, link target dir when the destination is a link).
    fn make_destination(base: &Path, kind: Destination) -> (PathBuf, PathBuf) {
        let destination = base.join("wt");
        let target = base.join("link-target");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("target-sentinel"), b"target bytes").unwrap();
        match kind {
            Destination::Directory => {
                std::fs::create_dir_all(destination.join("nested")).unwrap();
                std::fs::write(destination.join("sentinel"), b"unrelated bytes").unwrap();
                std::fs::write(destination.join("nested/deep"), b"deep bytes").unwrap();
                std::os::unix::fs::symlink(&target, destination.join("inner-link")).unwrap();
            }
            Destination::RegularFile => {
                std::fs::write(&destination, b"regular file bytes").unwrap();
            }
            Destination::SymlinkToDirectory => {
                std::os::unix::fs::symlink(&target, &destination).unwrap();
            }
        }
        (destination, target)
    }

    /// Path collisions are terminal for every destination shape, whether Git
    /// would list the path as registered or not, and even when registration
    /// cannot be determined: exactly one Git invocation (the original add) is
    /// issued — no `worktree list`, `worktree prune`, retry, or attach — and the
    /// entry, its contents, and any link target are untouched.
    #[cfg(unix)]
    #[tokio::test]
    async fn path_collision_is_terminal_and_preserves_every_destination_shape() {
        for kind in [
            Destination::Directory,
            Destination::RegularFile,
            Destination::SymlinkToDirectory,
        ] {
            let temp_dir = TempDir::new().unwrap();
            let (destination, _target) = make_destination(temp_dir.path(), kind);
            let before = snapshot(temp_dir.path());
            let path = destination.to_str().unwrap();
            let add = add_new_args(path, "wt-branch");
            let stderr = format!("fatal: '{path}' already exists");

            // A scripted registry answer is queued after the add failure; a
            // registered-path response, an unregistered one, and a listing
            // failure must all go unread.
            for registry in [
                Ok(format!("worktree {path}\nHEAD abc\nbranch refs/heads/x\n")),
                Ok("worktree /repo\nHEAD abc\nbranch refs/heads/main\n".to_string()),
                Err(git_failure(&["worktree", "list"], "fatal: cannot list")),
            ] {
                let mut git = ScriptedGit::new(vec![Err(git_failure(&add, &stderr)), registry]);

                let err = worktree_add_with(&mut git, path, "wt-branch", "HEAD")
                    .await
                    .expect_err("path collision must be refused");

                assert_eq!(
                    git.calls,
                    vec![owned(&add)],
                    "{kind:?}: only the original add may run"
                );
                match err {
                    VcsError::Command {
                        message,
                        command,
                        stderr: err_stderr,
                        stdout,
                        ..
                    } => {
                        assert!(
                            message.contains("classified as: path already exists"),
                            "{message}"
                        );
                        assert!(message.contains(path), "{message}");
                        assert!(message.contains("no cleanup was attempted"), "{message}");
                        assert!(!message.to_lowercase().contains("retry"), "{message}");
                        assert!(!message.to_lowercase().contains("prune"), "{message}");
                        assert_eq!(
                            command.as_deref(),
                            Some(format!("git {}", add.join(" ")).as_str())
                        );
                        assert_eq!(err_stderr.as_deref(), Some(stderr.as_str()));
                        assert_eq!(stdout.as_deref(), Some("original-stdout"));
                    }
                    other => panic!("expected VcsError::Command, got {other:?}"),
                }
                assert_eq!(snapshot(temp_dir.path()), before, "{kind:?}: entry changed");
            }
        }
    }

    /// Real Git: an unregistered directory with unrelated content at the
    /// destination is refused, the entry and its sentinel bytes keep their
    /// identity, the repository's worktree registry and branches are not
    /// mutated, and no branch is created.
    #[cfg(unix)]
    #[tokio::test]
    async fn unregistered_destination_is_not_ours_to_remove() {
        let temp_dir = TempDir::new().unwrap();
        init_git_repo_with_commit(temp_dir.path()).await;
        let outside = TempDir::new().unwrap();
        let (destination, _target) = make_destination(outside.path(), Destination::Directory);
        let before = snapshot(outside.path());
        let registry_before = list_worktrees(temp_dir.path()).await.unwrap();
        let refs_before = run_git(&["for-each-ref"], temp_dir.path()).await.unwrap();
        let admin_dir = temp_dir.path().join(".git/worktrees");
        assert!(!admin_dir.exists());

        let result = worktree_add(
            temp_dir.path(),
            destination.to_str().unwrap(),
            "collision-branch",
            "HEAD",
        )
        .await;

        let err = result.expect_err("existing unregistered destination must be refused");
        let VcsError::Command {
            message, stderr, ..
        } = err
        else {
            panic!("expected VcsError::Command");
        };
        assert!(message.contains("no cleanup was attempted"), "{message}");
        assert!(message.contains(destination.to_str().unwrap()), "{message}");
        assert!(stderr.unwrap_or_default().contains("already exists"));
        assert_eq!(snapshot(outside.path()), before);
        assert_eq!(
            list_worktrees(temp_dir.path()).await.unwrap(),
            registry_before
        );
        // `git worktree add -b` itself creates the branch before it notices the
        // non-empty destination; that is the original add's own effect. Recovery
        // must add nothing beyond it (no prune, retry, or attach side effects).
        let refs_after = run_git(&["for-each-ref"], temp_dir.path()).await.unwrap();
        let extra: Vec<&str> = refs_after
            .lines()
            .filter(|line| !refs_before.lines().any(|before| before == *line))
            .collect();
        assert!(
            extra.is_empty()
                || (extra.len() == 1 && extra[0].ends_with("refs/heads/collision-branch")),
            "unexpected ref changes: {extra:?}"
        );
        for line in refs_before.lines() {
            assert!(
                refs_after.lines().any(|after| after == line),
                "ref lost: {line}"
            );
        }
        assert!(!admin_dir.exists(), "no worktree metadata may be created");
    }

    /// Control: BranchExists with the branch unattached attaches it at the same
    /// destination — and that is the only recovery issued.
    #[tokio::test]
    async fn branch_exists_unattached_is_attached_without_cleanup() {
        let add = add_new_args("/wt", "feature");
        let mut git = ScriptedGit::new(vec![
            Err(git_failure(
                &add,
                "fatal: a branch named 'feature' already exists",
            )),
            Ok("worktree /repo\nHEAD abc\nbranch refs/heads/main\n".to_string()),
            Ok(String::new()),
        ]);

        worktree_add_with(&mut git, "/wt", "feature", "HEAD")
            .await
            .expect("unattached existing branch is attached");

        assert_eq!(
            git.calls,
            vec![
                owned(&add),
                owned(&["worktree", "list", "--porcelain"]),
                owned(&["worktree", "add", "/wt", "feature"]),
            ]
        );
    }

    /// Control: BranchExists with the branch checked out elsewhere is refused
    /// without attaching.
    #[tokio::test]
    async fn branch_exists_checked_out_elsewhere_is_refused() {
        let add = add_new_args("/wt", "feature");
        let mut git = ScriptedGit::new(vec![
            Err(git_failure(&add, "fatal: a branch named 'feature' already exists")),
            Ok("worktree /repo\nHEAD abc\nbranch refs/heads/main\n\nworktree /other\nHEAD def\nbranch refs/heads/feature\n".to_string()),
        ]);

        let err = worktree_add_with(&mut git, "/wt", "feature", "HEAD")
            .await
            .expect_err("checked-out branch must not be attached");

        assert_eq!(
            git.calls,
            vec![owned(&add), owned(&["worktree", "list", "--porcelain"])]
        );
        let VcsError::Command { message, .. } = err else {
            panic!("expected VcsError::Command");
        };
        assert!(message.contains("branch already exists"), "{message}");
    }

    /// An attach that fails — even with a path collision — authorizes no
    /// cleanup: both diagnostics are preserved and nothing further runs.
    #[tokio::test]
    async fn attach_failure_preserves_both_diagnostics_and_never_cleans_up() {
        let add = add_new_args("/wt", "feature");
        let attach = ["worktree", "add", "/wt", "feature"];
        let mut git = ScriptedGit::new(vec![
            Err(git_failure(
                &add,
                "fatal: a branch named 'feature' already exists",
            )),
            Ok("worktree /repo\nHEAD abc\nbranch refs/heads/main\n".to_string()),
            Err(git_failure(&attach, "fatal: '/wt' already exists")),
        ]);

        let err = worktree_add_with(&mut git, "/wt", "feature", "HEAD")
            .await
            .expect_err("failed attach is reported");

        assert_eq!(
            git.calls.len(),
            3,
            "no cleanup or retry after attach: {:?}",
            git.calls
        );
        let VcsError::Command {
            message, stderr, ..
        } = err
        else {
            panic!("expected VcsError::Command");
        };
        assert!(
            message.contains("Existing-branch attach also failed"),
            "{message}"
        );
        let stderr = stderr.unwrap_or_default();
        assert!(
            stderr.contains("a branch named 'feature' already exists"),
            "{stderr}"
        );
        assert!(stderr.contains("'/wt' already exists"), "{stderr}");
    }

    /// Control: a fresh add succeeds with a single Git invocation.
    #[tokio::test]
    async fn fresh_add_succeeds_with_single_invocation() {
        let add = add_new_args("/wt", "feature");
        let mut git = ScriptedGit::new(vec![Ok(String::new())]);

        worktree_add_with(&mut git, "/wt", "feature", "HEAD")
            .await
            .expect("fresh add succeeds");

        assert_eq!(git.calls, vec![owned(&add)]);
    }

    #[tokio::test]
    async fn test_worktree_add_retry_preserves_error() {
        let temp_dir = TempDir::new().unwrap();

        // Initialize git repo
        let init = Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(temp_dir.path())
            .output()
            .await;
        if init.is_err() {
            return; // Skip if git not available
        }

        let _ = Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(temp_dir.path())
            .output()
            .await;
        let _ = Command::new("git")
            .args(["config", "user.name", "Test User"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        // Create initial commit
        std::fs::write(temp_dir.path().join("README.md"), "test").unwrap();
        let _ = Command::new("git")
            .args(["add", "."])
            .current_dir(temp_dir.path())
            .output()
            .await;
        let _ = Command::new("git")
            .args(["commit", "-m", "Initial commit"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        // Try to create a worktree with an invalid base commit
        let worktree_path = temp_dir.path().join("worktrees").join("test-wt");
        std::fs::create_dir_all(worktree_path.parent().unwrap()).unwrap();

        let result = worktree_add(
            temp_dir.path(),
            worktree_path.to_str().unwrap(),
            "test-branch",
            "nonexistent-commit",
        )
        .await;

        // Should fail with InvalidReference classification
        assert!(result.is_err());
        let err = result.unwrap_err();

        match err {
            VcsError::Command { message, .. } => {
                // Error message should contain classification
                assert!(
                    message.contains("invalid reference") || message.contains("classified as"),
                    "Expected error message to contain classification info, got: {}",
                    message
                );
            }
            _ => panic!("Expected VcsError::Command"),
        }
    }

    #[tokio::test]
    async fn test_worktree_add_with_oso_session_branch() {
        let temp_dir = TempDir::new().unwrap();

        // Initialize git repo
        let init = Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(temp_dir.path())
            .output()
            .await;
        if init.is_err() {
            return; // Skip if git not available
        }

        let _ = Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(temp_dir.path())
            .output()
            .await;
        let _ = Command::new("git")
            .args(["config", "user.name", "Test User"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        // Create initial commit
        std::fs::write(temp_dir.path().join("README.md"), "test").unwrap();
        let _ = Command::new("git")
            .args(["add", "."])
            .current_dir(temp_dir.path())
            .output()
            .await;
        let _ = Command::new("git")
            .args(["commit", "-m", "Initial commit"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        // Generate unique branch name
        use crate::vcs::git::commands::basic::generate_unique_branch_name;
        let branch_name = generate_unique_branch_name(temp_dir.path(), "oso-session", 10)
            .await
            .unwrap();

        // Create worktree with the oso-session branch
        let worktree_path = temp_dir.path().join("worktrees").join(&branch_name);
        std::fs::create_dir_all(worktree_path.parent().unwrap()).unwrap();

        let result = worktree_add(
            temp_dir.path(),
            worktree_path.to_str().unwrap(),
            &branch_name,
            "HEAD",
        )
        .await;
        assert!(result.is_ok());

        // Verify worktree exists
        assert!(worktree_path.exists());

        // Verify branch exists and is not detached
        let branch_check = Command::new("git")
            .args([
                "show-ref",
                "--verify",
                &format!("refs/heads/{}", branch_name),
            ])
            .current_dir(temp_dir.path())
            .output()
            .await
            .unwrap();
        assert!(branch_check.status.success());

        // Verify worktree is on the correct branch (not detached)
        let branch_output = Command::new("git")
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .current_dir(&worktree_path)
            .output()
            .await
            .unwrap();
        let current_branch = String::from_utf8_lossy(&branch_output.stdout);
        assert_eq!(current_branch.trim(), branch_name);
        assert_ne!(current_branch.trim(), "HEAD"); // Not detached

        // Cleanup
        let _ = worktree_remove(temp_dir.path(), worktree_path.to_str().unwrap()).await;
    }

    #[tokio::test]
    async fn test_worktree_add_existing_branch_attach_success() {
        let temp_dir = TempDir::new().unwrap();

        // Initialize git repo
        let init = Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(temp_dir.path())
            .output()
            .await;
        if init.is_err() {
            return; // Skip if git not available
        }

        let _ = Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(temp_dir.path())
            .output()
            .await;
        let _ = Command::new("git")
            .args(["config", "user.name", "Test User"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        // Create initial commit
        std::fs::write(temp_dir.path().join("README.md"), "test").unwrap();
        let _ = Command::new("git")
            .args(["add", "."])
            .current_dir(temp_dir.path())
            .output()
            .await;
        let _ = Command::new("git")
            .args(["commit", "-m", "Initial commit"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        // Create a branch manually (not checked out in any worktree)
        let _ = Command::new("git")
            .args(["branch", "existing-branch"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        // Try to create a worktree with -b flag for a branch that already exists
        // This should fail initially but then succeed by attaching the existing branch
        let worktree_path = temp_dir.path().join("worktrees").join("test-wt");
        std::fs::create_dir_all(worktree_path.parent().unwrap()).unwrap();

        let result = worktree_add(
            temp_dir.path(),
            worktree_path.to_str().unwrap(),
            "existing-branch",
            "HEAD",
        )
        .await;

        // Should succeed by attaching existing branch
        if let Err(e) = &result {
            eprintln!("Attach existing branch failed: {:?}", e);
        }
        assert!(
            result.is_ok(),
            "Expected to succeed by attaching existing branch"
        );

        // Verify worktree exists and is on the correct branch
        assert!(worktree_path.exists());

        let branch_output = Command::new("git")
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .current_dir(&worktree_path)
            .output()
            .await
            .unwrap();
        let current_branch = String::from_utf8_lossy(&branch_output.stdout);
        assert_eq!(current_branch.trim(), "existing-branch");

        // Cleanup
        let _ = worktree_remove(temp_dir.path(), worktree_path.to_str().unwrap()).await;
    }

    #[tokio::test]
    async fn test_worktree_add_existing_branch_attach_failure() {
        let temp_dir = TempDir::new().unwrap();

        // Initialize git repo
        let init = Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(temp_dir.path())
            .output()
            .await;
        if init.is_err() {
            return; // Skip if git not available
        }

        let _ = Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(temp_dir.path())
            .output()
            .await;
        let _ = Command::new("git")
            .args(["config", "user.name", "Test User"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        // Create initial commit
        std::fs::write(temp_dir.path().join("README.md"), "test").unwrap();
        let _ = Command::new("git")
            .args(["add", "."])
            .current_dir(temp_dir.path())
            .output()
            .await;
        let _ = Command::new("git")
            .args(["commit", "-m", "Initial commit"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        // Create a worktree with a branch (checked out)
        let worktree_path1 = temp_dir.path().join("worktrees").join("test-wt-1");
        std::fs::create_dir_all(worktree_path1.parent().unwrap()).unwrap();
        let _ = worktree_add(
            temp_dir.path(),
            worktree_path1.to_str().unwrap(),
            "existing-branch",
            "HEAD",
        )
        .await;

        // Try to create another worktree with the same branch name
        // This should fail because the branch is already checked out
        let worktree_path2 = temp_dir.path().join("worktrees").join("test-wt-2");
        std::fs::create_dir_all(worktree_path2.parent().unwrap()).unwrap();

        let result = worktree_add(
            temp_dir.path(),
            worktree_path2.to_str().unwrap(),
            "existing-branch",
            "HEAD",
        )
        .await;

        // Should fail because branch is already checked out
        assert!(
            result.is_err(),
            "Expected to fail when branch is already checked out"
        );

        // Verify error message contains classification
        if let Err(VcsError::Command { message, .. }) = &result {
            assert!(
                message.contains("branch") || message.contains("checked out"),
                "Expected error message to indicate branch is checked out, got: {}",
                message
            );
        }

        // Cleanup
        let _ = worktree_remove(temp_dir.path(), worktree_path1.to_str().unwrap()).await;
    }

    #[tokio::test]
    async fn test_list_worktrees() {
        let temp_dir = TempDir::new().unwrap();

        // Initialize git repo
        let init_result = Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(temp_dir.path())
            .output()
            .await;
        if init_result.is_err() {
            return; // Skip if git not available
        }

        let _ = Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(temp_dir.path())
            .output()
            .await;
        let _ = Command::new("git")
            .args(["config", "user.name", "Test User"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        // Create initial commit
        std::fs::write(temp_dir.path().join("README.md"), "test").unwrap();
        let _ = Command::new("git")
            .args(["add", "."])
            .current_dir(temp_dir.path())
            .output()
            .await;
        let _ = Command::new("git")
            .args(["commit", "-m", "Initial commit"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        // List worktrees (should have only main)
        let worktrees = list_worktrees(temp_dir.path()).await.unwrap();
        assert_eq!(worktrees.len(), 1);
        let (path, _head, branch, is_detached, is_main) = &worktrees[0];
        assert!(path.contains(temp_dir.path().to_str().unwrap()));
        assert_eq!(branch, "main");
        assert!(!is_detached);
        assert!(is_main);

        // Create a worktree
        let worktree_path = temp_dir.path().join("worktrees").join("test-wt");
        std::fs::create_dir_all(worktree_path.parent().unwrap()).unwrap();
        let _ = worktree_add(
            temp_dir.path(),
            worktree_path.to_str().unwrap(),
            "test-branch",
            "HEAD",
        )
        .await;

        // List worktrees again
        let worktrees = list_worktrees(temp_dir.path()).await.unwrap();
        assert_eq!(worktrees.len(), 2);

        // Cleanup
        let _ = worktree_remove(temp_dir.path(), worktree_path.to_str().unwrap()).await;
    }

    #[cfg(unix)]
    fn set_executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(path, permissions).unwrap();
    }

    async fn init_test_repo(temp_dir: &TempDir) {
        let init = Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(temp_dir.path())
            .output()
            .await;
        if init.is_err() {
            return;
        }

        let _ = Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(temp_dir.path())
            .output()
            .await;
        let _ = Command::new("git")
            .args(["config", "user.name", "Test User"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        std::fs::write(temp_dir.path().join("README.md"), "test").unwrap();
        let _ = Command::new("git")
            .args(["add", "."])
            .current_dir(temp_dir.path())
            .output()
            .await;
        let _ = Command::new("git")
            .args(["commit", "-m", "Initial commit"])
            .current_dir(temp_dir.path())
            .output()
            .await;
    }

    #[tokio::test]
    async fn test_worktree_remove_runs_teardown_before_removal() {
        let temp_dir = TempDir::new().unwrap();
        init_test_repo(&temp_dir).await;

        let worktree_path = temp_dir.path().join("worktrees").join("teardown-ok");
        std::fs::create_dir_all(worktree_path.parent().unwrap()).unwrap();
        worktree_add(
            temp_dir.path(),
            worktree_path.to_str().unwrap(),
            "teardown-ok",
            "HEAD",
        )
        .await
        .unwrap();

        let teardown_dir = worktree_path.join(".wt");
        std::fs::create_dir_all(&teardown_dir).unwrap();
        let teardown_script = teardown_dir.join("teardown");
        install_test_script(
            &teardown_script,
            "if [ \"$ROOT_WORKTREE_PATH\" = \"\" ]; then exit 9; fi\npwd > .teardown-cwd\nprintf 'ok' > .teardown-ran",
        );

        worktree_remove(temp_dir.path(), worktree_path.to_str().unwrap())
            .await
            .unwrap();

        assert!(!worktree_path.exists(), "worktree should be removed");
    }

    #[tokio::test]
    async fn test_worktree_remove_blocks_on_teardown_failure() {
        let temp_dir = TempDir::new().unwrap();
        init_test_repo(&temp_dir).await;

        let worktree_path = temp_dir.path().join("worktrees").join("teardown-fail");
        std::fs::create_dir_all(worktree_path.parent().unwrap()).unwrap();
        worktree_add(
            temp_dir.path(),
            worktree_path.to_str().unwrap(),
            "teardown-fail",
            "HEAD",
        )
        .await
        .unwrap();

        let teardown_dir = worktree_path.join(".wt");
        std::fs::create_dir_all(&teardown_dir).unwrap();
        let teardown_script = teardown_dir.join("teardown");
        install_test_script(&teardown_script, "printf 'boom' 1>&2\nexit 13");

        let err = worktree_remove(temp_dir.path(), worktree_path.to_str().unwrap())
            .await
            .unwrap_err();

        match err {
            VcsError::Command { message, .. } => {
                assert!(message.contains("Teardown script failed"));
            }
            other => panic!("unexpected error type: {other:?}"),
        }
        assert!(worktree_path.exists(), "worktree should be preserved");
    }

    #[tokio::test]
    async fn test_worktree_remove_skip_teardown_option_ignores_failure() {
        let temp_dir = TempDir::new().unwrap();
        init_test_repo(&temp_dir).await;

        let worktree_path = temp_dir.path().join("worktrees").join("teardown-skip");
        std::fs::create_dir_all(worktree_path.parent().unwrap()).unwrap();
        worktree_add(
            temp_dir.path(),
            worktree_path.to_str().unwrap(),
            "teardown-skip",
            "HEAD",
        )
        .await
        .unwrap();

        let teardown_dir = worktree_path.join(".wt");
        std::fs::create_dir_all(&teardown_dir).unwrap();
        let teardown_script = teardown_dir.join("teardown");
        std::fs::write(&teardown_script, "#!/bin/sh\nexit 99\n").unwrap();
        #[cfg(unix)]
        set_executable(&teardown_script);

        worktree_remove_with_options(
            temp_dir.path(),
            worktree_path.to_str().unwrap(),
            WorktreeRemoveOptions {
                skip_teardown: true,
            },
        )
        .await
        .unwrap();

        assert!(
            !worktree_path.exists(),
            "worktree should be removed with skip"
        );
    }

    #[tokio::test]
    async fn test_worktree_remove_skips_non_executable_teardown() {
        let temp_dir = TempDir::new().unwrap();
        init_test_repo(&temp_dir).await;

        let worktree_path = temp_dir.path().join("worktrees").join("teardown-nonexec");
        std::fs::create_dir_all(worktree_path.parent().unwrap()).unwrap();
        worktree_add(
            temp_dir.path(),
            worktree_path.to_str().unwrap(),
            "teardown-nonexec",
            "HEAD",
        )
        .await
        .unwrap();

        let teardown_dir = worktree_path.join(".wt");
        std::fs::create_dir_all(&teardown_dir).unwrap();
        let teardown_script = teardown_dir.join("teardown");
        std::fs::write(&teardown_script, "#!/bin/sh\nexit 77\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = std::fs::metadata(&teardown_script).unwrap().permissions();
            permissions.set_mode(0o644);
            std::fs::set_permissions(&teardown_script, permissions).unwrap();
        }

        worktree_remove(temp_dir.path(), worktree_path.to_str().unwrap())
            .await
            .unwrap();

        assert!(!worktree_path.exists(), "worktree should be removed");
    }

    fn record(path: &str, head: &str, branch: &str, detached: bool) -> WorktreeRecord {
        WorktreeRecord {
            path: PathBuf::from(path),
            head: head.to_string(),
            branch: branch.to_string(),
            detached,
        }
    }

    /// Paths used here do not exist on disk, so `canonicalize_if_possible`
    /// returns them unchanged and the decision table stays deterministic.
    const MISSING: bool = false;
    const PRESENT: bool = true;

    #[test]
    fn registered_supplied_path_on_the_expected_branch_is_used() {
        let records = vec![
            record("/repo", "aaa", "main", false),
            record("/wt/change-a", "bbb", "ws-change-a", false),
        ];

        let identity =
            classify_worktree_identity(&records, Path::new("/wt/change-a"), PRESENT, "ws-change-a");

        assert_eq!(
            identity,
            WorktreeIdentity::Supplied {
                path: PathBuf::from("/wt/change-a"),
                tip: "bbb".to_string(),
            }
        );
        assert_eq!(
            identity.resolved().map(|(_, tip)| tip.to_string()),
            Some("bbb".to_string())
        );
    }

    #[test]
    fn stale_path_with_one_exact_branch_match_is_rediscovered() {
        let records = vec![
            record("/repo", "aaa", "main", false),
            record("/wt/moved-change-a", "bbb", "ws-change-a", false),
        ];

        let identity =
            classify_worktree_identity(&records, Path::new("/wt/change-a"), MISSING, "ws-change-a");

        assert_eq!(
            identity,
            WorktreeIdentity::Rediscovered {
                path: PathBuf::from("/wt/moved-change-a"),
                tip: "bbb".to_string(),
            }
        );
    }

    #[test]
    fn missing_and_ambiguous_branch_matches_fail_closed() {
        let none = classify_worktree_identity(
            &[record("/repo", "aaa", "main", false)],
            Path::new("/wt/change-a"),
            MISSING,
            "ws-change-a",
        );
        assert!(matches!(none, WorktreeIdentity::Unsafe { .. }));

        let ambiguous = classify_worktree_identity(
            &[
                record("/wt/one", "bbb", "ws-change-a", false),
                record("/wt/two", "ccc", "ws-change-a", false),
            ],
            Path::new("/wt/change-a"),
            MISSING,
            "ws-change-a",
        );
        match ambiguous {
            WorktreeIdentity::Unsafe { reason } => {
                assert!(
                    reason.contains("Multiple registered worktrees"),
                    "{}",
                    reason
                )
            }
            other => panic!("expected unsafe identity, got {:?}", other),
        }
    }

    #[test]
    fn wrong_branch_and_detached_head_are_never_rediscovered() {
        let wrong_branch = classify_worktree_identity(
            &[
                record("/wt/change-a", "bbb", "ws-other", false),
                record("/wt/elsewhere", "ccc", "ws-change-a", false),
            ],
            Path::new("/wt/change-a"),
            PRESENT,
            "ws-change-a",
        );
        match wrong_branch {
            WorktreeIdentity::Unsafe { reason } => {
                assert!(reason.contains("has branch 'ws-other'"), "{}", reason)
            }
            other => panic!(
                "a registered path on the wrong branch must not silently resolve elsewhere, got {:?}",
                other
            ),
        }

        let detached = classify_worktree_identity(
            &[record("/wt/change-a", "bbb", "", true)],
            Path::new("/wt/change-a"),
            PRESENT,
            "ws-change-a",
        );
        match detached {
            WorktreeIdentity::Unsafe { reason } => {
                assert!(reason.contains("detached HEAD"), "{}", reason)
            }
            other => panic!("expected unsafe identity, got {:?}", other),
        }

        // A detached worktree also cannot satisfy rediscovery.
        let detached_rediscovery = classify_worktree_identity(
            &[record("/wt/elsewhere", "bbb", "ws-change-a", true)],
            Path::new("/wt/change-a"),
            MISSING,
            "ws-change-a",
        );
        assert!(matches!(
            detached_rediscovery,
            WorktreeIdentity::Unsafe { .. }
        ));
    }

    #[test]
    fn existing_but_unregistered_path_is_unsafe_rather_than_rediscovered() {
        // The path exists on disk but belongs to another repository, so
        // rediscovery must not quietly substitute a different worktree.
        let identity = classify_worktree_identity(
            &[record("/wt/elsewhere", "bbb", "ws-change-a", false)],
            Path::new("/wt/change-a"),
            PRESENT,
            "ws-change-a",
        );

        match identity {
            WorktreeIdentity::Unsafe { reason } => {
                assert!(
                    reason.contains("not registered in this repository"),
                    "{}",
                    reason
                )
            }
            other => panic!("expected unsafe identity, got {:?}", other),
        }
    }

    #[test]
    fn duplicate_registration_of_the_supplied_path_is_unsafe() {
        let identity = classify_worktree_identity(
            &[
                record("/wt/change-a", "bbb", "ws-change-a", false),
                record("/wt/change-a", "ccc", "ws-change-a", false),
            ],
            Path::new("/wt/change-a"),
            PRESENT,
            "ws-change-a",
        );
        assert!(matches!(identity, WorktreeIdentity::Unsafe { .. }));
    }

    #[tokio::test]
    async fn git_errors_surface_as_unsafe_identity() {
        // Not a git repository: `git worktree list` fails and the failure must
        // never be mistaken for "no worktrees registered".
        let temp = tempfile::TempDir::new().expect("tempdir");
        let identity =
            validate_worktree_identity(temp.path(), &temp.path().join("missing"), "ws-change-a")
                .await;

        match identity {
            WorktreeIdentity::Unsafe { reason } => {
                assert!(
                    reason.contains("Failed to read worktree metadata"),
                    "{}",
                    reason
                )
            }
            other => panic!("expected unsafe identity, got {:?}", other),
        }
    }

    // ── `.wt/setup` observability ──────────────────────────────────────────
    //
    // Integration evidence: these drive a real `.wt/setup` script through a real
    // OS process in a real temporary directory, which is exactly the boundary
    // the diagnostics describe.

    /// Write an executable `.wt/setup` test double into `repo_root`.
    /// Installs an executable `#!/bin/sh` test script at `path` that is safe
    /// to exec immediately. The script is written under a staging name and
    /// probed with `--cflx-probe` (a no-op guard ahead of `body`) before it is
    /// renamed into place: a child forked by a concurrent test while the write
    /// was open keeps a writer reference until it execs, so the first exec of
    /// a fresh script can fail with ETXTBSY. Once one exec succeeds no writer
    /// remains and none can appear (rename keeps the inode).
    fn install_test_script(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let mut staging_name = path.file_name().expect("script name").to_os_string();
        staging_name.push(".staging");
        let staging = path.with_file_name(staging_name);
        std::fs::write(
            &staging,
            format!(
                "#!/bin/sh\n[ \"$1\" = \"--cflx-probe\" ] && exit 0\n{}\n",
                body
            ),
        )
        .expect("write test script");
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o755))
            .expect("chmod test script");
        let mut ready = false;
        for _ in 0..1000 {
            match std::process::Command::new(&staging)
                .arg("--cflx-probe")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
            {
                Ok(_) => {
                    ready = true;
                    break;
                }
                Err(err) if err.raw_os_error() == Some(libc::ETXTBSY) => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(err) => panic!("test script probe failed: {err}"),
            }
        }
        assert!(ready, "test script stayed busy");
        std::fs::rename(&staging, path).expect("install test script");
    }

    fn write_setup_script(repo_root: &Path, body: &str) {
        let wt_dir = repo_root.join(".wt");
        std::fs::create_dir_all(&wt_dir).expect("create .wt");
        install_test_script(&wt_dir.join("setup"), body);
    }

    #[tokio::test]
    async fn worktree_setup_preparing_reports_start_then_completion_with_elapsed_time() {
        let repo = TempDir::new().expect("repo tempdir");
        let worktree = TempDir::new().expect("worktree tempdir");
        write_setup_script(repo.path(), "printf 'ready\\n' > setup-marker");

        let report = run_worktree_setup(repo.path(), worktree.path())
            .await
            .expect("setup script should succeed");

        assert!(report.ran, "an existing .wt/setup must be reported as run");
        assert!(
            worktree.path().join("setup-marker").exists(),
            "setup must run inside the worktree directory"
        );

        // Exactly one start diagnostic then exactly one completion diagnostic:
        // repeated polling must not multiply lifecycle lines.
        assert_eq!(report.diagnostics.len(), 2, "{:?}", report.diagnostics);
        assert_eq!(
            report.diagnostics[0],
            worktree_setup_start_diagnostic(worktree.path())
        );
        let elapsed = report
            .elapsed
            .expect("a completed run reports elapsed time");
        assert_eq!(
            report.diagnostics[1],
            worktree_setup_completed_diagnostic(worktree.path(), elapsed)
        );
        assert!(
            report.diagnostics[1].contains("completed in"),
            "the completion diagnostic must carry elapsed duration: {}",
            report.diagnostics[1]
        );
    }

    #[tokio::test]
    async fn worktree_setup_preparing_absent_script_emits_no_diagnostics() {
        let repo = TempDir::new().expect("repo tempdir");
        let worktree = TempDir::new().expect("worktree tempdir");

        let report = run_worktree_setup(repo.path(), worktree.path())
            .await
            .expect("a missing setup script is not a failure");

        assert!(!report.ran);
        assert!(report.diagnostics.is_empty());
        assert!(report.elapsed.is_none());
    }

    #[tokio::test]
    async fn worktree_setup_preparing_failure_is_actionable() {
        let repo = TempDir::new().expect("repo tempdir");
        let worktree = TempDir::new().expect("worktree tempdir");
        write_setup_script(repo.path(), "echo 'missing toolchain' >&2; exit 3");

        let error = run_worktree_setup(repo.path(), worktree.path())
            .await
            .expect_err("a non-zero setup exit must fail preparation");

        let message = error.to_string();
        assert!(
            message.contains("Worktree setup failed"),
            "failure must name the preparation step: {message}"
        );
        assert!(
            message.contains("exited with code 3"),
            "failure must carry the exit code: {message}"
        );
        assert!(
            message.contains("missing toolchain"),
            "failure must carry the script's own diagnosis: {message}"
        );
    }
}
