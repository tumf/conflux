//! Git worktree workspace management for parallel change execution.
//!
//! This module provides workspace creation, merge, and cleanup functionality
//! to enable parallel execution of changes in isolated Git worktrees.

pub mod commands;

use crate::config::OrchestratorConfig;
use crate::vcs::{
    VcsBackend, VcsError, VcsResult, VcsWarning, VerifiedCommitOutcome, Workspace, WorkspaceInfo,
    WorkspaceManager, WorkspaceStatus,
};
use async_trait::async_trait;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tokio::sync::Mutex;
use tracing::{debug, info, warn};

/// Represents a Git worktree for parallel execution
#[derive(Debug, Clone)]
pub struct GitWorkspace {
    /// Workspace name (branch name)
    pub name: String,
    /// Path to worktree directory
    pub path: PathBuf,
    /// Associated OpenSpec change ID
    pub change_id: String,
    /// Base commit workspace was created from
    pub base_revision: String,
    /// Current status
    pub status: WorkspaceStatus,
}

impl From<GitWorkspace> for Workspace {
    fn from(ws: GitWorkspace) -> Self {
        Workspace {
            name: ws.name,
            path: ws.path,
            change_id: ws.change_id,
            base_revision: ws.base_revision,
            status: ws.status,
        }
    }
}

/// Manages Git worktrees for parallel execution
pub struct GitWorkspaceManager {
    /// Base directory for creating worktrees
    base_dir: PathBuf,
    /// Repository root directory
    repo_root: PathBuf,
    /// Active workspaces
    workspaces: Vec<GitWorkspace>,
    /// Maximum concurrent workspaces
    max_concurrent: usize,
    /// Original branch name to return to after operations (with interior mutability)
    original_branch: Mutex<Option<String>>,
}

impl GitWorkspaceManager {
    /// Create a new Git workspace manager
    pub fn new(
        base_dir: PathBuf,
        repo_root: PathBuf,
        max_concurrent: usize,
        _config: OrchestratorConfig,
    ) -> Self {
        Self {
            base_dir,
            repo_root,
            workspaces: Vec::new(),
            max_concurrent,
            original_branch: Mutex::new(None),
        }
    }

    /// Get the list of active workspaces (Git-specific type)
    #[allow(dead_code)]
    pub fn git_workspaces(&self) -> &[GitWorkspace] {
        &self.workspaces
    }

    /// Check if Git is available and the repo is a Git repository
    #[allow(dead_code)]
    pub async fn check_git_available(&self) -> VcsResult<bool> {
        commands::check_git_repo(&self.repo_root).await
    }

    /// Check if working directory is clean (no uncommitted changes or untracked files).
    ///
    /// Returns a warning message if there are uncommitted changes, or None if clean.
    pub async fn check_clean_working_directory(&self) -> VcsResult<Option<VcsWarning>> {
        let (has_changes, status) = commands::has_uncommitted_changes(&self.repo_root).await?;

        if has_changes {
            let warning_msg = format!(
                "Warning: Uncommitted changes detected.\n\
                 Execution will continue, but uncommitted changes remain in your working directory.\n\
                 Consider committing or stashing if you need isolated workspaces.\n\n\
                 The following files have uncommitted changes:\n{}",
                if status.trim().is_empty() {
                    " (none listed)".to_string()
                } else {
                    format!("\n{}", status)
                }
            );
            Ok(Some(VcsWarning {
                title: "Uncommitted Changes Detected".to_string(),
                message: warning_msg,
            }))
        } else {
            Ok(None)
        }
    }

    /// Get the current commit hash
    pub async fn get_current_commit(&self) -> VcsResult<String> {
        commands::get_current_commit(&self.repo_root).await
    }

    /// Ensure the original branch is initialized (with interior mutability)
    /// and return the initialized branch name.
    pub async fn ensure_original_branch(&self) -> VcsResult<String> {
        let mut branch_guard = self.original_branch.lock().await;
        if branch_guard.is_none() {
            *branch_guard = match commands::get_current_branch(&self.repo_root).await? {
                Some(branch) => Some(branch),
                None => {
                    return Err(VcsError::git_command(
                        "Detached HEAD state detected. Checkout a branch before running.",
                    ))
                }
            };
        }

        branch_guard
            .clone()
            .ok_or_else(|| VcsError::git_command("Original branch not initialized"))
    }

    /// Create a new worktree for a change from a specific base commit
    pub async fn create_worktree(
        &mut self,
        change_id: &str,
        base_commit: Option<&str>,
    ) -> VcsResult<GitWorkspace> {
        // Ensure original branch is initialized
        let _ = self.ensure_original_branch().await?;

        // Use change_id directly as branch name (sanitized)
        let branch_name = change_id.replace(['/', '\\', ' '], "-");
        let worktree_path = self.base_dir.join(&branch_name);

        // Ensure base directory exists
        if !self.base_dir.exists() {
            std::fs::create_dir_all(&self.base_dir)?;
        }

        // Get base commit (use HEAD if not specified)
        let base = match base_commit {
            Some(commit) => commit.to_string(),
            None => self.get_current_commit().await?,
        };

        info!(
            "Creating worktree '{}' at {:?} from commit {}",
            branch_name,
            worktree_path,
            &base[..8.min(base.len())]
        );

        // Create worktree with new branch
        commands::worktree_add(
            &self.repo_root,
            worktree_path.to_str().unwrap(),
            &branch_name,
            &base,
        )
        .await?;

        // Execute setup script if it exists
        commands::run_worktree_setup(&self.repo_root, &worktree_path).await?;

        let workspace = GitWorkspace {
            name: branch_name,
            path: worktree_path,
            change_id: change_id.to_string(),
            base_revision: base,
            status: WorkspaceStatus::Created,
        };

        self.workspaces.push(workspace.clone());
        debug!("Created worktree: {:?}", workspace.name);

        Ok(workspace)
    }

    /// Update workspace status (Git-specific implementation)
    pub fn update_git_workspace_status(&mut self, workspace_name: &str, status: WorkspaceStatus) {
        if let Some(ws) = self
            .workspaces
            .iter_mut()
            .find(|w| w.name == workspace_name)
        {
            ws.status = status;
        }
    }

    /// Merge multiple workspace branches into the original branch (sequential merge).
    ///
    /// Returns the final commit hash after all merges.
    pub async fn merge_branches(&self, branch_names: &[String]) -> VcsResult<String> {
        if branch_names.is_empty() {
            return Err(VcsError::git_command("No branches to merge"));
        }

        // Ensure original branch is initialized
        let _ = self.ensure_original_branch().await?;

        // Determine the target for merge (clone to avoid holding the lock)
        let original = self
            .original_branch
            .lock()
            .await
            .as_ref()
            .ok_or_else(|| VcsError::git_command("Original branch not initialized"))?
            .clone();

        // Always merge into the original branch
        info!("Checking out original branch '{}' for merge", original);
        commands::checkout(&self.repo_root, &original).await?;

        // Sequential merge: merge each branch one at a time
        for branch_name in branch_names {
            info!("Merging branch '{}'", branch_name);
            commands::merge(&self.repo_root, branch_name).await?;
        }

        // Get the final commit hash
        let final_commit = self.get_current_commit().await?;
        info!(
            "All branches merged successfully. Final commit: {}",
            &final_commit[..8.min(final_commit.len())]
        );

        Ok(final_commit)
    }

