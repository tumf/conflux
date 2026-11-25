use crate::config::defaults::*;
use crate::config::OrchestratorConfig;
use crate::error::{OrchestratorError, Result};
use crate::process_manager::cleanup_process_group;
use regex::Regex;
use std::process::ExitStatus;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tracing::{debug, warn};

/// Configuration for command execution queue
#[derive(Debug, Clone)]
pub struct CommandQueueConfig {
    /// Delay between command executions (milliseconds)
    pub stagger_delay_ms: u64,

    /// Maximum number of retries
    #[allow(dead_code)]
    // Used by execute_with_retry and execute_with_retry_streaming (pub API)
    pub max_retries: u32,

    /// Delay between retries (milliseconds)
    #[allow(dead_code)]
    // Used by execute_with_retry and execute_with_retry_streaming (pub API)
    pub retry_delay_ms: u64,

    /// Error patterns that trigger retry (regex)
    #[allow(dead_code)]
    // Used by execute_with_retry and execute_with_retry_streaming (pub API)
    pub retry_error_patterns: Vec<String>,

    /// Retry if execution duration is under this threshold (seconds)
    #[allow(dead_code)]
    // Used by execute_with_retry and execute_with_retry_streaming (pub API)
    pub retry_if_duration_under_secs: u64,

    /// Inactivity timeout for commands (seconds)
    /// 0 = disabled
    #[allow(dead_code)]
    // Used by execute_with_retry_streaming for inactivity monitoring
    pub inactivity_timeout_secs: u64,

    /// Grace period before force-killing inactive commands (seconds)
    #[allow(dead_code)]
    // Used by execute_with_retry_streaming for graceful shutdown
    pub inactivity_kill_grace_secs: u64,

    /// Maximum number of retries after inactivity timeout (0 = disabled)
    #[allow(dead_code)]
    // Used by execute_streaming_with_retry for inactivity-timeout retry logic
    pub inactivity_timeout_max_retries: u32,

    /// Enable strict post-completion process-group cleanup.
    /// When true (default), after a command finishes the orchestrator sweeps the
    /// spawned process group with SIGTERM → SIGKILL to prevent orphaned processes.
    #[allow(dead_code)]
    pub strict_process_cleanup: bool,

    /// Absolute runtime limit for one command invocation (seconds).
    /// 0 = disabled.
    ///
    /// Measured from successful child spawn. Output activity extends the
    /// inactivity deadline only, so a command that keeps printing is still
    /// bounded by this value.
    #[allow(dead_code)]
    // Used by execute_streaming_with_retry for absolute-runtime enforcement.
    pub max_runtime_secs: u64,

    /// Absolute runtime limit for one Acceptance invocation (seconds).
    ///
    /// Acceptance reviews an implementation rather than producing one, so it
    /// carries its own shorter deadline instead of Apply's. It lives here rather
    /// than in a forked runner because the limit is command-class policy: the
    /// common runner selects between this and [`Self::max_runtime_secs`] from the
    /// operation type it was already given, so no call site can hand a different
    /// class the Acceptance deadline by construction.
    ///
    /// Never `0`: the value is range-validated at configuration load, so
    /// Acceptance always has a wall-clock guard.
    #[allow(dead_code)]
    // Read by `effective_max_runtime_secs` for Acceptance invocations.
    pub acceptance_max_runtime_secs: u64,
}

/// The operation type whose invocations run under the dedicated Acceptance
/// runtime limit.
///
/// Exactly one string selects it. Cleanup-review runs the *same configured
/// agent command* under `cleanup-review`, and a shared command is not a shared
/// deadline, so it keeps the common limit like every other class.
pub const ACCEPTANCE_OPERATION_TYPE: &str = "acceptance";

/// The absolute runtime bound one Acceptance invocation runs under.
///
/// `command_max_runtime_secs` is the safety budget every command class shares,
/// so a positive value still caps Acceptance — including values below the
/// dedicated key's own configuration floor, which constrains what may be
/// configured rather than clamping the effective bound. `0` disables that common
/// budget only: the dedicated Acceptance limit is not disableable, so it remains
/// the bound. Pure over both inputs so the precedence rule is verifiable without
/// a configuration file, a process, or a clock.
pub fn acceptance_runtime_limit_secs(acceptance_limit_secs: u64, common_limit_secs: u64) -> u64 {
    if common_limit_secs == 0 {
        acceptance_limit_secs
    } else {
        acceptance_limit_secs.min(common_limit_secs)
    }
}

impl CommandQueueConfig {
    /// The absolute runtime bound one invocation of `operation_type` runs under.
    ///
    /// This is the single selection point: the common runner calls it with the
    /// operation type it already receives, so the dedicated Acceptance deadline
    /// is applied without a forked runner and without changing the runner's
    /// signature. Every operation type other than [`ACCEPTANCE_OPERATION_TYPE`]
    /// — including `cleanup-review`, `apply`, `archive`, `analyze`, `resolve`,
    /// and an unlabelled invocation — keeps `command_max_runtime_secs` exactly as
    /// configured, `0`-disable semantics included.
    pub fn effective_max_runtime_secs(&self, operation_type: Option<&str>) -> u64 {
        if operation_type == Some(ACCEPTANCE_OPERATION_TYPE) {
            acceptance_runtime_limit_secs(self.acceptance_max_runtime_secs, self.max_runtime_secs)
        } else {
            self.max_runtime_secs
        }
    }
}

impl From<&OrchestratorConfig> for CommandQueueConfig {
    fn from(config: &OrchestratorConfig) -> Self {
        Self {
            stagger_delay_ms: config
                .command_queue_stagger_delay_ms
                .unwrap_or(DEFAULT_STAGGER_DELAY_MS),
            max_retries: config
                .command_queue_max_retries
                .unwrap_or(DEFAULT_MAX_RETRIES),
            retry_delay_ms: config
                .command_queue_retry_delay_ms
                .unwrap_or(DEFAULT_RETRY_DELAY_MS),
            retry_error_patterns: config
                .command_queue_retry_patterns
                .clone()
                .unwrap_or_else(default_retry_patterns),
            retry_if_duration_under_secs: config
                .command_queue_retry_if_duration_under_secs
                .unwrap_or(DEFAULT_RETRY_IF_DURATION_UNDER_SECS),
            inactivity_timeout_secs: config.get_command_inactivity_timeout_secs(),
            inactivity_kill_grace_secs: config.get_command_inactivity_kill_grace_secs(),
            inactivity_timeout_max_retries: config.get_command_inactivity_timeout_max_retries(),
            strict_process_cleanup: config.get_command_strict_process_cleanup(),
            max_runtime_secs: config.get_command_max_runtime_secs(),
            acceptance_max_runtime_secs: config.get_acceptance_max_runtime_secs(),
        }
    }
}

/// Command execution queue with staggered start and retry mechanism
#[derive(Debug, Clone)]
pub struct CommandQueue {
    config: CommandQueueConfig,
    /// Last command execution time (for stagger control)
    last_execution: Arc<Mutex<Option<Instant>>>,
}

impl CommandQueue {
    /// Create a new command queue with the given configuration
    pub fn new(config: CommandQueueConfig) -> Self {
        Self {
            config,
            last_execution: Arc::new(Mutex::new(None)),
        }
    }

