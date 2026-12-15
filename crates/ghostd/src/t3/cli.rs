//! Subprocess runner for the installed `t3` CLI.
//!
//! Security and privacy invariants enforced here:
//! - Message and answer text is **never** passed in `argv` or environment variables; it is
//!   piped strictly on `stdin` (`t3 thread send ... <thread> -`) and wiped on drop
//!   (`Zeroizing`).
//! - Ghost never reads T3 auth files, tokens, or T3's SQLite database; all server access goes
//!   exclusively through the `t3` CLI binary.
//! - Subprocess output capture is byte-bounded (`max_output_bytes`), timeouts terminate the
//!   child (`kill_on_drop(true)`), and `Debug`/tracing never log stdin, stdout, or stderr
//!   contents.

use std::fmt;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tracing::{debug, warn};
use zeroize::Zeroizing;

use super::types::{LOCAL_ENVIRONMENT_ID, T3Error, validate_identifier};

/// Default per-call timeout for `t3 thread list` / `t3 project list` / `t3 environment list`.
pub const DEFAULT_LIST_TIMEOUT: Duration = Duration::from_secs(15);
/// Default per-call timeout for `t3 thread show`.
pub const DEFAULT_SHOW_TIMEOUT: Duration = Duration::from_secs(15);
/// Default per-call timeout for `t3 thread send` without `--wait`.
pub const DEFAULT_ENQUEUE_TIMEOUT: Duration = Duration::from_secs(30);
/// Default per-call timeout for `t3 thread send --wait`.
pub const DEFAULT_WAIT_TIMEOUT: Duration = Duration::from_secs(300);
/// Default maximum bytes captured per output stream (stdout or stderr).
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;

/// Configuration for invoking the `t3` CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliConfig {
    /// Path or binary name of the `t3` executable (defaults to `"t3"`).
    pub program: PathBuf,
    /// Optional explicit `--base-dir` forwarded to `t3` (equivalent to `T3CODE_HOME`).
    /// Ghost never reads files inside this directory directly.
    pub base_dir: Option<PathBuf>,
    /// Environment identifier represented by this CLI target (defaults to `"local"`).
    pub environment_id: String,
    pub list_timeout: Duration,
    pub show_timeout: Duration,
    pub enqueue_timeout: Duration,
    pub wait_timeout: Duration,
    pub max_output_bytes: usize,
}

impl Default for CliConfig {
    fn default() -> Self {
        Self {
            program: PathBuf::from("t3"),
            base_dir: None,
            environment_id: LOCAL_ENVIRONMENT_ID.to_string(),
            list_timeout: DEFAULT_LIST_TIMEOUT,
            show_timeout: DEFAULT_SHOW_TIMEOUT,
            enqueue_timeout: DEFAULT_ENQUEUE_TIMEOUT,
            wait_timeout: DEFAULT_WAIT_TIMEOUT,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
        }
    }
}

impl CliConfig {
    /// Creates a config targeting a specific `t3` executable path (useful in tests with a fake
    /// `t3` script in a temporary directory).
    pub fn with_program(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }

    /// Validates configuration fields before spawning commands.
    pub fn validate(&self) -> Result<(), T3Error> {
        validate_identifier("environment_id", &self.environment_id)?;
        if let Some(dir) = &self.base_dir {
            let s = dir.to_str().ok_or(T3Error::InvalidProjectSelector {
                reason: "base_dir must be valid UTF-8",
            })?;
            if s.trim().is_empty() || s.starts_with('-') || s.chars().any(|c| c.is_control()) {
                return Err(T3Error::InvalidProjectSelector {
                    reason: "base_dir contains forbidden characters",
                });
            }
        }
        Ok(())
    }

    pub(crate) fn push_base_dir(&self, args: &mut Vec<String>) {
        if let Some(dir) = &self.base_dir
            && let Some(s) = dir.to_str()
        {
            args.push("--base-dir".to_string());
            args.push(s.to_string());
        }
    }
}

/// One invocation of the `t3` CLI.
///
/// Custom `Debug` omits `stdin` contents so private user speech cannot leak into logs.
pub struct CliRequest {
    pub operation: &'static str,
    pub args: Vec<String>,
    pub stdin: Option<Zeroizing<String>>,
    pub timeout: Duration,
}

