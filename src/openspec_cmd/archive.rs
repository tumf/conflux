use crate::openspec_cmd::promotion::{simulate_promotion, split_spec};
use chrono::Local;
use std::fs;
use std::io;
use std::path::Path;

/// True when promoted canonical content carries no `### Requirement:` block.
///
/// Such a file is preamble-only: the capability has no remaining behavior.
pub(super) fn has_no_requirements(canonical: &str) -> bool {
    split_spec(canonical).1.is_empty()
}

pub(super) struct ArchiveEngine<'a> {
    pub(super) manager: &'a super::OpenSpecManager,
}

impl<'a> ArchiveEngine<'a> {
    pub(super) fn archive_change(
        &self,
        change_id: &str,
        skip_specs: bool,
    ) -> Result<String, String> {
        let change_dir = self.manager.changes_dir.join(change_id);

        if !change_dir.exists() {
            return Err(format!("Change '{}' not found", change_id));
        }

        if change_dir.to_string_lossy().contains("/archive/") {
            return Err(format!("Change '{}' is already archived", change_id));
        }

        // Validate before archiving
        let (is_valid, errors, _) = self.manager.validate_change(Some(change_id), true, "error");
        if !is_valid {
            return Err(format!("Validation failed:\n{}", errors.join("\n")));
        }

        // Plan every promotion before any mutation so a predictable error writes nothing.
        let plan = if skip_specs {
            Vec::new()
        } else {
            self.plan_spec_promotion(&change_dir)?
        };

        // Create archive directory
        fs::create_dir_all(&self.manager.archive_dir)
            .map_err(|e| format!("Failed to create archive directory: {}", e))?;

        // Move to archive using dated destination (YYYY-MM-DD-<change_id>)
        let archive_name = format!("{}-{}", Local::now().format("%Y-%m-%d"), change_id);
        let archive_dest = self.manager.archive_dir.join(&archive_name);
        if archive_dest.exists() {
            return Err(format!(
                "Archive destination already exists: {}",
                archive_dest.display()
            ));
        }

        let mut written: Vec<String> = Vec::new();
        for (spec_name, content) in plan {
            let canonical_dir = self.manager.specs_dir.join(&spec_name);
            // A capability left without requirements loses its whole directory.
            let result = match &content {
                None => fs::remove_dir_all(&canonical_dir),
                Some(text) => fs::create_dir_all(&canonical_dir)
                    .and_then(|_| fs::write(canonical_dir.join("spec.md"), text)),
            };
            if let Err(e) = result {
                return Err(not_archived_error(
                    &format!("Failed to update spec '{}': {}", spec_name, e),
                    &written,
                ));
            }
            written.push(spec_name);
        }

        // Moving the change is the last mutation.
        if let Err(e) = fs::rename(&change_dir, &archive_dest) {
            return Err(not_archived_error(
                &format!("Failed to move to archive: {}", e),
                &written,
            ));
        }

        if !skip_specs {
            Ok(format!(
                "Archived to openspec/changes/archive/{}\nSpecs updated: {:?}",
                archive_name, written
            ))
        } else {
            Ok(format!(
                "Archived to openspec/changes/archive/{}",
                archive_name
            ))
        }
    }

    /// Read-only promotion plan: `(capability, new canonical content)` sorted by
    /// capability, where `None` means the capability directory is removed.
    fn plan_spec_promotion(
        &self,
        change_dir: &Path,
    ) -> Result<Vec<(String, Option<String>)>, String> {
        let specs_dir = change_dir.join("specs");
        if !specs_dir.exists() {
            return Ok(Vec::new());
        }

        let mut failures = Vec::new();
        let mut capabilities = Vec::new();
        match fs::read_dir(&specs_dir) {
            Ok(entries) => {
                for entry in entries {
                    match entry {
                        Ok(entry) => {
                            let path = entry.path();
                            if path.is_dir() && path.join("spec.md").exists() {
                                capabilities.push(entry.file_name().to_string_lossy().to_string());
                            }
                        }
                        Err(e) => failures.push(format!("specs: Failed to list entry: {}", e)),
                    }
                }
            }
            Err(e) => failures.push(format!("specs: Failed to list directory: {}", e)),
        }
        capabilities.sort();

        let mut plan = Vec::new();
        for spec_name in capabilities {
            let delta = match fs::read_to_string(specs_dir.join(&spec_name).join("spec.md")) {
                Ok(c) => c,
                Err(e) => {
                    failures.push(format!("{}: Failed to read delta: {}", spec_name, e));
                    continue;
                }
            };
            let canonical_spec = self.manager.specs_dir.join(&spec_name).join("spec.md");
            let canonical = match fs::read_to_string(&canonical_spec) {
                Ok(c) => Some(c),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => {
                    failures.push(format!(
                        "{}: Failed to read canonical spec: {}",
                        spec_name, e
                    ));
                    continue;
                }
            };
            let (merged, errors) = simulate_promotion(canonical.as_deref(), &delta);
            if !errors.is_empty() {
                for err in errors {
                    failures.push(format!("{}: {}", spec_name, err));
                }
                continue;
            }
            let content = if canonical.is_some() && has_no_requirements(&merged) {
                None
            } else {
                Some(merged)
            };
            plan.push((spec_name, content));
        }

        if failures.is_empty() {
            Ok(plan)
        } else {
            Err(format!("Spec promotion failed:\n{}", failures.join("\n")))
        }
    }
}

fn not_archived_error(cause: &str, written: &[String]) -> String {
    format!(
        "{}\nCanonical specs already written: {:?}\nThe change was not archived. Restore the listed canonical specs (for example `git checkout -- openspec/specs/<name>`) before retrying.",
        cause, written
    )
}
