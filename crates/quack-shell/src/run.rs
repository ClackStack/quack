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
/// Bound bytes queued by one invocation even if the live consumer never reads them.
const MAX_LIVE: usize = 256 * 1024;
const MAX_LIVE_CHUNKS: usize = 1024;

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
    /// Receives a bounded preview as output arrives, independent of final capture.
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
    /// Bytes read but not kept because of the capture limit.
    pub dropped_bytes: usize,
    /// One or more pipes closed with an error or were not drained to EOF.
    pub capture_incomplete: bool,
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
    let mut tree = KillOnDrop(Some(Tree::from_sandbox_child(&child)));
    let (mut stdout, mut stderr) = (child.take_stdout(), child.take_stderr());
    let (mut out_buf, mut err_buf) = ([0; 8192], [0; 8192]);
    let mut live = opts.on_output.map(|tx| Preview {
        tx,
        bytes_left: MAX_LIVE,
        chunks_left: MAX_LIVE_CHUNKS,
        stopped: false,
    });

    let mut captured = Vec::new();
    let mut dropped = 0usize;
    let mut status = None;
    let mut timed_out = false;
    let mut cancelled = false;
    let mut read_failed = stdout.is_none() || stderr.is_none();
    let deadline = tokio::time::sleep(opts.timeout);
    tokio::pin!(deadline);
    {
        // A sandboxed Windows child starts a blocking task for each wait.
        let wait = child.wait();
        tokio::pin!(wait);
        while status.is_none() || stdout.is_some() || stderr.is_some() {
            let (read, buf) = tokio::select! {
                biased;
                () = opts.cancel.cancelled() => {
                    cancelled = true;
                    break;
                }
                () = &mut deadline => {
                    timed_out = status.is_none();
                    break;
                }
                s = &mut wait, if status.is_none() => {
                    status = Some(s?);
                    deadline.as_mut().reset(tokio::time::Instant::now() + opts.drain);
                    continue;
                }
                // Use a fair inner select so one busy pipe does not starve the other.
                read = async {
                    tokio::select! {
                        out = read_pipe(&mut stdout, &mut out_buf), if stdout.is_some() => (out, &out_buf[..]),
                        err = read_pipe(&mut stderr, &mut err_buf), if stderr.is_some() => (err, &err_buf[..]),
                    }
                }, if stdout.is_some() || stderr.is_some() => read,
            };
            match read {
                Ok(n) => stash(live.as_mut(), &mut captured, &mut dropped, &buf[..n]),
                Err(_) => read_failed = true,
            }
        }
    }

    // Only reap the process group on timeout, cancellation, or abnormal exit so
    // background daemons intentionally detached by a cleanly exiting command survive.
    if timed_out || cancelled || status.is_none() {
        tree.kill();
        let _ = child.kill().await;
    } else {
        tree.disarm();
    }

    Ok(RunResult {
        exit_code: status.and_then(|s| s.code()),
        output: String::from_utf8_lossy(&captured).into_owned(),
        dropped_bytes: dropped,
        capture_incomplete: read_failed || stdout.is_some() || stderr.is_some(),
        timed_out,
        cancelled,
    })
}

struct Preview {
    tx: mpsc::UnboundedSender<String>,
    bytes_left: usize,
    chunks_left: usize,
    stopped: bool,
}

impl Preview {
    fn send(&mut self, bytes: &[u8]) {
        if self.stopped || bytes.is_empty() {
            return;
        }
        let keep = if self.chunks_left == 0 {
            0
        } else {
            self.bytes_left.min(bytes.len())
        };
        if keep > 0 {
            self.bytes_left -= keep;
            self.chunks_left -= 1;
            if self
                .tx
                .send(String::from_utf8_lossy(&bytes[..keep]).into_owned())
                .is_err()
            {
                self.stopped = true;
                return;
            }
        }
        if keep < bytes.len() {
            self.stopped = true;
            let _ = self
                .tx
                .send("\n… [live preview limit reached; see final output]\n".into());
        }
    }
}

fn stash(live: Option<&mut Preview>, captured: &mut Vec<u8>, dropped: &mut usize, bytes: &[u8]) {
    if let Some(live) = live {
        live.send(bytes);
    }
    let room = MAX_CAPTURE.saturating_sub(captured.len());
    captured.extend_from_slice(&bytes[..bytes.len().min(room)]);
    *dropped = dropped.saturating_add(bytes.len().saturating_sub(room));
}

async fn read_pipe(
    pipe: &mut Option<impl AsyncRead + Unpin>,
    buf: &mut [u8],
) -> std::io::Result<usize> {
    let result = match pipe.as_mut() {
        Some(pipe) => pipe.read(buf).await,
        None => return Ok(0),
    };
    if matches!(result, Ok(0) | Err(_)) {
        pipe.take();
    }
    result
}

