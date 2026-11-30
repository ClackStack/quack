//! Run one command with merged, ordered output, a timeout and cancellation.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::ShellKind;

/// Output kept in memory per command; the rest is counted but dropped.
const MAX_CAPTURE: usize = 4 * 1024 * 1024;

/// Default post-exit drain: how long output from grandchildren still holding the
/// pipes is waited for after the shell itself has exited.
pub const EXIT_DRAIN: Duration = Duration::from_millis(200);

#[derive(Debug)]
pub struct RunOptions {
    pub cwd: PathBuf,
    pub timeout: Duration,
    pub cancel: CancellationToken,
    /// Maximum time to drain output after the shell exits, even if grandchildren
    /// keep writing to the pipes. Any remaining descendants are then killed.
    /// [`EXIT_DRAIN`] unless a caller needs a wider margin.
    pub drain: Duration,
    /// Receives output chunks as they arrive (for live display).
    pub on_output: Option<mpsc::UnboundedSender<String>>,
    /// Run inside the OS sandbox with this policy.
    pub sandbox: Option<Arc<quack_sandbox::Policy>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunResult {
    /// The shell's exit code if observed; `None` if killed by a signal or before exit.
    pub exit_code: Option<i32>,
    /// stdout and stderr interleaved in arrival order.
    pub output: String,
    pub dropped_bytes: usize,
    pub timed_out: bool,
    pub cancelled: bool,
}

pub async fn run(shell: &ShellKind, script: &str, opts: RunOptions) -> std::io::Result<RunResult> {
    let mut cmd = match &opts.sandbox {
        Some(policy) => {
            quack_sandbox::sandboxed(policy, shell.program().as_os_str(), shell.args(script))
                .map_err(std::io::Error::other)?
        }
        None => quack_sandbox::unsandboxed(shell.program().as_os_str(), shell.args(script)),
    };
    cmd.current_dir(&opts.cwd)
        .stdin_null()
        .stdout_piped()
        .stderr_piped()
        .kill_on_drop(true)
        // Never wait on a pager or a credential prompt.
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("DEBIAN_FRONTEND", "noninteractive");
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: no console window flashes up for GUI-subsystem children.
        cmd.creation_flags(0x0800_0000);
    }

    let mut child = cmd.spawn()?;
    let tree = Tree::from_sandbox_child(&child);
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    if let Some(out) = child.take_stdout() {
        tokio::spawn(pump(out, tx.clone()));
    }
    if let Some(err) = child.take_stderr() {
        tokio::spawn(pump(err, tx.clone()));
    }
    drop(tx);

    let mut captured = Vec::new();
    let mut dropped = 0usize;
    let mut status = None;
    let mut timed_out = false;
    let mut cancelled = false;
    let deadline = tokio::time::sleep(opts.timeout);
    tokio::pin!(deadline);
    let mut output_open = true;

    while status.is_none() || output_open {
        tokio::select! {
            biased;
            () = opts.cancel.cancelled() => {
                cancelled = true;
                break;
            }
            () = &mut deadline => {
                timed_out = status.is_none();
                break;
            }
            s = child.wait(), if status.is_none() => {
                status = Some(s?);
                deadline.as_mut().reset(tokio::time::Instant::now() + opts.drain);
            }
            chunk = rx.recv(), if output_open => match chunk {
                Some(bytes) => stash(opts.on_output.as_ref(), &mut captured, &mut dropped, &bytes),
                None => output_open = false,
            },
        }
    }

    // On exit too: reap anything the shell left running in the background.
    tree.kill();
    if timed_out || cancelled || status.is_none() {
        let _ = child.kill().await;
    }

    Ok(RunResult {
        exit_code: status.and_then(|s| s.code()),
        output: String::from_utf8_lossy(&captured).into_owned(),
        dropped_bytes: dropped,
        timed_out,
        cancelled,
    })
}

/// Forward a chunk to the live callback, keep what fits in memory, count the rest as dropped.
fn stash(
    live: Option<&mpsc::UnboundedSender<String>>,
    captured: &mut Vec<u8>,
    dropped: &mut usize,
    bytes: &[u8],
) {
    if let Some(live) = live {
        let _ = live.send(String::from_utf8_lossy(bytes).into_owned());
    }
    let room = MAX_CAPTURE.saturating_sub(captured.len());
    captured.extend_from_slice(&bytes[..bytes.len().min(room)]);
    *dropped += bytes.len().saturating_sub(room);
}

async fn pump(mut r: impl AsyncRead + Unpin, tx: mpsc::UnboundedSender<Vec<u8>>) {
    let mut buf = vec![0u8; 8192];
    loop {
        match r.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if tx.send(buf[..n].to_vec()).is_err() {
                    return;
                }
            }
        }
    }
}

/// A child's process tree: its process group on Unix (start the child with
/// `process_group(0)`), its Job Object on Windows (closing it ends the tree).
#[derive(Debug)]
pub struct Tree {
    pid: Option<u32>,
    #[cfg(windows)]
    job: Option<crate::job::Job>,
}

impl Tree {
    #[cfg(unix)]
    pub fn new(child: &tokio::process::Child) -> Self {
        Self { pid: child.id() }
    }

    #[cfg(unix)]
    pub fn from_sandbox_child(child: &quack_sandbox::Child) -> Self {
        Self { pid: child.id() }
    }

    #[cfg(windows)]
    pub fn new(child: &tokio::process::Child) -> Self {
        Self::from_parts(child.id(), child.raw_handle())
    }