    /// Create a new command queue with shared stagger state.
    ///
    /// This allows multiple CommandQueue instances to coordinate
    /// their stagger delays through a shared last_execution timestamp.
    ///
    /// # Arguments
    ///
    /// * `config` - CommandQueue configuration
    /// * `shared_state` - Shared last execution timestamp (Arc<Mutex<Option<Instant>>>)
    pub fn new_with_shared_state(
        config: CommandQueueConfig,
        shared_state: Arc<Mutex<Option<Instant>>>,
    ) -> Self {
        Self {
            config,
            last_execution: shared_state,
        }
    }

    #[cfg(test)]
    pub(crate) fn shared_stagger_state(&self) -> Arc<Mutex<Option<Instant>>> {
        self.last_execution.clone()
    }

    /// Execute a command with staggered start
    ///
    /// Ensures minimum delay between consecutive command executions
    /// to avoid resource conflicts.
    pub async fn execute_with_stagger<F>(&self, command_fn: F) -> Result<Child>
    where
        F: FnOnce() -> Command,
    {
        self.wait_for_stagger_slot().await;

        // Execute command
        let mut cmd = command_fn();
        cmd.spawn().map_err(OrchestratorError::Io)
    }

    /// Wait out the stagger delay and claim this execution's slot.
    ///
    /// Split out from [`Self::execute_with_stagger`] so a caller that must
    /// serialize the spawn itself against a separate admission gate can hold
    /// that gate across `spawn` alone. The shared-timestamp semantics are
    /// unchanged: the slot is claimed under the shared lock, which is released
    /// before the process is created either way.
    pub async fn wait_for_stagger_slot(&self) {
        let mut last = self.last_execution.lock().await;

        if let Some(last_time) = *last {
            let elapsed = last_time.elapsed();
            let delay = Duration::from_millis(self.config.stagger_delay_ms);

            if elapsed < delay {
                let wait_time = delay - elapsed;
                debug!("Stagger delay: waiting {:?} before next command", wait_time);
                tokio::time::sleep(wait_time).await;
            }
        }

        // Update execution time
        *last = Some(Instant::now());
    }

    /// Check if an error message matches retryable patterns
    pub fn is_retryable_error(&self, stderr: &str) -> bool {
        self.config.retry_error_patterns.iter().any(|pattern| {
            Regex::new(pattern)
                .map(|re| re.is_match(stderr))
                .unwrap_or_else(|e| {
                    warn!("Invalid retry pattern '{}': {}", pattern, e);
                    false
                })
        })
    }

    /// Decide whether a completed child exit is retried.
    ///
    /// Every admitted retry still needs an attempt under `max_retries` (the first
    /// attempt is numbered 1). After that:
    ///
    /// - a successful exit is never retried;
    /// - an observed Unix signal termination qualifies on its own, independently
    ///   of the pattern list and the duration;
    /// - a numerical nonzero exit qualifies only when the effective pattern list
    ///   is nonempty and either a pattern matches stderr or `duration` is strictly
    ///   under the threshold. A shell-encoded `128 + signal` value is a numerical
    ///   exit, and a missing code without a signal is not evidence of one.
    ///
    /// Callers must pass only the real status of a command that ended on its own:
    /// a stop, shutdown, runtime limit, or inactivity termination is decided by
    /// its own policy, never here.
    pub fn should_retry(
        &self,
        attempt: u32,
        duration: Duration,
        stderr: &str,
        status: ExitStatus,
    ) -> bool {
        // Check maximum retries
        if attempt >= self.config.max_retries {
            return false;
        }

        // Don't retry successful commands
        if status.success() {
            return false;
        }

        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            if status.signal().is_some() {
                return true;
            }
        }

        if status.code().is_none() || self.config.retry_error_patterns.is_empty() {
            return false;
        }