    /// Cleanup a single worktree (remove worktree + delete branch)
    pub async fn cleanup_worktree(&mut self, workspace_name: &str) -> VcsResult<()> {
        let mut workspace_path = None;
        let mut change_id = None;

        if let Some(workspace) = self.workspaces.iter().find(|w| w.name == workspace_name) {
            workspace_path = Some(workspace.path.clone());
            change_id = Some(workspace.change_id.clone());
        }

        if workspace_path.is_none() {
            if let Some(info) = self.find_worktree_by_name(workspace_name).await? {
                workspace_path = Some(info.path);
                change_id = Some(info.change_id);
            }
        }

        if workspace_path.is_none() {
            if let Some(extracted_change_id) =
                Self::extract_change_id_from_worktree_name(workspace_name)
            {
                let candidates = self
                    .find_all_worktrees_for_change(&extracted_change_id)
                    .await?;
                if let Some(matching) = candidates
                    .iter()
                    .find(|candidate| candidate.workspace_name == workspace_name)
                {
                    workspace_path = Some(matching.path.clone());
                    change_id = Some(matching.change_id.clone());
                } else if let Some(newest) = candidates.first() {
                    warn!(
                        "Worktree '{}' not found in tracked list; using newest worktree '{}' for change '{}'",
                        workspace_name, newest.workspace_name, extracted_change_id
                    );
                    workspace_path = Some(newest.path.clone());
                    change_id = Some(newest.change_id.clone());
                }
            }
        }

        let Some(worktree_path) = workspace_path else {
            warn!("Worktree '{}' not found for cleanup", workspace_name);
            return Ok(());
        };

        info!("Cleaning up worktree '{}'", workspace_name);

        // Remove worktree. Keep directory on teardown failure for operator recovery.
        if worktree_path.exists() {
            commands::worktree_remove_with_options(
                &self.repo_root,
                worktree_path.to_str().unwrap(),
                commands::WorktreeRemoveOptions::default(),
            )
            .await
            .map_err(|e| {
                VcsError::git_command(format!(
                    "Failed to remove worktree '{}' at '{}': {}",
                    workspace_name,
                    worktree_path.display(),
                    e
                ))
            })?;
        }

        // Delete branch (ignore errors - branch may have been merged)
        if let Err(e) = commands::branch_delete(&self.repo_root, workspace_name).await {
            debug!(
                "Failed to delete branch '{}': {} (may have been merged)",
                workspace_name, e
            );
        }

        // Update status
        if let Some(change_id) = change_id {
            self.update_git_workspace_status(workspace_name, WorkspaceStatus::Cleaned);
            debug!(
                "Worktree '{}' cleaned up for change '{}'",
                workspace_name, change_id
            );
        } else {
            self.update_git_workspace_status(workspace_name, WorkspaceStatus::Cleaned);
            debug!("Worktree '{}' cleaned up", workspace_name);
        }
        Ok(())
    }

    /// Cleanup all worktrees
    #[allow(dead_code)]
    pub async fn cleanup_all_worktrees(&mut self) -> VcsResult<()> {
        let workspace_names: Vec<String> = self.workspaces.iter().map(|w| w.name.clone()).collect();

        for name in workspace_names {
            let _ = self.cleanup_worktree(&name).await;
        }

        // Clear the workspace list
        self.workspaces.clear();

        // Try to remove the base directory if empty
        if self.base_dir.exists() {
            if let Ok(entries) = std::fs::read_dir(&self.base_dir) {
                if entries.count() == 0 {
                    let _ = std::fs::remove_dir(&self.base_dir);
                }
            }
        }

        Ok(())
    }

    /// Extract the change_id from a worktree name/branch name.
    ///
    /// New format (parallel execution): branch name is the change_id directly (sanitized)
    /// Old format (legacy): "ws-{sanitized_change_id}-{unique_suffix}"
    /// TUI `+` format: "oso-session-{random}"
    ///
    /// This function returns None for TUI session branches (oso-session-*).
    pub(crate) fn extract_change_id_from_worktree_name(worktree_name: &str) -> Option<String> {
        // Skip TUI session branches
        if worktree_name.starts_with("oso-session-") {
            return None;
        }

        // Old format: ws-{change_id}-{hex_suffix}; any other ws-* branch is its own change id.
        if let Some(without_prefix) = worktree_name.strip_prefix("ws-") {
            // Find the last dash followed by hex digits (the unique suffix)
            if let Some(last_dash_pos) = without_prefix.rfind('-') {
                let potential_suffix = &without_prefix[last_dash_pos + 1..];
                // Check if suffix looks like a hex timestamp (at least 7 hex chars)
                if potential_suffix.len() >= 7
                    && potential_suffix.chars().all(|c| c.is_ascii_hexdigit())
                {
                    return Some(without_prefix[..last_dash_pos].to_string());
                }
            }
        }

        // New format: branch name is the change_id directly
        Some(worktree_name.to_string())
    }

    /// Whether a worktree branch belongs to the change: exact branch or legacy `ws-<id>-<hex7+>`.
    fn branch_matches_change(branch: &str, sanitized_change_id: &str) -> bool {
        branch == sanitized_change_id
            || Self::extract_change_id_from_worktree_name(branch).as_deref()
                == Some(sanitized_change_id)
    }
}

/// Pick the worktree for a change from `git worktree list --porcelain` output.
///
/// The worktree whose branch equals the change id wins wherever it appears;
/// otherwise the sole legacy `ws-<id>-<hex7+>` worktree; two or more legacy
/// candidates are ambiguous and yield `None`.
fn select_worktree_for_change(porcelain: &str, sanitized_change_id: &str) -> Option<PathBuf> {
    let mut current_path: Option<PathBuf> = None;
    let mut legacy: Vec<PathBuf> = Vec::new();

    for line in porcelain.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            current_path = Some(PathBuf::from(path));
        } else if let Some(branch_name) = line.strip_prefix("branch refs/heads/") {
            if let Some(path) = &current_path {
                if branch_name == sanitized_change_id {
                    return Some(path.clone());
                }
                if GitWorkspaceManager::branch_matches_change(branch_name, sanitized_change_id) {
                    legacy.push(path.clone());
                }
            }
        } else if line.is_empty() {
            current_path = None;
        }
    }

    if legacy.len() == 1 {
        legacy.pop()
    } else {
        None
    }
}

