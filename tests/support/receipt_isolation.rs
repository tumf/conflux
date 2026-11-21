//! Fixture plumbing: where a spawned `cflx` child may write command-handle
//! receipts while a test runs.
//!
//! Every `cflx client` command that an owner answers with a command record
//! writes one small receipt file outside the repository (see
//! `docs/client-command-receipts.md`). Left alone, a child spawned by a test
//! inherits the caller's environment and writes those synthetic receipts into
//! the developer's real state directory. This helper gives each child a
//! private directory of the test's own instead.
//!
//! It only sets one environment variable on a `Command` and owns one temporary
//! directory. It changes nothing a test asserts on, and there is no switch in
//! the product that turns receipts off for tests: the child still publishes,
//! just somewhere that is removed afterwards.
//!
//! Keep the value alive until the child has been waited for; dropping it
//! removes the directory.

#![allow(dead_code)]

use std::path::PathBuf;

/// The variable the product reads for an explicit receipt directory.
pub const RECEIPT_DIR_ENV: &str = "CFLX_CLIENT_RECEIPT_DIR";

/// One private receipt directory, removed when dropped.
pub struct ReceiptIsolation {
    root: tempfile::TempDir,
}

impl ReceiptIsolation {
    /// A new private location under the temporary directory.
    ///
    /// Created `0700` whatever the umask is, because the product refuses to
    /// write below a directory that a group or others may write to. Only this
    /// new directory is given a mode; nothing that already exists is changed.
    /// The temporary directory itself must therefore not sit below a
    /// group- or world-writable directory without the sticky bit.
    pub fn new() -> Self {
        let mut builder = tempfile::Builder::new();
        builder.prefix("cflx-test-receipts-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let root = builder
            .tempdir()
            .expect("a private receipt directory for a spawned cflx child");
        Self { root }
    }

    /// The directory the child is told to use. It does not exist until the
    /// child publishes its first receipt.
    pub fn directory(&self) -> PathBuf {
        self.root.path().join("receipts")
    }
}

impl Default for ReceiptIsolation {
    fn default() -> Self {
        Self::new()
    }
}