/// The child's kill-on-drop flag does not stop grandchildren on Unix.
pub(crate) struct KillOnDrop(pub(crate) Option<Tree>);

impl KillOnDrop {
    pub(crate) fn kill(&mut self) {
        if let Some(tree) = self.0.take() {
            tree.kill();
        }
    }

    pub(crate) fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        self.kill();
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

    #[test]
    fn tiny_live_chunks_hit_a_message_limit_before_the_byte_limit() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut preview = Preview {
            tx,
            bytes_left: MAX_LIVE,
            chunks_left: MAX_LIVE_CHUNKS,
            stopped: false,
        };
        for _ in 0..MAX_LIVE_CHUNKS + 10 {
            preview.send(b"x");
        }
        for _ in 0..MAX_LIVE_CHUNKS {
            assert_eq!(rx.try_recv().expect("preview chunk"), "x");
        }
        assert!(
            rx.try_recv()
                .expect("limit marker")
                .contains("limit reached")
        );
        assert!(rx.try_recv().is_err());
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
        assert!(!r.capture_incomplete);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unread_live_preview_is_bounded_without_losing_final_capture() {
        let sh = ShellKind::detect("sh", None);
        let mut o = opts(10_000);
        o.drain = Duration::from_secs(2);
        let (tx, mut rx) = mpsc::unbounded_channel();
        o.on_output = Some(tx);
        let r = run(&sh, "dd if=/dev/zero bs=8192 count=640 2>/dev/null", o)
            .await
            .expect("runs without a live reader");
        assert_eq!(r.exit_code, Some(0));
        assert_eq!(r.output.len(), MAX_CAPTURE);
        assert_eq!(r.dropped_bytes, 1024 * 1024);
        assert!(!r.capture_incomplete);
        let mut live = String::new();
        while let Some(chunk) = rx.recv().await {
            live.push_str(&chunk);
        }
        assert!(live.bytes().filter(|&b| b == 0).count() <= MAX_LIVE);
        assert_eq!(live.matches("live preview limit reached").count(), 1);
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
        assert!(r.capture_incomplete, "the post-exit pipe did not reach EOF");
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
        assert!(r.output.contains("ready"));
        assert!(r.capture_incomplete);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_run_kills_grandchildren() {
        let sh = ShellKind::detect("sh", None);
        let mut o = opts(10_000);
        let dir = o
            .cwd
            .join(format!("quack-shell-drop-{}", std::process::id()));
        std::fs::create_dir(&dir).expect("test directory");
        o.cwd = dir.clone();
        let (tx, mut rx) = mpsc::unbounded_channel();
        o.on_output = Some(tx);
        let task = tokio::spawn(async move {
            run(&sh, "(i=0; while [ $i -lt 200 ] && [ ! -f go ]; do i=$((i+1)); sleep 0.02; done; if [ -f go ]; then touch survived; fi) & echo ready; wait", o).await
        });
        let ready = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await;
        task.abort();
        assert!(task.await.expect_err("future aborted").is_cancelled());
        std::fs::write(dir.join("go"), "").expect("release grandchild if alive");
        let survived = tokio::time::timeout(Duration::from_millis(500), async {
            while !dir.join("survived").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .is_ok();
        std::fs::remove_dir_all(&dir).expect("cleanup");
        assert_eq!(ready.expect("shell started").as_deref(), Some("ready\n"));
        assert!(!survived, "grandchild outlived the run future");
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

    #[cfg(unix)]
    #[tokio::test]
    async fn clean_exit_preserves_detached_background_daemon() {
        use nix::sys::signal::{Signal, kill};
        use nix::unistd::Pid;

        let sh = ShellKind::detect("sh", None);
        let dir = std::env::temp_dir().join(format!(
            "quack-shell-daemon-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir(&dir).expect("test dir");
        let mut o = opts(5_000);
        o.cwd = dir.clone();
        // Start a detached daemon that writes its PID and touches `alive` after the shell exits.
        let script = "(echo $$ > pid; sleep 0.25; touch alive; sleep 10) </dev/null >/dev/null 2>&1 & exit 0";
        let r = run(&sh, script, o).await.expect("runs");
        assert_eq!(r.exit_code, Some(0));
        assert!(!r.timed_out);
        let alive = tokio::time::timeout(Duration::from_secs(2), async {
            while !dir.join("alive").exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .is_ok();
        if let Ok(pid_str) = std::fs::read_to_string(dir.join("pid"))
            && let Ok(pid) = pid_str.trim().parse::<i32>()
        {
            let _ = kill(Pid::from_raw(pid), Signal::SIGKILL);
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(alive, "detached daemon should survive clean shell exit");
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