    #[cfg(windows)]
    pub fn from_sandbox_child(child: &quack_sandbox::Child) -> Self {
        Self::from_parts(child.id(), child.raw_handle())
    }

    #[cfg(windows)]
    fn from_parts(pid: Option<u32>, handle: Option<std::os::windows::io::RawHandle>) -> Self {
        // A grandchild started in the instant before assignment escapes the job;
        // `taskkill /T` below still finds it while its parent lives.
        let job = crate::job::Job::new().filter(|j| handle.is_some_and(|h| j.assign(h)));
        if job.is_none() {
            tracing::debug!("no job object for this command; using taskkill");
        }
        Self { pid, job }
    }

    #[cfg(unix)]
    pub fn kill(&self) {
        use nix::sys::signal::{Signal, killpg};
        use nix::unistd::Pid;
        if let Some(pid) = self.pid.and_then(|p| i32::try_from(p).ok()) {
            // ESRCH (group already gone) is the normal case.
            let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
        }
    }

    #[cfg(windows)]
    pub fn kill(&self) {
        if let Some(job) = &self.job {
            return job.kill();
        }
        if let Some(pid) = self.pid {
            let _ = std::process::Command::new("taskkill")
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(timeout_ms: u64) -> RunOptions {
        RunOptions {
            cwd: std::env::temp_dir(),
            timeout: Duration::from_millis(timeout_ms),
            drain: EXIT_DRAIN,
            cancel: CancellationToken::new(),
            on_output: None,
            sandbox: None,
        }
    }

    /// Runs on every OS with the default shell (pwsh/powershell/cmd on Windows).
    #[tokio::test]
    async fn default_shell_runs_echo() {
        let sh = ShellKind::detect("auto", std::env::var("SHELL").ok().as_deref());
        let r = run(&sh, "echo hello", opts(20_000)).await.expect("runs");
        assert_eq!(r.exit_code, Some(0), "{r:?}");
        assert!(r.output.contains("hello"), "{r:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn captures_both_streams_and_exit_code() {
        let sh = ShellKind::detect("sh", None);
        let r = run(&sh, "echo out; echo err >&2; exit 3", opts(5000))
            .await
            .expect("runs");
        assert_eq!(r.exit_code, Some(3));
        assert!(
            r.output.contains("out") && r.output.contains("err"),
            "{r:?}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn output_after_exit_reaches_the_live_callback() {
        let sh = ShellKind::detect("sh", None);
        let (tx, mut rx) = mpsc::unbounded_channel();
        // A grandchild holds the pipe open and writes only after the shell has exited.
        // The drain window is widened: on a loaded CI runner (macOS especially) fork and
        // exec of the grandchild can take longer than the 200ms default, which would
        // turn this code-path test into a race against machine speed.
        let mut o = opts(20_000);
        o.on_output = Some(tx);
        o.drain = Duration::from_secs(10);
        let r = run(&sh, "(sleep 0.05; echo tail) & exit 0", o)
            .await
            .expect("runs");
        assert_eq!(r.exit_code, Some(0));
        assert!(r.output.contains("tail"), "{r:?}");
        let mut live = String::new();
        while let Some(chunk) = rx.recv().await {
            live.push_str(&chunk);
        }
        assert!(
            live.contains("tail"),
            "the post-exit drain reached the live callback: {live:?}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn continuous_output_does_not_extend_the_post_exit_deadline() {
        let sh = ShellKind::detect("sh", None);
        let mut o = opts(20_000);
        o.drain = Duration::from_millis(500);
        // The writer is finite so it will exit even if the test non-regression guard fires.
        let script =
            "(i=0; while [ $i -lt 250 ]; do echo tick; i=$((i + 1)); sleep 0.02; done) & exit 0";
        let r = tokio::time::timeout(Duration::from_secs(3), run(&sh, script, o))
            .await
            .expect("drain should finish before the writer does")
            .expect("runs");
        assert_eq!(r.exit_code, Some(0));
        assert!(!r.timed_out);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancellation_interrupts_the_post_exit_drain() {
        let sh = ShellKind::detect("sh", None);
        let mut o = opts(20_000);
        o.drain = Duration::from_secs(10);
        let (tx, mut rx) = mpsc::unbounded_channel();
        o.on_output = Some(tx);
        let cancel = o.cancel.clone();
        let r = tokio::time::timeout(Duration::from_secs(3), async {
            let (result, ()) = tokio::join!(
                run(&sh, "(sleep 0.1; echo ready; sleep 4) & exit 0", o),
                async {
                    assert_eq!(rx.recv().await.as_deref(), Some("ready\n"));
                    cancel.cancel();
                }
            );
            result.expect("runs")
        })
        .await
        .expect("cancel should interrupt the drain");
        assert!(r.cancelled);
        assert_eq!(r.exit_code, Some(0));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn timeout_kills_the_group() {
        let sh = ShellKind::detect("sh", None);
        let started = std::time::Instant::now();
        let r = run(&sh, "sleep 30 & sleep 30", opts(300))
            .await
            .expect("runs");
        assert!(r.timed_out);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// The job kills the shell and the `ping` it started (CI runs this on Windows).
    #[cfg(windows)]
    #[tokio::test]
    async fn timeout_kills_the_job() {
        let sh = ShellKind::detect("cmd", None);
        let started = std::time::Instant::now();
        let r = run(&sh, "ping -n 30 127.0.0.1 > nul", opts(500))
            .await
            .expect("runs");
        assert!(r.timed_out, "{r:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