/// Get the worktree path for a specific change_id.
///
/// Parses `git worktree list --porcelain` to find the worktree path
/// associated with the given change_id.
///
/// Returns `None` if no worktree exists for the change_id.
pub async fn get_worktree_path_for_change(
    repo_root: &Path,
    change_id: &str,
) -> VcsResult<Option<PathBuf>> {
    let output = commands::run_git(&["worktree", "list", "--porcelain"], repo_root).await?;
    let sanitized = change_id.replace(['/', '\\', ' '], "-");
    let selected = select_worktree_for_change(&output, &sanitized);

    if selected.is_none() {
        let legacy: Vec<&str> = output
            .lines()
            .filter_map(|line| line.strip_prefix("branch refs/heads/"))
            .filter(|branch| GitWorkspaceManager::branch_matches_change(branch, &sanitized))
            .collect();
        if legacy.len() > 1 {
            warn!(
                "Ambiguous legacy worktrees for change '{}': {:?}; none selected",
                change_id, legacy
            );
        }
    }

    Ok(selected)
}

/// List change IDs that currently have worktrees.
///
/// Returns sanitized change IDs extracted from Git worktree branches.
pub async fn list_worktree_change_ids(repo_root: &Path) -> VcsResult<HashSet<String>> {
    let output = commands::run_git(&["worktree", "list", "--porcelain"], repo_root).await?;
    let mut change_ids = HashSet::new();
    let mut current_branch: Option<String> = None;

    for line in output.lines() {
        if let Some(branch_name) = line.strip_prefix("branch refs/heads/") {
            current_branch = Some(branch_name.to_string());
        } else if line.is_empty() {
            if let Some(branch) = current_branch.take() {
                if let Some(change_id) =
                    GitWorkspaceManager::extract_change_id_from_worktree_name(&branch)
                {
                    change_ids.insert(change_id);
                }
            }
        }
    }

    if let Some(branch) = current_branch {
        if let Some(change_id) = GitWorkspaceManager::extract_change_id_from_worktree_name(&branch)
        {
            change_ids.insert(change_id);
        }
    }

    Ok(change_ids)
}

impl GitWorkspaceManager {
    /// Find a worktree by branch name (workspace name).
    async fn find_worktree_by_name(
        &self,
        workspace_name: &str,
    ) -> VcsResult<Option<WorkspaceInfo>> {
        let output =
            commands::run_git(&["worktree", "list", "--porcelain"], &self.repo_root).await?;
        let mut current_worktree_path: Option<PathBuf> = None;
        let mut current_branch: Option<String> = None;

        for line in output.lines() {
            if let Some(worktree_path) = line.strip_prefix("worktree ") {
                current_worktree_path = Some(PathBuf::from(worktree_path));
            } else if let Some(branch_name) = line.strip_prefix("branch refs/heads/") {
                current_branch = Some(branch_name.to_string());
            } else if line.is_empty() {
                if let (Some(path), Some(branch)) = (&current_worktree_path, &current_branch) {
                    if branch == workspace_name {
                        let last_modified = if path.exists() {
                            path.metadata()
                                .and_then(|m| m.modified())
                                .unwrap_or(SystemTime::UNIX_EPOCH)
                        } else {
                            SystemTime::UNIX_EPOCH
                        };
                        let change_id = Self::extract_change_id_from_worktree_name(branch)
                            .unwrap_or_else(|| workspace_name.to_string());
                        return Ok(Some(WorkspaceInfo {
                            path: path.clone(),
                            change_id,
                            workspace_name: branch.clone(),
                            last_modified,
                        }));
                    }
                }

                current_worktree_path = None;
                current_branch = None;
            }
        }

        if let (Some(path), Some(branch)) = (&current_worktree_path, &current_branch) {
            if branch == workspace_name {
                let last_modified = if path.exists() {
                    path.metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(SystemTime::UNIX_EPOCH)
                } else {
                    SystemTime::UNIX_EPOCH
                };
                let change_id = Self::extract_change_id_from_worktree_name(branch)
                    .unwrap_or_else(|| workspace_name.to_string());
                return Ok(Some(WorkspaceInfo {
                    path: path.clone(),
                    change_id,
                    workspace_name: branch.clone(),
                    last_modified,
                }));
            }
        }

        Ok(None)
    }