        self.is_retryable_error(stderr)
            || duration < Duration::from_secs(self.config.retry_if_duration_under_secs)
    }

    /// Execute a command with automatic retry on transient errors
    ///
    /// Retries exits admitted by [`Self::should_retry`].
    #[allow(dead_code)] // Public API for unified retry logic
    #[allow(clippy::redundant_closure)] // Closure needed to capture FnMut
    pub async fn execute_with_retry<F>(&self, mut command_fn: F) -> Result<std::process::ExitStatus>
    where
        F: FnMut() -> Command,
    {
        let mut attempt = 0;

        loop {
            attempt += 1;

            // Execute with stagger
            let start_time = Instant::now();
            let child = self.execute_with_stagger(|| command_fn()).await?;

            // Wait for completion and collect output
            let output = child
                .wait_with_output()
                .await
                .map_err(OrchestratorError::Io)?;
            let duration = start_time.elapsed();

            // Success case
            if output.status.success() {
                debug!(
                    "Command succeeded on attempt {} (duration: {:?})",
                    attempt, duration
                );
                return Ok(output.status);
            }

            // Check if retry is needed
            let stderr = String::from_utf8_lossy(&output.stderr);
            let exit_code = output.status.code().unwrap_or(-1);
            let should_retry = self.should_retry(attempt, duration, &stderr, output.status);

            if should_retry {
                warn!(
                    "Retryable error detected (attempt {}/{}), duration: {:.2}s, exit_code: {}: {}",
                    attempt,
                    self.config.max_retries,
                    duration.as_secs_f64(),
                    exit_code,
                    stderr.lines().next().unwrap_or("")
                );

                // Wait before retry
                tokio::time::sleep(Duration::from_millis(self.config.retry_delay_ms)).await;
                continue;
            }

            // Max retries exceeded or non-retryable error
            return Err(OrchestratorError::AgentCommand(format!(
                "Command failed after {} attempt(s): {}",
                attempt, stderr
            )));
        }
    }

    /// Execute a command with automatic retry and streaming output.
    ///
    /// This is the streaming variant of `execute_with_retry()`. It spawns the command,
    /// streams stdout/stderr to the provided callback, and retries on transient errors.
    ///
    /// # Arguments
    ///
    /// * `command_fn` - A function that creates the command to execute
    /// * `output_callback` - Optional async callback called for each output line
    /// * `operation_type` - Optional operation type for logging (e.g., "apply", "archive")
    /// * `change_id` - Optional change ID for logging
    ///
    /// # Returns
    ///
    /// Returns the final exit status and collected stderr (for logging/debugging).
    /// On failure after all retries, returns an error.
    #[allow(dead_code)] // Public API for unified retry logic
    #[allow(clippy::redundant_closure)]
    pub async fn execute_with_retry_streaming<F, C, Fut>(
        &self,
        mut command_fn: F,
        output_callback: Option<C>,
        operation_type: Option<&str>,
        change_id: Option<&str>,
    ) -> Result<(ExitStatus, String)>
    where
        F: FnMut() -> Command,
        C: Fn(StreamingOutputLine) -> Fut + Clone + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send,
    {
        let mut attempt = 0;

        loop {
            attempt += 1;
            let start_time = Instant::now();

            // Execute with stagger.
            // Callers (e.g., build_command in agent/runner.rs) are responsible for calling
            // configure_process_group() so that PGID == PID (via setsid) before spawning,
            // which is required for post-completion process-group cleanup to work correctly.
            let mut child = self.execute_with_stagger(|| command_fn()).await?;

            // Capture PID (= PGID if caller used setsid) before handing child to stream_and_wait.
            let pid = child.id().unwrap_or(0);

            // Stream output and collect stderr for retry decision
            let (status, stderr, inactivity_timeout_occurred) = self
                .stream_and_wait(&mut child, &output_callback, operation_type, change_id)
                .await?;
            let duration = start_time.elapsed();

            // Post-completion cleanup: sweep the process group with SIGTERM→SIGKILL to
            // ensure no background processes spawned by the agent command survive.
            if self.config.strict_process_cleanup && pid > 0 {
                cleanup_process_group(pid, 100, operation_type, change_id).await;
            }

            // Success case
            if status.success() {
                debug!(
                    "Command succeeded on attempt {} (duration: {:?})",
                    attempt, duration
                );
                return Ok((status, stderr));
            }

            // The inactivity kill is this helper's own decision, so its exit never
            // reaches the retry classifier.
            if inactivity_timeout_occurred {
                let exit_str = match status.code() {
                    Some(code) => format!("exit code {}", code),
                    None => "terminated by signal (no exit code)".to_string(),
                };
                let context = match (operation_type, change_id) {
                    (Some(op), Some(id)) => {
                        format!(" (operation: {}, change_id: {})", op, id)
                    }
                    (Some(op), None) => format!(" (operation: {})", op),
                    (None, Some(id)) => format!(" (change_id: {})", id),
                    (None, None) => String::new(),
                };
                return Err(OrchestratorError::AgentCommand(format!(
                    "Command terminated by inactivity timeout after {}s{}, {}",
                    self.config.inactivity_timeout_secs, context, exit_str,
                )));
            }

            // Check if retry is needed
            let exit_code = status.code().unwrap_or(-1);
            let should_retry = self.should_retry(attempt, duration, &stderr, status);

            if should_retry {
                warn!(
                    "Retryable error detected (attempt {}/{}), duration: {:.2}s, exit_code: {}: {}",
                    attempt,
                    self.config.max_retries,
                    duration.as_secs_f64(),
                    exit_code,
                    stderr.lines().next().unwrap_or("")
                );

                // Notify retry via callback
                if let Some(ref cb) = output_callback {
                    let retry_msg = format!(
                        "[Retry {}/{}] Command crashed, retrying in {}ms...",
                        attempt, self.config.max_retries, self.config.retry_delay_ms
                    );
                    cb(StreamingOutputLine::Stderr(retry_msg)).await;
                }

                // Wait before retry
                tokio::time::sleep(Duration::from_millis(self.config.retry_delay_ms)).await;
                continue;
            }

            // Max retries exceeded or non-retryable error
            return Err(OrchestratorError::AgentCommand(format!(
                "Command failed after {} attempt(s) with exit code {:?}: {}",
                attempt,
                status.code(),
                stderr.lines().next().unwrap_or("")
            )));
        }
    }

    /// Stream stdout/stderr from a child process and wait for completion.
    ///
    /// Reads stdout and stderr concurrently, calling the output callback for each line,
    /// while collecting stderr for retry decision.
    ///
    /// Monitors inactivity: if no output is received for `inactivity_timeout_secs`,
    /// logs a warning, waits `inactivity_kill_grace_secs`, then terminates the process.
    ///
    /// Returns (ExitStatus, stderr_output, inactivity_timeout_occurred)
    #[allow(dead_code)] // Used by execute_with_retry_streaming
    async fn stream_and_wait<C, Fut>(
        &self,
        child: &mut Child,
        output_callback: &Option<C>,
        operation_type: Option<&str>,
        change_id: Option<&str>,
    ) -> Result<(ExitStatus, String, bool)>
    where
        C: Fn(StreamingOutputLine) -> Fut + Clone + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send,
    {
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        // Use channels to collect stderr and send output
        let (stderr_tx, mut stderr_rx) = tokio::sync::mpsc::channel::<String>(100);

        // Channel to signal activity from output readers
        let (activity_tx, mut activity_rx) = tokio::sync::mpsc::channel::<()>(100);

        // Spawn stdout reader task
        let stdout_callback = output_callback.clone();
        let activity_tx_stdout = activity_tx.clone();
        let stdout_handle = tokio::spawn(async move {
            if let Some(stdout) = stdout {
                let mut reader = BufReader::new(stdout);
                let mut line_buf = String::new();
                let mut byte_buf = vec![0u8; 4096];
                loop {
                    match reader.read(&mut byte_buf).await {
                        Ok(0) => break, // EOF
                        Ok(n) => {
                            // Signal activity on byte reception (not line reception)
                            let _ = activity_tx_stdout.send(()).await;
                            let chunk = String::from_utf8_lossy(&byte_buf[..n]);
                            line_buf.push_str(&chunk);
                            // Emit complete lines
                            while let Some(pos) = line_buf.find('\n') {
                                let line = line_buf[..pos].trim_end_matches('\r').to_string();
                                line_buf.drain(..=pos);
                                if let Some(ref cb) = stdout_callback {
                                    cb(StreamingOutputLine::Stdout(line)).await;
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
                // Emit any remaining incomplete line (no trailing newline)
                if !line_buf.is_empty() {
                    if let Some(ref cb) = stdout_callback {
                        cb(StreamingOutputLine::Stdout(line_buf)).await;
                    }
                }
            }
        });

        // Spawn stderr reader task
        let stderr_callback = output_callback.clone();
        let activity_tx_stderr = activity_tx.clone();
        let stderr_handle = tokio::spawn(async move {
            let mut stderr_buffer = String::new();
            if let Some(stderr) = stderr {
                let mut reader = BufReader::new(stderr);
                let mut line_buf = String::new();
                let mut byte_buf = vec![0u8; 4096];
                loop {
                    match reader.read(&mut byte_buf).await {
                        Ok(0) => break, // EOF
                        Ok(n) => {
                            // Signal activity on byte reception (not line reception)
                            let _ = activity_tx_stderr.send(()).await;
                            let chunk = String::from_utf8_lossy(&byte_buf[..n]);
                            line_buf.push_str(&chunk);
                            // Emit complete lines
                            while let Some(pos) = line_buf.find('\n') {
                                let line = line_buf[..pos].trim_end_matches('\r').to_string();
                                line_buf.drain(..=pos);
                                stderr_buffer.push_str(&line);
                                stderr_buffer.push('\n');
                                if let Some(ref cb) = stderr_callback {
                                    cb(StreamingOutputLine::Stderr(line)).await;
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
                // Emit any remaining incomplete line (no trailing newline)
                if !line_buf.is_empty() {
                    stderr_buffer.push_str(&line_buf);
                    stderr_buffer.push('\n');
                    if let Some(ref cb) = stderr_callback {
                        cb(StreamingOutputLine::Stderr(line_buf)).await;
                    }
                }
            }
            // Send collected stderr through channel
            let _ = stderr_tx.send(stderr_buffer).await;
        });

        // Drop activity senders to allow activity_rx to complete when all readers finish
        drop(activity_tx);

        // Inactivity monitoring (if enabled)
        let inactivity_timeout_secs = self.config.inactivity_timeout_secs;
        let kill_grace_secs = self.config.inactivity_kill_grace_secs;
        let mut inactivity_timeout_occurred = false;

        if inactivity_timeout_secs > 0 {
            // Monitor activity with timeout
            let mut last_activity = Instant::now();
            let timeout_duration = Duration::from_secs(inactivity_timeout_secs);

            loop {
                let time_since_activity = last_activity.elapsed();
                let remaining = if time_since_activity < timeout_duration {
                    timeout_duration - time_since_activity
                } else {
                    Duration::from_secs(0)
                };

                tokio::select! {
                    // Activity signal received
                    activity = activity_rx.recv() => {
                        if activity.is_some() {
                            last_activity = Instant::now();
                        } else {
                            // Channel closed - all readers finished
                            break;
                        }
                    }
                    // Timeout waiting for activity
                    _ = tokio::time::sleep(remaining) => {
                        // Inactivity timeout triggered
                        inactivity_timeout_occurred = true;
                        let last_activity_age_secs = last_activity.elapsed().as_secs();

                        // Capture PID before killing for log context
                        let pid = child.id().unwrap_or(0);

                        // Get PGID for structured logging (Unix only).
                        #[cfg(unix)]
                        let pgid_opt: Option<u32> = if pid > 0 {
                            use nix::unistd::{getpgid, Pid};
                            getpgid(Some(Pid::from_raw(pid as i32)))
                                .ok()
                                .map(|p| p.as_raw() as u32)
                        } else {
                            None
                        };
                        #[cfg(not(unix))]
                        let pgid_opt: Option<u32> = None;

                        warn!(
                            pid,
                            pgid = pgid_opt,
                            timeout_secs = inactivity_timeout_secs,
                            grace_secs = kill_grace_secs,
                            last_activity_age_secs,
                            op = ?operation_type,
                            change_id = ?change_id,
                            "Inactivity timeout triggered: no output for {}s \
                             (pid={}, pgid={:?}, timeout={}s, grace={}s, \
                             last_activity_age={}s, op={:?}, change_id={:?})",
                            last_activity_age_secs, pid, pgid_opt,
                            inactivity_timeout_secs, kill_grace_secs,
                            last_activity_age_secs, operation_type, change_id
                        );

                        // Wait grace period
                        tokio::time::sleep(Duration::from_secs(kill_grace_secs)).await;

                        // Kill the process (and its process group if it's the group leader)
                        if pid > 0 {
                            warn!(
                                pid,
                                pgid = pgid_opt,
                                op = ?operation_type,
                                change_id = ?change_id,
                                "Grace period expired, sending SIGTERM to process \
                                 (pid={}, pgid={:?})",
                                pid, pgid_opt
                            );
                            #[cfg(unix)]
                            {
                                use nix::sys::signal::{kill, killpg, Signal};
                                use nix::unistd::{getpgid, Pid};
                                let pid_raw = Pid::from_raw(pid as i32);
                                // Get the actual process group ID
                                let pgid =
                                    getpgid(Some(pid_raw)).unwrap_or(pid_raw);
                                let (target_desc, sigterm_result, sigkill_result) =
                                    if pgid == pid_raw {
                                        // Process is its own group leader: kill the whole group
                                        let sr = killpg(pgid, Signal::SIGTERM);
                                        tokio::time::sleep(Duration::from_millis(500)).await;
                                        let kr = killpg(pgid, Signal::SIGKILL);
                                        ("process group", sr, kr)
                                    } else {
                                        // Process is in parent's group: only kill this process
                                        let sr = kill(pid_raw, Signal::SIGTERM);
                                        tokio::time::sleep(Duration::from_millis(500)).await;
                                        let kr = kill(pid_raw, Signal::SIGKILL);
                                        ("process", sr, kr)
                                    };
                                match sigterm_result {
                                    Ok(()) => {
                                        debug!(
                                            pid,
                                            pgid = pgid_opt,
                                            signal = "SIGTERM",
                                            target = target_desc,
                                            "SIGTERM delivered to {}", target_desc
                                        );
                                    }
                                    Err(e) => {
                                        warn!(
                                            pid,
                                            pgid = pgid_opt,
                                            signal = "SIGTERM",
                                            target = target_desc,
                                            errno = %e,
                                            op = ?operation_type,
                                            change_id = ?change_id,
                                            "SIGTERM failed for {} (pid={}, pgid={:?}): {}",
                                            target_desc, pid, pgid_opt, e
                                        );
                                    }
                                }
                                match sigkill_result {
                                    Ok(()) => {
                                        debug!(
                                            pid,
                                            pgid = pgid_opt,
                                            signal = "SIGKILL",
                                            target = target_desc,
                                            "SIGKILL delivered to {}", target_desc
                                        );
                                    }
                                    Err(e) => {
                                        warn!(
                                            pid,
                                            pgid = pgid_opt,
                                            signal = "SIGKILL",
                                            target = target_desc,
                                            errno = %e,
                                            op = ?operation_type,
                                            change_id = ?change_id,
                                            "SIGKILL failed for {} (pid={}, pgid={:?}): {}",
                                            target_desc, pid, pgid_opt, e
                                        );
                                    }
                                }
                            }
                            #[cfg(not(unix))]
                            {
                                let _ = child.kill().await;
                            }
                        }
                        break;
                    }
                }
            }
        } else {
            // No timeout monitoring - just drain activity signals
            while activity_rx.recv().await.is_some() {}
        }

        // Wait for both readers to complete
        let _ = stdout_handle.await;
        let _ = stderr_handle.await;

        // Collect stderr from channel
        let stderr_collected = stderr_rx.recv().await.unwrap_or_default();

        // Wait for process to complete
        let status = child.wait().await.map_err(OrchestratorError::Io)?;

        Ok((status, stderr_collected, inactivity_timeout_occurred))
    }

    /// Get the configuration (for testing and external access)
    #[allow(dead_code)] // Public API for testing and external access
    pub fn config(&self) -> &CommandQueueConfig {
        &self.config
    }
}

/// Output line type for streaming commands
#[allow(dead_code)] // Public API for execute_with_retry_streaming
#[derive(Debug, Clone)]
pub enum StreamingOutputLine {
    Stdout(String),
    Stderr(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_queue_config_conversion_preserves_all_values_and_fallbacks() {
        let configured = OrchestratorConfig {
            command_queue_stagger_delay_ms: Some(11),
            command_queue_max_retries: Some(12),
            command_queue_retry_delay_ms: Some(13),
            command_queue_retry_patterns: Some(vec!["configured-pattern".to_string()]),
            command_queue_retry_if_duration_under_secs: Some(14),
            command_inactivity_timeout_secs: Some(15),
            command_inactivity_kill_grace_secs: Some(16),
            command_inactivity_timeout_max_retries: Some(17),
            command_strict_process_cleanup: Some(false),
            command_max_runtime_secs: Some(18),
            acceptance_max_runtime_secs: Some(19),
            ..OrchestratorConfig::default()
        };

        let queue = CommandQueueConfig::from(&configured);
        assert_eq!(queue.stagger_delay_ms, 11);
        assert_eq!(queue.max_retries, 12);
        assert_eq!(queue.retry_delay_ms, 13);
        assert_eq!(queue.retry_error_patterns, ["configured-pattern"]);
        assert_eq!(queue.retry_if_duration_under_secs, 14);
        assert_eq!(queue.inactivity_timeout_secs, 15);
        assert_eq!(queue.inactivity_kill_grace_secs, 16);
        assert_eq!(queue.inactivity_timeout_max_retries, 17);
        assert!(!queue.strict_process_cleanup);
        assert_eq!(queue.max_runtime_secs, 18);
        assert_eq!(queue.acceptance_max_runtime_secs, 19);

        let defaults = CommandQueueConfig::from(&OrchestratorConfig::default());
        assert_eq!(defaults.stagger_delay_ms, DEFAULT_STAGGER_DELAY_MS);
        assert_eq!(defaults.max_retries, DEFAULT_MAX_RETRIES);
        assert_eq!(defaults.retry_delay_ms, DEFAULT_RETRY_DELAY_MS);
        assert_eq!(defaults.retry_error_patterns, default_retry_patterns());
        assert_eq!(
            defaults.retry_if_duration_under_secs,
            DEFAULT_RETRY_IF_DURATION_UNDER_SECS
        );
        assert_eq!(
            defaults.inactivity_timeout_secs,
            DEFAULT_COMMAND_INACTIVITY_TIMEOUT_SECS
        );
        assert_eq!(
            defaults.inactivity_kill_grace_secs,
            DEFAULT_COMMAND_INACTIVITY_KILL_GRACE_SECS
        );
        assert_eq!(
            defaults.inactivity_timeout_max_retries,
            DEFAULT_COMMAND_INACTIVITY_TIMEOUT_MAX_RETRIES
        );
        assert_eq!(
            defaults.strict_process_cleanup,
            DEFAULT_COMMAND_STRICT_PROCESS_CLEANUP
        );
        assert_eq!(defaults.max_runtime_secs, DEFAULT_COMMAND_MAX_RUNTIME_SECS);
        assert_eq!(
            defaults.acceptance_max_runtime_secs,
            DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS
        );

        // `0` is a configured value, not "unset": it must survive the
        // conversion as the explicit disable it is.
        let disabled = CommandQueueConfig::from(&OrchestratorConfig {
            command_max_runtime_secs: Some(0),
            ..OrchestratorConfig::default()
        });
        assert_eq!(disabled.max_runtime_secs, 0);
        assert_eq!(
            disabled.acceptance_max_runtime_secs, DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            "disabling the common budget never disables the Acceptance one"
        );
    }

    /// The precedence rule between the two limits, over nothing but numbers.
    ///
    /// It is deliberately pure: the common budget is a shared safety limit, the
    /// dedicated one has no disable token, and `min` versus "dedicated wins" has
    /// to be decidable without a configuration file, a process, or a clock.
    #[test]
    fn acceptance_runtime_limit_precedence_is_pure() {
        // The defaults: 30 minutes binds, not Apply's three hours.
        assert_eq!(acceptance_runtime_limit_secs(1_800, 10_800), 1_800);
        // `0` disables the *common* budget only.
        assert_eq!(acceptance_runtime_limit_secs(1_800, 0), 1_800);
        // A shorter positive common limit is an overriding safety bound, even
        // below the dedicated key's own configuration floor.
        assert_eq!(acceptance_runtime_limit_secs(1_800, 300), 300);
        assert_eq!(acceptance_runtime_limit_secs(1_800, 30), 30);
        assert_eq!(acceptance_runtime_limit_secs(1_800, 1), 1);
        // A configured dedicated limit below the common one is honored.
        assert_eq!(acceptance_runtime_limit_secs(600, 10_800), 600);
        // Equal limits are neither doubled nor disabled.
        assert_eq!(acceptance_runtime_limit_secs(1_800, 1_800), 1_800);
    }

    /// Selection is by operation type and nothing else: the value stored for the
    /// common classes is never rewritten, so one runner serves both.
    #[test]
    fn effective_limit_is_selected_by_operation_type() {
        let config = CommandQueueConfig::from(&OrchestratorConfig {
            command_max_runtime_secs: Some(10_800),
            acceptance_max_runtime_secs: Some(1_800),
            ..OrchestratorConfig::default()
        });

        assert_eq!(
            config.effective_max_runtime_secs(Some(ACCEPTANCE_OPERATION_TYPE)),
            1_800
        );
        for other in [
            Some("apply"),
            Some("archive"),
            Some("analyze"),
            Some("resolve"),
            Some("cleanup-review"),
            Some("rejecting"),
            None,
        ] {
            assert_eq!(
                config.effective_max_runtime_secs(other),
                10_800,
                "{other:?} must keep the common limit"
            );
        }
        assert_eq!(
            config.max_runtime_secs, 10_800,
            "resolving a class deadline must not mutate the shared configuration"
        );
    }

    fn test_config() -> CommandQueueConfig {
        CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 100,
            max_retries: 2,
            retry_delay_ms: 50,
            retry_error_patterns: vec![
                r"Cannot find module".to_string(),
                r"ResolveMessage:".to_string(),
            ],
            retry_if_duration_under_secs: 5,
            inactivity_timeout_secs: 0, // Disabled for most tests
            inactivity_kill_grace_secs: 10,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        }
    }

    #[tokio::test]
    async fn test_stagger_delay() {
        let queue = CommandQueue::new(test_config());
        let start = Instant::now();

        // First execution - no delay
        let _child1 = queue
            .execute_with_stagger(|| Command::new("echo"))
            .await
            .unwrap();

        // Second execution - should wait ~100ms
        let _child2 = queue
            .execute_with_stagger(|| Command::new("echo"))
            .await
            .unwrap();

        let elapsed = start.elapsed();
        assert!(elapsed >= Duration::from_millis(90)); // Allow some tolerance
    }

    #[test]
    fn test_is_retryable_error_matches() {
        let queue = CommandQueue::new(test_config());
        assert!(queue.is_retryable_error("Error: Cannot find module 'foo'"));
        assert!(queue.is_retryable_error("ResolveMessage: failed to resolve"));
    }

    #[test]
    fn test_is_retryable_error_no_match() {
        let queue = CommandQueue::new(test_config());
        assert!(!queue.is_retryable_error("Syntax error"));
        assert!(!queue.is_retryable_error("Test failed"));
    }

    /// The status of a child that exited with `code`.
    fn exited(code: i32) -> ExitStatus {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            ExitStatus::from_raw(code << 8)
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::ExitStatusExt;
            ExitStatus::from_raw(code as u32)
        }
    }

    #[test]
    fn test_retry_on_retryable_error() {
        let queue = CommandQueue::new(test_config());
        let duration = Duration::from_secs(10); // Long duration
        let stderr = "Cannot find module 'test'";
        let status = exited(1);

        assert!(queue.should_retry(1, duration, stderr, status));
    }

    #[test]
    fn test_retry_on_short_duration() {
        let queue = CommandQueue::new(test_config());
        let duration = Duration::from_secs(2); // Short duration
        let stderr = "Some unknown error";
        let status = exited(1);

        assert!(queue.should_retry(1, duration, stderr, status));
    }

    #[test]
    fn test_no_retry_on_long_unmatched_exit() {
        // A numerical nonzero exit is not a crash by itself.
        let queue = CommandQueue::new(test_config());
        let duration = Duration::from_secs(10); // Long duration
        let stderr = "Test assertion failed"; // No pattern match

        assert!(!queue.should_retry(1, duration, stderr, exited(1)));
    }

    #[test]
    fn test_retry_on_long_duration_with_pattern() {
        let queue = CommandQueue::new(test_config());
        let duration = Duration::from_secs(10); // Long duration
        let stderr = "ResolveMessage: module not found";
        let status = exited(1);

        assert!(queue.should_retry(1, duration, stderr, status));
    }

    #[test]
    fn test_no_retry_on_success() {
        let queue = CommandQueue::new(test_config());
        let duration = Duration::from_secs(1);
        let stderr = "";
        let status = exited(0);

        assert!(!queue.should_retry(1, duration, stderr, status));
    }

    #[test]
    fn test_max_retries_exceeded() {
        let queue = CommandQueue::new(test_config());
        let duration = Duration::from_secs(1);
        let stderr = "Cannot find module";
        let status = exited(1);

        // First retry - should be allowed
        assert!(queue.should_retry(1, duration, stderr, status));

        // At max retries - should not retry
        assert!(!queue.should_retry(2, duration, stderr, status));
    }

    #[tokio::test]
    async fn test_execute_with_retry_streaming_success() {
        let queue = CommandQueue::new(test_config());

        // Simple echo command that succeeds
        let (status, stderr) = queue
            .execute_with_retry_streaming(
                || {
                    let mut cmd = Command::new("echo");
                    cmd.arg("hello");
                    cmd
                },
                None::<fn(StreamingOutputLine) -> std::future::Ready<()>>,
                None,
                None,
            )
            .await
            .unwrap();

        assert!(status.success());
        assert!(stderr.is_empty() || stderr.trim().is_empty());
    }

    #[tokio::test]
    async fn test_execute_with_retry_streaming_with_callback() {
        use std::process::Stdio;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let queue = CommandQueue::new(test_config());
        let output_count = Arc::new(AtomicUsize::new(0));
        let output_count_clone = output_count.clone();

        let callback = move |_line: StreamingOutputLine| {
            let count = output_count_clone.clone();
            async move {
                count.fetch_add(1, Ordering::SeqCst);
            }
        };

        let (status, _stderr) = queue
            .execute_with_retry_streaming(
                || {
                    let mut cmd = Command::new("sh");
                    cmd.args(["-c", "echo line1 && echo line2"])
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped());
                    cmd
                },
                Some(callback),
                None,
                None,
            )
            .await
            .unwrap();

        assert!(status.success());
        // At least 1 output line should be captured (callback is called for each line)
        // Note: The exact count may vary due to async timing
        assert!(
            output_count.load(Ordering::SeqCst) >= 1,
            "Expected at least 1 callback, got {}",
            output_count.load(Ordering::SeqCst)
        );
    }

    #[tokio::test]
    async fn test_execute_with_retry_streaming_failure_no_retry() {
        // Test with max_retries = 0 to ensure no retries happen
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 100,
            max_retries: 1, // Only 1 attempt allowed (no retries)
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0, // Disable short duration retry
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 10,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let queue = CommandQueue::new(config);

        // Command that fails (but we set max_retries=1, so no retry after first attempt)
        let result = queue
            .execute_with_retry_streaming(
                || {
                    let mut cmd = Command::new("sh");
                    cmd.args(["-c", "exit 1"]);
                    cmd
                },
                None::<fn(StreamingOutputLine) -> std::future::Ready<()>>,
                None,
                None,
            )
            .await;

        // max_retries=1: the first attempt (attempt=1) already reaches the limit.
        assert!(result.is_err());
    }

    #[cfg(feature = "heavy-tests")]
    #[tokio::test]
    async fn test_inactivity_timeout_triggers() {
        use std::process::Stdio;

        // Configure with short inactivity timeout (1 second)
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 100,
            max_retries: 1,
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 1,
            inactivity_kill_grace_secs: 1,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let queue = CommandQueue::new(config);

        // Command that sleeps without output (should trigger inactivity timeout)
        let start = Instant::now();
        let result = queue
            .execute_with_retry_streaming(
                || {
                    let mut cmd = Command::new("sleep");
                    cmd.arg("30").stdout(Stdio::piped()).stderr(Stdio::piped());
                    cmd
                },
                None::<fn(StreamingOutputLine) -> std::future::Ready<()>>,
                None,
                None,
            )
            .await;

        let elapsed = start.elapsed();

        // Should fail due to inactivity timeout + grace period (approximately 2 seconds)
        // Allow some margin for timing
        assert!(elapsed.as_secs_f64() >= 1.0 && elapsed.as_secs_f64() <= 6.0);

        // Process should have been killed
        if let Ok((status, _)) = result {
            // On Unix, killed processes typically have a signal exit code
            #[cfg(unix)]
            assert!(!status.success());
        } else {
            // Command execution may fail with error
            assert!(result.is_err());
        }
    }

    #[tokio::test]
    async fn test_no_timeout_with_periodic_output() {
        use std::process::Stdio;

        // Configure with inactivity timeout (1 second)
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 100,
            max_retries: 1,
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 1,
            inactivity_kill_grace_secs: 1,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let queue = CommandQueue::new(config);

        // Command that outputs periodically (every 0.2 second for 3 iterations)
        // Should NOT timeout because output keeps resetting the timer
        let (status, _) = queue
            .execute_with_retry_streaming(
                || {
                    let mut cmd = Command::new("sh");
                    cmd.args(["-c", "for i in 1 2 3; do echo \"line $i\"; sleep 0.2; done"])
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped());
                    cmd
                },
                None::<fn(StreamingOutputLine) -> std::future::Ready<()>>,
                None,
                None,
            )
            .await
            .unwrap();

        // Should succeed (no timeout)
        assert!(status.success());
    }

    #[tokio::test]
    async fn test_timeout_disabled_with_zero() {
        use std::process::Stdio;

        // Configure with timeout disabled (0)
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 100,
            max_retries: 1,
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 0, // Disabled
            inactivity_kill_grace_secs: 1,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let queue = CommandQueue::new(config);

        // Command that sleeps briefly without output
        // Should succeed because timeout is disabled
        let (status, _) = queue
            .execute_with_retry_streaming(
                || {
                    let mut cmd = Command::new("sleep");
                    cmd.arg("0.2").stdout(Stdio::piped()).stderr(Stdio::piped());
                    cmd
                },
                None::<fn(StreamingOutputLine) -> std::future::Ready<()>>,
                None,
                None,
            )
            .await
            .unwrap();

        // Should succeed (timeout disabled)
        assert!(status.success());
    }

    #[cfg(feature = "heavy-tests")]
    #[tokio::test]
    async fn test_inactivity_timeout_error_message_format() {
        use std::process::Stdio;

        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 1,
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 1,
            inactivity_kill_grace_secs: 1,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let queue = CommandQueue::new(config);

        let result = queue
            .execute_with_retry_streaming(
                || {
                    let mut cmd = Command::new("sleep");
                    cmd.arg("30").stdout(Stdio::piped()).stderr(Stdio::piped());
                    cmd
                },
                None::<fn(StreamingOutputLine) -> std::future::Ready<()>>,
                Some("apply"),
                Some("test-change"),
            )
            .await;

        assert!(result.is_err(), "Expected error due to inactivity timeout");
        let err = result.unwrap_err().to_string();

        // Must contain "inactivity timeout"
        assert!(
            err.contains("inactivity timeout"),
            "Error message must mention 'inactivity timeout': {err}"
        );
        // Must contain the timeout duration (1s)
        assert!(
            err.contains("1s"),
            "Error message must include timeout seconds '1s': {err}"
        );
        // Must contain operation context
        assert!(
            err.contains("apply"),
            "Error message must include operation 'apply': {err}"
        );
        // Must contain change_id context
        assert!(
            err.contains("test-change"),
            "Error message must include change_id 'test-change': {err}"
        );
    }

    #[tokio::test]
    async fn test_no_timeout_with_bytes_without_newlines() {
        use std::process::Stdio;

        // Inactivity timeout of 1 second; command emits bytes every 0.2s (no newlines)
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 1,
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 1,
            inactivity_kill_grace_secs: 1,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let queue = CommandQueue::new(config);

        // printf writes bytes without newlines; short sleep gaps between them
        let (status, _) = queue
            .execute_with_retry_streaming(
                || {
                    let mut cmd = Command::new("sh");
                    cmd.args([
                        "-c",
                        "printf '.'; sleep 0.2; printf '.'; sleep 0.2; printf '.'",
                    ])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                    cmd
                },
                None::<fn(StreamingOutputLine) -> std::future::Ready<()>>,
                None,
                None,
            )
            .await
            .unwrap();

        // Should succeed: bytes reset the timer even without newlines
        assert!(status.success());
    }

    /// Verify that stderr byte reception resets the inactivity timer even when
    /// stdout is silent.
    #[tokio::test]
    async fn test_no_timeout_with_stderr_only_bytes() {
        use std::process::Stdio;

        // Inactivity timeout of 1 second; command emits to stderr every 0.2s
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 1,
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 1,
            inactivity_kill_grace_secs: 1,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let queue = CommandQueue::new(config);

        // Write to stderr only (no stdout output)
        let (status, _) = queue
            .execute_with_retry_streaming(
                || {
                    let mut cmd = Command::new("sh");
                    cmd.args([
                        "-c",
                        "printf 'err1' >&2; sleep 0.2; printf 'err2' >&2; sleep 0.2; printf 'err3' >&2",
                    ])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                    cmd
                },
                None::<fn(StreamingOutputLine) -> std::future::Ready<()>>,
                None,
                None,
            )
            .await
            .unwrap();

        // Should succeed: stderr bytes reset the inactivity timer
        assert!(status.success());
    }

    /// The shared exit decision, and the streaming helper that acts on it.
    mod queue_retry_contract {
        use super::*;

        const SEC: Duration = Duration::from_secs(1);
        const MATCH: &str = "boom: Cannot find module 'x'";
        const OTHER: &str = "assertion failed";

        /// (label, patterns, threshold, duration, stderr, code, admitted)
        type Row<'a> = (&'a str, &'a [&'a str], u64, Duration, &'a str, i32, bool);

        fn queue(patterns: &[&str], threshold_secs: u64, max_retries: u32) -> CommandQueue {
            CommandQueue::new(CommandQueueConfig {
                stagger_delay_ms: 0,
                max_retries,
                retry_delay_ms: 0,
                retry_error_patterns: patterns.iter().map(|p| p.to_string()).collect(),
                retry_if_duration_under_secs: threshold_secs,
                ..test_config()
            })
        }

        #[test]
        fn numerical_exit_matrix() {
            let pat: &[&str] = &["Cannot find module"];
            let rows: &[Row] = &[
                ("success, fast and matching", pat, 5, SEC, MATCH, 0, false),
                ("fast unmatched", pat, 5, SEC / 2, OTHER, 1, true),
                ("fast matching", pat, 5, SEC / 2, MATCH, 1, true),
                ("equal unmatched", pat, 5, SEC * 5, OTHER, 1, false),
                ("long unmatched", pat, 5, SEC * 30, OTHER, 1, false),
                ("long matching", pat, 5, SEC * 30, MATCH, 1, true),
                ("empty list, fast", &[], 5, SEC / 2, OTHER, 1, false),
                (
                    "empty list, fast matching",
                    &[],
                    5,
                    SEC / 2,
                    MATCH,
                    1,
                    false,
                ),
                (
                    "empty list, long matching",
                    &[],
                    5,
                    SEC * 30,
                    MATCH,
                    1,
                    false,
                ),
                ("zero threshold", pat, 0, Duration::ZERO, OTHER, 1, false),
                ("zero threshold matching", pat, 0, SEC * 30, MATCH, 1, true),
                ("137, empty list", &[], 5, SEC / 2, OTHER, 137, false),
                ("137, long unmatched", pat, 5, SEC * 30, OTHER, 137, false),
                ("137, fast", pat, 5, SEC / 2, OTHER, 137, true),
                // An invalid regex matches nothing but still makes a nonempty list.
                ("invalid regex, long", &["["], 5, SEC * 30, "[", 1, false),
                ("invalid regex, fast", &["["], 5, SEC / 2, "[", 1, true),
                (
                    "invalid beside valid",
                    &["[", "boom"],
                    5,
                    SEC * 30,
                    MATCH,
                    1,
                    true,
                ),
            ];
            for (label, patterns, threshold, duration, stderr, code, admitted) in rows {
                let queue = queue(patterns, *threshold, 3);
                assert_eq!(
                    queue.should_retry(1, *duration, stderr, exited(*code)),
                    *admitted,
                    "{label}"
                );
            }
        }

        #[test]
        fn attempt_cap_outranks_every_eligible_exit() {
            let mut statuses = vec![exited(1)];
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                statuses.push(ExitStatus::from_raw(9));
            }
            for status in statuses {
                let admitted = |max_retries, attempt| {
                    queue(&["Cannot find module"], 5, max_retries).should_retry(
                        attempt,
                        SEC / 2,
                        MATCH,
                        status,
                    )
                };
                assert!(!admitted(0, 1), "{status:?}: zero cap");
                assert!(
                    !admitted(1, 1),
                    "{status:?}: first attempt spends a cap of 1"
                );
                assert!(admitted(3, 2), "{status:?}: below the cap");
                assert!(!admitted(3, 3), "{status:?}: exhausted");
                assert!(!admitted(3, 4), "{status:?}: past the cap");
            }
        }

        /// The *effective* list: omission means the built-in one, `[]` means none.
        #[test]
        fn omitted_patterns_are_the_defaults_and_explicit_empty_is_not() {
            let queue_of = |patterns: Option<Vec<String>>| {
                CommandQueue::new(CommandQueueConfig::from(&OrchestratorConfig {
                    command_queue_retry_patterns: patterns,
                    ..OrchestratorConfig::default()
                }))
            };
            let omitted = queue_of(None);
            let long = SEC * 30;
            assert!(omitted.should_retry(1, long, "Lock acquisition failed", exited(1)));
            assert!(omitted.should_retry(1, SEC / 2, OTHER, exited(1)));
            assert!(!omitted.should_retry(1, SEC * 5, OTHER, exited(1)));
            assert!(!omitted.should_retry(1, long, OTHER, exited(1)));

            let empty = queue_of(Some(Vec::new()));
            assert!(!empty.should_retry(1, long, "Lock acquisition failed", exited(1)));
            assert!(!empty.should_retry(1, SEC / 2, "Lock acquisition failed", exited(1)));
        }

        /// A real wait status of a real signal death, against its shell encoding.
        #[cfg(unix)]
        #[test]
        fn signal_evidence_is_the_wait_status_not_the_number() {
            let run = |script: &str| {
                std::process::Command::new("sh")
                    .args(["-c", script])
                    .status()
                    .expect("sh runs")
            };
            let signalled = run("kill -KILL $$");
            let encoded = run("exit 137");
            assert_eq!(signalled.code(), None);
            assert_eq!(encoded.code(), Some(137));

            let queue = queue(&[], 0, 2);
            assert!(queue.should_retry(1, SEC * 30, OTHER, signalled));
            assert!(!queue.should_retry(1, SEC * 30, OTHER, encoded));
            assert!(!queue.should_retry(2, SEC * 30, OTHER, signalled));
        }

        /// What one streaming invocation really did.
        #[cfg(unix)]
        struct Run {
            /// Child processes that started, each recorded by the child itself.
            starts: usize,
            /// Runner retry lines the callback received.
            notices: Vec<String>,
            result: Result<(ExitStatus, String)>,
        }

        /// Run `script` through the streaming helper, bounded by a hang guard.
        #[cfg(unix)]
        async fn stream(queue: &CommandQueue, script: &str) -> Run {
            use std::process::Stdio;
            let dir = tempfile::TempDir::new().unwrap();
            let starts = dir.path().join("starts");
            let body = format!("echo $$ >> '{}'; {script}", starts.display());
            let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
            let sink = lines.clone();
            let callback = move |line: StreamingOutputLine| {
                let sink = sink.clone();
                async move {
                    if let StreamingOutputLine::Stderr(text) = line {
                        sink.lock().unwrap().push(text);
                    }
                }
            };
            let result = tokio::time::timeout(
                Duration::from_secs(60),
                queue.execute_with_retry_streaming(
                    || {
                        let mut cmd = Command::new("sh");
                        cmd.args(["-c", &body])
                            .stdin(Stdio::null())
                            .stdout(Stdio::piped())
                            .stderr(Stdio::piped());
                        crate::process_manager::configure_process_group(&mut cmd);
                        cmd
                    },
                    Some(callback),
                    Some("apply"),
                    Some("change-a"),
                ),
            )
            .await
            .expect("hang guard");
            let notices = lines
                .lock()
                .unwrap()
                .iter()
                .filter(|line| line.starts_with("[Retry "))
                .cloned()
                .collect();
            Run {
                starts: std::fs::read_to_string(&starts)
                    .unwrap_or_default()
                    .lines()
                    .count(),
                notices,
                result,
            }
        }

        #[cfg(unix)]
        async fn assert_one_retry(queue: CommandQueue, script: &str) {
            let run = stream(&queue, script).await;
            assert_eq!(run.starts, 2, "{script}: one replacement process");
            assert_eq!(
                run.notices,
                ["[Retry 1/2] Command crashed, retrying in 0ms..."],
                "{script}"
            );
            let error = run.result.expect_err("both attempts failed").to_string();
            assert!(
                error.contains("Command failed after 2 attempt(s)"),
                "{script}: {error}"
            );
        }

        #[cfg(unix)]
        async fn assert_no_retry(queue: CommandQueue, script: &str) {
            let run = stream(&queue, script).await;
            assert_eq!(run.starts, 1, "{script}: no replacement process");
            assert!(run.notices.is_empty(), "{script}: {:?}", run.notices);
            let error = run.result.expect_err("the attempt failed").to_string();
            assert!(
                error.contains("Command failed after 1 attempt(s)"),
                "{script}: {error}"
            );
        }

        #[cfg(unix)]
        #[tokio::test]
        async fn streaming_admits_fast_and_matching_exits() {
            assert_one_retry(queue(&["no-such-text"], 3600, 2), "exit 3").await;
            assert_one_retry(
                queue(&["Cannot find module"], 0, 2),
                "echo 'Cannot find module x' >&2; exit 3",
            )
            .await;
        }

        #[cfg(unix)]
        #[tokio::test]
        async fn streaming_refuses_unmatched_and_opted_out_exits() {
            assert_no_retry(queue(&["no-such-text"], 0, 2), "exit 1").await;
            assert_no_retry(
                queue(&[], 3600, 2),
                "echo 'Cannot find module x' >&2; exit 1",
            )
            .await;
            assert_no_retry(queue(&[], 3600, 2), "exit 137").await;
        }

        #[cfg(unix)]
        #[tokio::test]
        async fn streaming_admits_a_real_signal_until_the_cap() {
            assert_one_retry(queue(&[], 0, 2), "kill -KILL $$").await;
            assert_no_retry(queue(&[], 0, 1), "kill -KILL $$").await;
            assert_no_retry(queue(&[], 0, 0), "kill -KILL $$").await;
        }

        #[cfg(unix)]
        #[tokio::test]
        async fn streaming_success_is_never_retried() {
            let run = stream(
                &queue(&["Cannot find module"], 3600, 3),
                "echo 'Cannot find module x' >&2; exit 0",
            )
            .await;
            assert_eq!(run.starts, 1);
            assert!(run.notices.is_empty(), "{:?}", run.notices);
            assert!(run.result.unwrap().0.success());
        }

        /// The helper's own inactivity kill is a signal death, under a policy that
        /// would admit both a signal and a fast exit. It is neither.
        ///
        /// Paused time fires the inactivity deadline as soon as the child is idle,
        /// possibly before its shell ran, so the spawn itself is what is counted.
        #[cfg(unix)]
        #[tokio::test(start_paused = true)]
        async fn streaming_inactivity_kill_is_not_retried() {
            use std::process::Stdio;
            use std::sync::atomic::{AtomicUsize, Ordering};

            let mut config = queue(&["Cannot find module"], 3600, 3).config;
            config.inactivity_timeout_secs = 1;
            config.inactivity_kill_grace_secs = 0;
            let queue = CommandQueue::new(config);
            let spawns = AtomicUsize::new(0);
            let notices = Arc::new(AtomicUsize::new(0));
            let seen = notices.clone();

            let error = queue
                .execute_with_retry_streaming(
                    || {
                        spawns.fetch_add(1, Ordering::SeqCst);
                        let mut cmd = Command::new("sleep");
                        cmd.arg("300").stdout(Stdio::piped()).stderr(Stdio::piped());
                        crate::process_manager::configure_process_group(&mut cmd);
                        cmd
                    },
                    Some(move |_line: StreamingOutputLine| {
                        seen.fetch_add(1, Ordering::SeqCst);
                        std::future::ready(())
                    }),
                    Some("apply"),
                    Some("change-a"),
                )
                .await
                .expect_err("an inactivity kill is a failure")
                .to_string();

            assert_eq!(spawns.load(Ordering::SeqCst), 1);
            assert_eq!(notices.load(Ordering::SeqCst), 0, "no retry notice");
            assert!(
                error.contains(
                    "Command terminated by inactivity timeout after 1s \
                     (operation: apply, change_id: change-a), \
                     terminated by signal (no exit code)"
                ),
                "{error}"
            );
        }

        /// After an inactivity timeout a numerical failure is still the timeout's
        /// result, and a success is still a success.
        #[cfg(unix)]
        #[tokio::test]
        #[cfg_attr(not(feature = "heavy-tests"), ignore)]
        async fn streaming_inactivity_owns_numerical_failures_and_keeps_success() {
            let mut config = queue(&["Cannot find module"], 3600, 3).config;
            config.inactivity_timeout_secs = 1;
            config.inactivity_kill_grace_secs = 0;
            let queue = CommandQueue::new(config);

            let failed = stream(&queue, "trap 'exit 3' TERM; sleep 300 & wait").await;
            assert_eq!(failed.starts, 1);
            assert!(failed.notices.is_empty(), "{:?}", failed.notices);
            let error = failed.result.expect_err("a failure").to_string();
            assert!(
                error.contains("inactivity timeout") && error.contains("exit code 3"),
                "{error}"
            );

            let ok = stream(&queue, "trap 'exit 0' TERM; sleep 300 & wait").await;
            assert_eq!(ok.starts, 1);
            assert!(ok.notices.is_empty(), "{:?}", ok.notices);
            assert!(ok.result.expect("success handling is kept").0.success());
        }
    }
}