impl fmt::Debug for CliRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliRequest")
            .field("operation", &self.operation)
            .field("args", &self.args)
            .field(
                "stdin_bytes",
                &self.stdin.as_ref().map(|s| s.len()).unwrap_or(0),
            )
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// Raw outcome of a `t3` CLI invocation.
///
/// Custom `Debug` omits `stdout`/`stderr` payload bytes so private replies cannot leak into logs.
pub struct CliOutput {
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl fmt::Debug for CliOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliOutput")
            .field("exit_code", &self.exit_code)
            .field("stdout_bytes", &self.stdout.len())
            .field("stderr_bytes", &self.stderr.len())
            .finish()
    }
}

impl CliOutput {
    pub(crate) fn stdout_str(&self) -> Result<&str, T3Error> {
        std::str::from_utf8(&self.stdout).map_err(|_| T3Error::ProtocolError {
            operation: "utf8 stdout",
        })
    }

    pub(crate) fn stderr_lossy(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.stderr)
    }
}

/// Abstraction over spawning the `t3` CLI binary, enabling both real fake-binary tests and
/// scripted unit tests.
#[async_trait]
pub trait T3Cli: Send + Sync {
    async fn run(&self, config: &CliConfig, request: CliRequest) -> Result<CliOutput, T3Error>;
}

/// Production [`T3Cli`] implementation that spawns the configured `t3` executable.
#[derive(Debug, Default, Clone, Copy)]
pub struct ProcessCli;

#[async_trait]
impl T3Cli for ProcessCli {
    async fn run(&self, config: &CliConfig, request: CliRequest) -> Result<CliOutput, T3Error> {
        config.validate()?;
        let started = Instant::now();
        let operation = request.operation;
        let max_bytes = config.max_output_bytes.max(1024);

        let mut cmd = Command::new(&config.program);
        cmd.args(&request.args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(if request.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                T3Error::CliNotFound
            } else {
                T3Error::ProcessIo(err)
            }
        })?;

        let child_stdin = child.stdin.take();
        let child_stdout = child
            .stdout
            .take()
            .ok_or_else(|| T3Error::ProcessIo(std::io::Error::other("missing stdout pipe")))?;
        let child_stderr = child
            .stderr
            .take()
            .ok_or_else(|| T3Error::ProcessIo(std::io::Error::other("missing stderr pipe")))?;

        let stdin_payload = request.stdin;

        let io_future = async move {
            let write_fut = async move {
                if let (Some(mut pipe), Some(payload)) = (child_stdin, stdin_payload) {
                    if let Err(err) = pipe.write_all(payload.as_bytes()).await
                        && err.kind() != std::io::ErrorKind::BrokenPipe
                    {
                        return Err(T3Error::ProcessIo(err));
                    }
                    if let Err(err) = pipe.shutdown().await
                        && err.kind() != std::io::ErrorKind::BrokenPipe
                    {
                        return Err(T3Error::ProcessIo(err));
                    }
                }
                Ok::<(), T3Error>(())
            };

            let stdout_fut = read_bounded(child_stdout, max_bytes, operation);
            let stderr_fut = read_bounded(child_stderr, max_bytes, operation);

            let (write_res, stdout_res, stderr_res) =
                tokio::join!(write_fut, stdout_fut, stderr_fut);
            let status = child.wait().await.map_err(T3Error::ProcessIo)?;

            // Propagate real write failures only if we didn't hit a bounded-read overflow first.
            let stdout = stdout_res?;
            let stderr = stderr_res?;
            write_res?;

            Ok::<CliOutput, T3Error>(CliOutput {
                exit_code: status.code(),
                stdout,
                stderr,
            })
        };

        let result = match tokio::time::timeout(request.timeout, io_future).await {
            Ok(inner) => inner,
            Err(_) => {
                warn!(
                    operation,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "t3: CLI command timed out"
                );
                return Err(T3Error::CliTimeout { operation });
            }
        };

        match &result {
            Ok(out) => {
                debug!(
                    operation,
                    exit_code = ?out.exit_code,
                    stdout_bytes = out.stdout.len(),
                    stderr_bytes = out.stderr.len(),
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "t3: CLI command finished"
                );
            }
            Err(err) => {
                warn!(
                    operation,
                    error = %err,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "t3: CLI command failed"
                );
            }
        }

        result
    }
}

async fn read_bounded<R: AsyncRead + Unpin>(
    reader: R,
    limit: usize,
    operation: &'static str,
) -> Result<Vec<u8>, T3Error> {
    let mut buf = Vec::new();
    let mut limited = reader.take((limit as u64).saturating_add(1));
    limited
        .read_to_end(&mut buf)
        .await
        .map_err(T3Error::ProcessIo)?;
    if buf.len() > limit {
        return Err(T3Error::CliOutputLimitExceeded { operation, limit });
    }
    Ok(buf)
}