    /// Find all existing worktrees for the given change_id.
    ///
    /// Returns workspace info for all matching worktrees, sorted by last_modified (newest first).
    async fn find_all_worktrees_for_change(
        &self,
        change_id: &str,
    ) -> VcsResult<Vec<WorkspaceInfo>> {
        // Run git worktree list to get all worktrees
        let output =
            commands::run_git(&["worktree", "list", "--porcelain"], &self.repo_root).await?;
        let sanitized_change_id = change_id.replace(['/', '\\', ' '], "-");

        let mut candidates = Vec::new();
        let mut current_worktree_path: Option<PathBuf> = None;
        let mut current_branch: Option<String> = None;

        for line in output.lines() {
            if let Some(worktree_path) = line.strip_prefix("worktree ") {
                // New worktree entry
                current_worktree_path = Some(PathBuf::from(worktree_path));
            } else if let Some(branch_name) = line.strip_prefix("branch refs/heads/") {
                // Branch name
                current_branch = Some(branch_name.to_string());
            } else if line.is_empty() {
                // End of entry, process if we have both path and branch
                if let (Some(path), Some(branch)) = (&current_worktree_path, &current_branch) {
                    // Check if this worktree matches our change_id
                    if Self::branch_matches_change(branch, &sanitized_change_id) {
                        // Get last modified time
                        let last_modified = if path.exists() {
                            path.metadata()
                                .and_then(|m| m.modified())
                                .unwrap_or(SystemTime::UNIX_EPOCH)
                        } else {
                            SystemTime::UNIX_EPOCH
                        };

                        candidates.push(WorkspaceInfo {
                            path: path.clone(),
                            change_id: change_id.to_string(),
                            workspace_name: branch.clone(),
                            last_modified,
                        });
                    }
                }

                // Reset for next entry
                current_worktree_path = None;
                current_branch = None;
            }
        }

        // Process last entry if exists
        if let (Some(path), Some(branch)) = (&current_worktree_path, &current_branch) {
            if Self::branch_matches_change(branch, &sanitized_change_id) {
                let last_modified = if path.exists() {
                    path.metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(SystemTime::UNIX_EPOCH)
                } else {
                    SystemTime::UNIX_EPOCH
                };

                candidates.push(WorkspaceInfo {
                    path: path.clone(),
                    change_id: change_id.to_string(),
                    workspace_name: branch.clone(),
                    last_modified,
                });
            }
        }

        // Sort by last_modified, newest first
        candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.last_modified));

        Ok(candidates)
    }

    /// Validate that a worktree is consistent and safe to resume.
    ///
    /// Checks:
    /// - Worktree path exists
    /// - Current branch in worktree matches expected branch name
    /// - refs/heads/{branch_name} exists in repository
    async fn validate_worktree_consistency(
        &self,
        workspace_info: &WorkspaceInfo,
        expected_branch: &str,
    ) -> VcsResult<bool> {
        // Check if worktree path exists
        if !workspace_info.path.exists() {
            info!(
                "Worktree path {:?} does not exist, not safe to resume",
                workspace_info.path
            );
            return Ok(false);
        }

        // Check if current branch in worktree matches expected branch
        let current_branch = commands::get_current_branch(&workspace_info.path).await?;
        if current_branch.as_deref() != Some(expected_branch) {
            info!(
                "Worktree '{}' has branch {:?}, expected '{}', not safe to resume",
                workspace_info.workspace_name, current_branch, expected_branch
            );
            return Ok(false);
        }

        // Check if refs/heads/{branch} exists in repository
        if !commands::branch_exists(&self.repo_root, expected_branch).await? {
            info!(
                "Branch 'refs/heads/{}' does not exist in repository, not safe to resume",
                expected_branch
            );
            return Ok(false);
        }

        Ok(true)
    }

    /// Clean up an inconsistent worktree and its branch.
    async fn cleanup_inconsistent_worktree(&self, workspace_info: &WorkspaceInfo) -> VcsResult<()> {
        info!(
            "Cleaning up inconsistent worktree '{}' at {:?}",
            workspace_info.workspace_name, workspace_info.path
        );

        // Remove the worktree if it exists. Keep directory on teardown failure.
        if workspace_info.path.exists() {
            // Fail closed: uncommitted (incl. untracked) work or an unreadable status keeps the worktree.
            match commands::has_uncommitted_changes(&workspace_info.path).await {
                Ok((false, _)) => {}
                Ok((true, _)) => {
                    warn!(
                        "Leaving inconsistent worktree '{}' at {:?} in place: it has uncommitted changes",
                        workspace_info.workspace_name, workspace_info.path
                    );
                    return Ok(());
                }
                Err(e) => {
                    warn!(
                        "Leaving inconsistent worktree '{}' at {:?} in place: status check failed: {}",
                        workspace_info.workspace_name, workspace_info.path, e
                    );
                    return Ok(());
                }
            }
            commands::worktree_remove_with_options(
                &self.repo_root,
                workspace_info.path.to_str().unwrap(),
                commands::WorktreeRemoveOptions::default(),
            )
            .await
            .map_err(|e| {
                VcsError::git_command(format!(
                    "Failed to remove inconsistent worktree '{}' at '{}': {}",
                    workspace_info.workspace_name,
                    workspace_info.path.display(),
                    e
                ))
            })?;
        }

        self.delete_branch_if_in_base(&workspace_info.workspace_name)
            .await;

        Ok(())
    }

    /// Delete `branch` only when its tip is contained in the original (base) branch.
    ///
    /// Not `git branch -d`: that accepts a branch merged only into its upstream.
    /// Any error, a non-ancestor tip, or a moved ref keeps the branch.
    async fn delete_branch_if_in_base(&self, branch: &str) {
        let oid = match commands::branch_ref_oid(&self.repo_root, branch).await {
            Ok(None) => return,
            Ok(Some(oid)) => oid,
            Err(e) => {
                warn!("Keeping branch '{}': cannot read ref: {}", branch, e);
                return;
            }
        };
        let base = match self.ensure_original_branch().await {
            Ok(base) => base,
            Err(e) => {
                warn!("Keeping branch '{}': cannot resolve base: {}", branch, e);
                return;
            }
        };
        match commands::is_ancestor(&self.repo_root, &oid, &base).await {
            Ok(true) => {}
            Ok(false) => {
                warn!(
                    "Keeping branch '{}': commit {} is not contained in '{}'",
                    branch, oid, base
                );
                return;
            }
            Err(e) => {
                warn!("Keeping branch '{}': ancestry check failed: {}", branch, e);
                return;
            }
        }
        if let Err(e) = commands::branch_delete_at_oid(&self.repo_root, branch, &oid).await {
            warn!(
                "Keeping branch '{}': compare-and-delete failed: {}",
                branch, e
            );
        }
    }
}

#[async_trait]
impl WorkspaceManager for GitWorkspaceManager {
    fn backend_type(&self) -> VcsBackend {
        VcsBackend::Git
    }

    async fn check_available(&self) -> VcsResult<bool> {
        self.check_git_available().await
    }

    async fn prepare_for_parallel(&self) -> VcsResult<Option<VcsWarning>> {
        self.ensure_original_branch().await?;
        // Git requires a clean working directory - now only warns if not clean
        self.check_clean_working_directory().await
    }

    async fn get_current_revision(&self) -> VcsResult<String> {
        self.get_current_commit().await
    }

    async fn create_workspace(
        &mut self,
        change_id: &str,
        base_revision: Option<&str>,
    ) -> VcsResult<Workspace> {
        let git_ws = self.create_worktree(change_id, base_revision).await?;
        Ok(git_ws.into())
    }

    fn update_workspace_status(&mut self, workspace_name: &str, status: WorkspaceStatus) {
        self.update_git_workspace_status(workspace_name, status);
    }

    async fn merge_workspaces(&self, revisions: &[String]) -> VcsResult<String> {
        // For Git, revisions are branch names
        self.merge_branches(revisions).await
    }

    async fn cleanup_workspace(&mut self, workspace_name: &str) -> VcsResult<()> {
        self.cleanup_worktree(workspace_name).await
    }

    async fn cleanup_all(&mut self) -> VcsResult<()> {
        self.cleanup_all_worktrees().await
    }

    fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }

    fn workspaces(&self) -> Vec<Workspace> {
        self.workspaces
            .iter()
            .map(|w| Workspace {
                name: w.name.clone(),
                path: w.path.clone(),
                change_id: w.change_id.clone(),
                base_revision: w.base_revision.clone(),
                status: w.status.clone(),
            })
            .collect()
    }

    async fn list_worktree_change_ids(&self) -> VcsResult<HashSet<String>> {
        list_worktree_change_ids(&self.repo_root).await
    }

    fn conflict_resolution_prompt(&self) -> &'static str {
        "This project uses Git for version control, not jj.\n\n\
         A merge conflict occurred. The conflicting files contain Git conflict markers:\n\
         <<<<<<< HEAD\n\
         [your changes]\n\
         =======\n\
         [incoming changes]\n\
         >>>>>>> [branch]\n\n\
         Please resolve the conflicts by:\n\
         1. Editing the conflicting files to remove conflict markers\n\
         2. Choosing the correct content for each conflict\n\
         3. Running `git add <file>` for each resolved file\n\
         4. Running `git commit` to complete the merge"
    }

    async fn snapshot_working_copy(&self, _workspace_path: &Path) -> VcsResult<()> {
        // Git doesn't have automatic snapshotting
        // No-op for Git
        Ok(())
    }

    async fn create_verified_commit(
        &self,
        workspace_path: &Path,
        message: &str,
    ) -> VcsResult<VerifiedCommitOutcome> {
        // Both the dirty-tree and the clean-tree amend path run repository
        // hooks and propagate a rejection. An amend failure must never be
        // downgraded to success: that would report an unchanged `WIP:` commit
        // as a completed Apply and hand the change off to acceptance.
        commands::create_verified_commit(workspace_path, message).await
    }

    async fn create_verified_commit_streamed(
        &self,
        workspace_path: &Path,
        message: &str,
        sink: commands::commit::CommitOutputSink<'_>,
    ) -> VcsResult<VerifiedCommitOutcome> {
        commands::commit::create_verified_commit_streamed(workspace_path, message, Some(sink)).await
    }

    async fn create_iteration_snapshot(
        &self,
        workspace_path: &Path,
        change_id: &str,
        iteration: u32,
        completed: u32,
        total: u32,
    ) -> VcsResult<()> {
        let wip_message = format!(
            "WIP: {} ({}/{} tasks, apply#{})",
            change_id, completed, total, iteration
        );

        debug!(
            "Creating iteration snapshot #{} for {}",
            iteration, change_id
        );

        // Stage all changes
        commands::run_git(&["add", "-A"], workspace_path).await?;
        commands::validate_staged_snapshot(workspace_path).await?;

        // Create a new WIP commit with --no-verify --allow-empty to ensure snapshot is created
        // even if there are no file changes. --no-verify bypasses pre-commit hooks to prevent
        // WIP snapshot failures from blocking progress tracking.
        commands::run_git(
            &["commit", "--no-verify", "--allow-empty", "-m", &wip_message],
            workspace_path,
        )
        .await?;

        debug!(
            "Iteration snapshot #{} created for {}",
            iteration, change_id
        );
        Ok(())
    }

    async fn squash_wip_commits(
        &self,
        workspace_path: &Path,
        change_id: &str,
        final_iteration: u32,
    ) -> VcsResult<()> {
        let apply_message = format!("Apply: {} (apply#{})", change_id, final_iteration);

        debug!("Squashing WIP commits for {} into Apply commit", change_id);

        let wip_pattern = format!("^WIP: {} ", change_id);
        let wip_commits = commands::run_git(
            &["rev-list", "--reverse", "--grep", &wip_pattern, "HEAD"],
            workspace_path,
        )
        .await?;

        let first_wip = wip_commits
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .ok_or_else(|| {
                VcsError::git_command(format!("No WIP commits found for {}", change_id))
            })?;

        let parent_revision =
            commands::run_git(&["rev-parse", &format!("{}^", first_wip)], workspace_path).await?;
        let parent_revision = parent_revision.trim();

        commands::run_git(&["reset", "--soft", parent_revision], workspace_path).await?;
        commands::validate_staged_snapshot(workspace_path).await?;
        commands::run_git(
            &["commit", "--allow-empty", "-m", &apply_message],
            workspace_path,
        )
        .await?;

        info!("WIP commits squashed into Apply commit for {}", change_id);
        Ok(())
    }

    async fn get_revision_in_workspace(&self, workspace_path: &Path) -> VcsResult<String> {
        commands::get_current_commit(workspace_path).await
    }

    async fn get_status(&self) -> VcsResult<String> {
        commands::get_status(&self.repo_root).await
    }

    async fn get_log_for_revisions(&self, revisions: &[String]) -> VcsResult<String> {
        if revisions.is_empty() {
            return Ok(String::new());
        }

        // Get log for each revision
        let mut logs = Vec::new();
        for rev in revisions {
            let log = commands::run_git(&["log", "-1", "--oneline", rev], &self.repo_root).await?;
            logs.push(log);
        }

        Ok(logs.join("\n"))
    }

    async fn detect_conflicts(&self) -> VcsResult<Vec<String>> {
        commands::get_conflict_files(&self.repo_root).await
    }

    fn forget_workspace_sync(&self, workspace_name: &str) {
        debug!(
            "Emergency cleanup: removing git worktree for '{}'",
            workspace_name
        );

        // Find the workspace path
        if let Some(workspace) = self.workspaces.iter().find(|w| w.name == workspace_name) {
            let path = workspace.path.to_str().unwrap_or("");

            // Try to remove the worktree
            debug!(
                module = module_path!(),
                "Executing git command: git worktree remove {} --force (cwd: {:?})",
                path,
                self.repo_root
            );
            let result = std::process::Command::new("git")
                .args(["worktree", "remove", path, "--force"])
                .current_dir(&self.repo_root)
                .output();

            match result {
                Ok(output) if !output.status.success() => {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    debug!("Failed to remove worktree '{}': {}", workspace_name, stderr);
                    // Try to remove the directory directly
                    if workspace.path.exists() {
                        let _ = std::fs::remove_dir_all(&workspace.path);
                    }
                }
                Err(e) => {
                    debug!("Failed to run git worktree remove: {}", e);
                    // Try to remove the directory directly
                    if workspace.path.exists() {
                        let _ = std::fs::remove_dir_all(&workspace.path);
                    }
                }
                _ => {
                    debug!("Successfully removed worktree '{}'", workspace_name);
                }
            }

            // Try to delete the branch
            debug!(
                module = module_path!(),
                "Executing git command: git branch -D {} (cwd: {:?})",
                workspace_name,
                self.repo_root
            );
            let _ = std::process::Command::new("git")
                .args(["branch", "-D", workspace_name])
                .current_dir(&self.repo_root)
                .output();
        }
    }

    fn repo_root(&self) -> &Path {
        &self.repo_root
    }

    async fn ensure_original_branch_initialized(&self) -> VcsResult<String> {
        self.ensure_original_branch().await
    }

    fn original_branch(&self) -> Option<String> {
        // Use try_lock for synchronous access (should not block in practice)
        self.original_branch
            .try_lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    async fn find_existing_workspace(
        &mut self,
        change_id: &str,
    ) -> VcsResult<Option<WorkspaceInfo>> {
        let candidates = self.find_all_worktrees_for_change(change_id).await?;

        // The expected branch name for this change
        let expected_branch = change_id.replace(['/', '\\', ' '], "-");

        // Only the expected-branch worktree is ours to resume or clean up; Git
        // allows at most one worktree per branch. Others (e.g. legacy ws-<id>-<hex>)
        // may hold unrelated or unmerged work and are left in place.
        let mut newest = None;
        for candidate in candidates {
            if candidate.workspace_name == expected_branch {
                newest = Some(candidate);
            } else {
                warn!(
                    "Worktree at {:?} on branch '{}' is not the branch '{}' of change '{}'; left in place",
                    candidate.path, candidate.workspace_name, expected_branch, change_id
                );
            }
        }
        let Some(newest) = newest else {
            return Ok(None);
        };

        // Validate the worktree for consistency
        let is_consistent = self
            .validate_worktree_consistency(&newest, &expected_branch)
            .await?;

        if !is_consistent {
            info!(
                "Worktree '{}' is inconsistent, cleaning up and creating new",
                newest.workspace_name
            );
            self.cleanup_inconsistent_worktree(&newest).await?;
            return Ok(None);
        }

        debug!(
            "Found consistent worktree '{}' for change '{}' (last modified: {:?})",
            newest.workspace_name, change_id, newest.last_modified
        );

        Ok(Some(newest))
    }

    async fn reuse_workspace(&mut self, workspace_info: &WorkspaceInfo) -> VcsResult<Workspace> {
        // Ensure original branch is initialized
        let _ = self.ensure_original_branch().await?;

        info!(
            "Reusing existing worktree '{}' at {:?}",
            workspace_info.workspace_name, workspace_info.path
        );

        // Get the current commit in the worktree
        let base_revision = if workspace_info.path.exists() {
            commands::get_current_commit(&workspace_info.path)
                .await
                .unwrap_or_else(|_| "unknown".to_string())
        } else {
            "unknown".to_string()
        };

        let workspace = GitWorkspace {
            name: workspace_info.workspace_name.clone(),
            path: workspace_info.path.clone(),
            change_id: workspace_info.change_id.clone(),
            base_revision,
            status: WorkspaceStatus::Created,
        };

        self.workspaces.push(workspace.clone());

        Ok(Workspace {
            name: workspace.name,
            path: workspace.path,
            change_id: workspace.change_id,
            base_revision: workspace.base_revision,
            status: workspace.status,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;
    use tokio::process::Command;
    use tracing::debug;

    fn create_test_manager() -> (GitWorkspaceManager, TempDir) {
        let temp_dir = TempDir::new().unwrap();
        let base_dir = temp_dir.path().join("worktrees");
        let repo_root = temp_dir.path().to_path_buf();
        let config = OrchestratorConfig::default();

        let manager = GitWorkspaceManager::new(base_dir, repo_root, 3, config);
        (manager, temp_dir)
    }

    #[test]
    fn test_manager_creation() {
        let (manager, _temp) = create_test_manager();
        assert_eq!(manager.max_concurrent, 3);
        assert!(manager.workspaces.is_empty());
    }

    #[tokio::test]
    async fn test_check_clean_working_directory_warns_when_dirty() {
        let temp_dir = TempDir::new().unwrap();
        let base_dir = temp_dir.path().join("worktrees");
        let repo_root = temp_dir.path().to_path_buf();

        debug!(
            module = module_path!(),
            "Executing git command: git init (cwd: {:?})",
            temp_dir.path()
        );
        let init_result = Command::new("git")
            .args(["init"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        if init_result.is_err() {
            return;
        }

        std::fs::write(temp_dir.path().join("dirty.txt"), "content").unwrap();

        let manager =
            GitWorkspaceManager::new(base_dir, repo_root, 3, OrchestratorConfig::default());
        let warning = manager.check_clean_working_directory().await.unwrap();
        assert!(warning.is_some());

        let warning = warning.unwrap();
        assert!(warning
            .message
            .contains("Warning: Uncommitted changes detected."));
        assert!(warning.message.contains("Execution will continue"));
        assert_eq!(warning.title, "Uncommitted Changes Detected");
    }

    #[test]
    fn test_workspace_name_sanitization() {
        let change_id = "feature/add-login";
        // New format: just sanitize the change_id directly (no ws- prefix, no suffix)
        let sanitized = change_id.replace(['/', '\\', ' '], "-");
        assert_eq!(sanitized, "feature-add-login");
    }

    #[test]
    fn test_backend_type() {
        let (manager, _temp) = create_test_manager();
        assert_eq!(manager.backend_type(), VcsBackend::Git);
    }

    #[test]
    fn test_extract_change_id_from_worktree_name_standard() {
        // Standard worktree name with hex suffix
        let result =
            GitWorkspaceManager::extract_change_id_from_worktree_name("ws-my-change-1234abcd");
        assert_eq!(result, Some("my-change".to_string()));
    }

    #[test]
    fn test_extract_change_id_from_worktree_name_with_dashes() {
        // Change ID with dashes, plus hex suffix
        let result =
            GitWorkspaceManager::extract_change_id_from_worktree_name("ws-add-user-auth-abcdef12");
        assert_eq!(result, Some("add-user-auth".to_string()));
    }

    #[test]
    fn test_extract_change_id_from_worktree_name_no_suffix() {
        // Worktree name without hex suffix is not legacy
        let result = GitWorkspaceManager::extract_change_id_from_worktree_name("ws-my-change");
        assert_eq!(result, Some("ws-my-change".to_string()));
    }

    #[test]
    fn test_extract_change_id_from_worktree_name_not_matching_prefix() {
        // In new format, branch names without "ws-" prefix are valid change_ids
        let result = GitWorkspaceManager::extract_change_id_from_worktree_name("main");
        assert_eq!(result, Some("main".to_string()));

        let result2 = GitWorkspaceManager::extract_change_id_from_worktree_name("feature-test");
        assert_eq!(result2, Some("feature-test".to_string()));
    }

    #[test]
    fn test_extract_change_id_from_worktree_name_short_suffix() {
        // Suffix too short to be a hex timestamp (< 7 chars)
        let result = GitWorkspaceManager::extract_change_id_from_worktree_name("ws-change-abc");
        // Not the legacy shape: the branch is its own change id
        assert_eq!(result, Some("ws-change-abc".to_string()));
    }

    #[test]
    fn test_extract_change_id_from_worktree_name_non_hex_suffix() {
        // Non-hex characters in suffix
        let result =
            GitWorkspaceManager::extract_change_id_from_worktree_name("ws-change-notahex!");
        // Not the legacy shape: the branch is its own change id
        assert_eq!(result, Some("ws-change-notahex!".to_string()));
    }

    #[test]
    fn test_extract_change_id_from_worktree_name_path_chars() {
        // Change ID that was sanitized from path characters
        // e.g., "feature/login" -> "feature-login"
        let result =
            GitWorkspaceManager::extract_change_id_from_worktree_name("ws-feature-login-fedcba98");
        assert_eq!(result, Some("feature-login".to_string()));
    }

    #[test]
    fn test_extract_change_id_from_worktree_name_new_format() {
        // New format: branch name is the change_id directly
        let result = GitWorkspaceManager::extract_change_id_from_worktree_name("my-change");
        assert_eq!(result, Some("my-change".to_string()));

        let result2 = GitWorkspaceManager::extract_change_id_from_worktree_name("add-user-auth");
        assert_eq!(result2, Some("add-user-auth".to_string()));
    }

    #[test]
    fn test_extract_change_id_from_worktree_name_tui_session() {
        // TUI session branches should return None
        let result =
            GitWorkspaceManager::extract_change_id_from_worktree_name("oso-session-abc123");
        assert_eq!(result, None);

        let result2 =
            GitWorkspaceManager::extract_change_id_from_worktree_name("oso-session-f4d3a2");
        assert_eq!(result2, None);
    }

    #[tokio::test]
    async fn test_parallel_worktree_branch_naming() {
        let temp_dir = TempDir::new().unwrap();
        let base_dir = temp_dir.path().join("worktrees");
        let repo_root = temp_dir.path().to_path_buf();

        // Initialize git repo
        let init_result = Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        if init_result.is_err() {
            return; // Skip if git not available
        }

        // Configure git user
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

        let mut manager =
            GitWorkspaceManager::new(base_dir, repo_root, 3, OrchestratorConfig::default());

        // Create worktree for a change
        let result = manager.create_worktree("my-change", None).await;
        assert!(result.is_ok());

        let workspace = result.unwrap();
        // Branch name should be just the change_id (sanitized)
        assert_eq!(workspace.name, "my-change");
        assert!(workspace.path.exists());

        // Verify branch exists and is not detached
        let branch_check = Command::new("git")
            .args(["show-ref", "--verify", "refs/heads/my-change"])
            .current_dir(temp_dir.path())
            .output()
            .await
            .unwrap();
        assert!(branch_check.status.success());

        // Verify worktree is on the correct branch
        let branch_name = Command::new("git")
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .current_dir(&workspace.path)
            .output()
            .await
            .unwrap();
        let branch_output = String::from_utf8_lossy(&branch_name.stdout);
        assert_eq!(branch_output.trim(), "my-change");
    }

    #[tokio::test]
    async fn test_resume_validation_inconsistent_branch() {
        let temp_dir = TempDir::new().unwrap();
        let base_dir = temp_dir.path().join("worktrees");
        let repo_root = temp_dir.path().to_path_buf();

        // Initialize git repo
        let init_result = Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(temp_dir.path())
            .output()
            .await;

        if init_result.is_err() {
            return; // Skip if git not available
        }

        // Configure git user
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

        let mut manager =
            GitWorkspaceManager::new(base_dir, repo_root, 3, OrchestratorConfig::default());

        // Create worktree
        let result = manager.create_worktree("test-change", None).await;
        assert!(result.is_ok());

        let workspace = result.unwrap();

        // Manually switch branch in worktree to create inconsistency
        let _ = Command::new("git")
            .args(["checkout", "-b", "wrong-branch"])
            .current_dir(&workspace.path)
            .output()
            .await;

        // Clear workspaces list to simulate fresh start
        manager.workspaces.clear();

        // Try to find existing workspace - should detect inconsistency and return None
        let found = manager.find_existing_workspace("test-change").await;
        assert!(found.is_ok());
        assert!(found.unwrap().is_none());

        // Note: The worktree can't be auto-cleaned because find_all_worktrees_for_change
        // looks for worktrees by their current branch name. Since we switched the branch
        // from "test-change" to "wrong-branch", it can't find the worktree anymore.
        // This is acceptable behavior - we successfully detected the inconsistency and
        // returned None (preventing reuse), but we can't clean up what we can't find.
        // In practice, users shouldn't manually change branches in parallel worktrees.

        // Verify the worktree still exists (because we couldn't find it to clean it)
        assert!(workspace.path.exists());

        // Manually clean up for test hygiene
        let _ = Command::new("git")
            .args([
                "worktree",
                "remove",
                workspace.path.to_str().unwrap(),
                "--force",
            ])
            .current_dir(temp_dir.path())
            .output()
            .await;
    }

    #[tokio::test]
    async fn test_get_worktree_path_for_change() {
        let temp_dir = tempfile::TempDir::new().unwrap();
        let repo_path = temp_dir.path();

        // Initialize git repo
        Command::new("git")
            .args(["init"])
            .current_dir(repo_path)
            .output()
            .await
            .unwrap();
        git(repo_path, &["config", "user.email", "test@example.com"]).await;
        git(repo_path, &["config", "user.name", "Test User"]).await;

        // Create initial commit
        std::fs::write(repo_path.join("test.txt"), "test").unwrap();
        Command::new("git")
            .args(["add", "."])
            .current_dir(repo_path)
            .output()
            .await
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "initial"])
            .current_dir(repo_path)
            .output()
            .await
            .unwrap();

        // Create worktree with branch matching change_id
        let worktree_path = temp_dir.path().join("my-change-worktree");
        Command::new("git")
            .args([
                "worktree",
                "add",
                worktree_path.to_str().unwrap(),
                "-b",
                "my-change",
                "HEAD",
            ])
            .current_dir(repo_path)
            .output()
            .await
            .unwrap();

        // Test: Find worktree by change_id
        let result = get_worktree_path_for_change(repo_path, "my-change").await;
        assert!(result.is_ok());
        let path = result.unwrap();
        assert!(path.is_some());
        assert!(path.unwrap().ends_with("my-change-worktree"));

        // Test: No worktree for non-existent change
        let result = get_worktree_path_for_change(repo_path, "nonexistent").await;
        assert!(result.is_ok());
        assert!(result.unwrap().is_none());
    }

    // --- worktree discovery protection ---

    fn porcelain(entries: &[(&str, &str)]) -> String {
        entries
            .iter()
            .map(|(path, branch)| {
                format!("worktree {path}\nHEAD 0123456789abcdef\nbranch refs/heads/{branch}\n\n")
            })
            .collect()
    }

    #[test]
    fn worktree_discovery_select_prefers_exact_in_either_order() {
        let legacy_first = porcelain(&[
            ("/r", "main"),
            ("/w/legacy", "ws-foo-abcdef12"),
            ("/w/foo", "foo"),
        ]);
        let exact_first = porcelain(&[
            ("/r", "main"),
            ("/w/foo", "foo"),
            ("/w/legacy", "ws-foo-abcdef12"),
        ]);
        assert_eq!(
            select_worktree_for_change(&legacy_first, "foo"),
            Some(PathBuf::from("/w/foo"))
        );
        assert_eq!(
            select_worktree_for_change(&exact_first, "foo"),
            Some(PathBuf::from("/w/foo"))
        );
    }

    #[test]
    fn worktree_discovery_select_uses_sole_legacy_candidate() {
        let text = porcelain(&[
            ("/r", "main"),
            ("/w/legacy", "ws-foo-abcdef12"),
            ("/w/bar", "bar"),
        ]);
        assert_eq!(
            select_worktree_for_change(&text, "foo"),
            Some(PathBuf::from("/w/legacy"))
        );
    }

    #[test]
    fn worktree_discovery_select_refuses_ambiguous_legacy_candidates() {
        let text = porcelain(&[
            ("/r", "main"),
            ("/w/a", "ws-foo-abcdef12"),
            ("/w/b", "ws-foo-1234567"),
        ]);
        assert_eq!(select_worktree_for_change(&text, "foo"), None);
    }

    async fn git(cwd: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .output()
            .await
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?}: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    async fn branch_exists_in(repo: &Path, branch: &str) -> bool {
        commands::branch_ref_oid(repo, branch)
            .await
            .unwrap()
            .is_some()
    }

    /// Temp repo on `main` with one commit, plus a manager rooted there.
    async fn discovery_repo() -> (GitWorkspaceManager, TempDir) {
        let temp_dir = TempDir::new().unwrap();
        let repo = temp_dir.path();
        git(repo, &["init", "-b", "main"]).await;
        git(repo, &["config", "user.email", "test@example.com"]).await;
        git(repo, &["config", "user.name", "Test User"]).await;
        std::fs::write(repo.join("README.md"), "test").unwrap();
        git(repo, &["add", "."]).await;
        git(repo, &["commit", "-m", "Initial commit"]).await;
        let manager = GitWorkspaceManager::new(
            repo.join("worktrees"),
            repo.to_path_buf(),
            3,
            OrchestratorConfig::default(),
        );
        (manager, temp_dir)
    }

    /// Add a worktree on new branch `branch` and commit one file in it.
    async fn add_worktree_with_commit(repo: &Path, branch: &str) -> PathBuf {
        let path = repo.join("worktrees").join(branch);
        git(
            repo,
            &[
                "worktree",
                "add",
                "-b",
                branch,
                path.to_str().unwrap(),
                "main",
            ],
        )
        .await;
        std::fs::write(path.join(format!("{branch}.txt")), branch).unwrap();
        git(&path, &["add", "."]).await;
        git(&path, &["commit", "-m", branch]).await;
        path
    }

    #[tokio::test]
    async fn worktree_discovery_keeps_other_change_with_ws_prefix() {
        let (mut manager, temp) = discovery_repo().await;
        let repo = temp.path();
        let reconnect = add_worktree_with_commit(repo, "reconnect").await;
        let ws_reconnect = add_worktree_with_commit(repo, "ws-reconnect").await;
        // Make ws-reconnect the most recently modified directory.
        std::fs::write(ws_reconnect.join("newer.txt"), "newer").unwrap();
        git(&ws_reconnect, &["add", "."]).await;
        git(&ws_reconnect, &["commit", "-m", "newer"]).await;

        let found = manager.find_existing_workspace("reconnect").await.unwrap();
        assert_eq!(
            found.map(|w| w.workspace_name),
            Some("reconnect".to_string())
        );
        assert!(reconnect.exists() && ws_reconnect.exists());
        assert!(branch_exists_in(repo, "reconnect").await);
        assert!(branch_exists_in(repo, "ws-reconnect").await);
    }

    #[tokio::test]
    async fn worktree_discovery_finds_ws_prefixed_change() {
        let (mut manager, temp) = discovery_repo().await;
        let path = add_worktree_with_commit(temp.path(), "ws-x").await;

        let found = manager
            .find_existing_workspace("ws-x")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.workspace_name, "ws-x");
        assert_eq!(found.path, path);
    }

    #[tokio::test]
    async fn worktree_discovery_leaves_legacy_worktree_in_place() {
        let (mut manager, temp) = discovery_repo().await;
        let repo = temp.path();
        add_worktree_with_commit(repo, "foo").await;
        let legacy = add_worktree_with_commit(repo, "ws-foo-abcdef12").await;
        std::fs::write(legacy.join("untracked.txt"), "work").unwrap();

        let found = manager.find_existing_workspace("foo").await.unwrap();
        assert_eq!(found.map(|w| w.workspace_name), Some("foo".to_string()));
        assert!(legacy.join("untracked.txt").exists());
        assert!(branch_exists_in(repo, "ws-foo-abcdef12").await);
    }

    fn missing_workspace(repo: &Path, branch: &str) -> WorkspaceInfo {
        WorkspaceInfo {
            path: repo.join("worktrees").join("does-not-exist"),
            change_id: branch.to_string(),
            workspace_name: branch.to_string(),
            last_modified: SystemTime::UNIX_EPOCH,
        }
    }

    /// Create branch `branch` from main carrying one commit base does not contain (not checked out).
    async fn branch_with_unmerged_commit(repo: &Path, branch: &str) {
        let path = add_worktree_with_commit(repo, branch).await;
        git(
            repo,
            &["worktree", "remove", "--force", path.to_str().unwrap()],
        )
        .await;
    }

    #[tokio::test]
    async fn worktree_discovery_cleanup_keeps_branch_not_in_base() {
        let (manager, temp) = discovery_repo().await;
        let repo = temp.path();
        branch_with_unmerged_commit(repo, "orphan").await;

        manager
            .cleanup_inconsistent_worktree(&missing_workspace(repo, "orphan"))
            .await
            .unwrap();
        assert!(branch_exists_in(repo, "orphan").await);
    }

    #[tokio::test]
    async fn worktree_discovery_cleanup_keeps_branch_merged_only_into_upstream() {
        let (manager, temp) = discovery_repo().await;
        let repo = temp.path();
        let remote = temp.path().join("remote.git");
        git(repo, &["init", "--bare", remote.to_str().unwrap()]).await;
        git(repo, &["remote", "add", "origin", remote.to_str().unwrap()]).await;
        branch_with_unmerged_commit(repo, "pushed").await;
        git(repo, &["push", "-u", "origin", "pushed"]).await;

        manager
            .cleanup_inconsistent_worktree(&missing_workspace(repo, "pushed"))
            .await
            .unwrap();
        assert!(branch_exists_in(repo, "pushed").await);
    }

    #[tokio::test]
    async fn worktree_discovery_cleanup_deletes_branch_contained_in_base() {
        let (manager, temp) = discovery_repo().await;
        let repo = temp.path();
        git(repo, &["branch", "merged", "main"]).await;

        manager
            .cleanup_inconsistent_worktree(&missing_workspace(repo, "merged"))
            .await
            .unwrap();
        assert!(!branch_exists_in(repo, "merged").await);
    }

    #[tokio::test]
    async fn worktree_discovery_cleanup_keeps_uncommitted_changes() {
        let (manager, temp) = discovery_repo().await;
        let repo = temp.path();
        // One modified tracked file, one untracked file.
        for (branch, file) in [("tracked", "README.md"), ("untracked", "new.txt")] {
            let path = repo.join("worktrees").join(branch);
            git(
                repo,
                &[
                    "worktree",
                    "add",
                    "-b",
                    branch,
                    path.to_str().unwrap(),
                    "main",
                ],
            )
            .await;
            std::fs::write(path.join(file), "changed").unwrap();

            let info = WorkspaceInfo {
                path: path.clone(),
                change_id: branch.to_string(),
                workspace_name: branch.to_string(),
                last_modified: SystemTime::UNIX_EPOCH,
            };
            manager.cleanup_inconsistent_worktree(&info).await.unwrap();
            assert_eq!(std::fs::read_to_string(path.join(file)).unwrap(), "changed");
        }
    }
}
