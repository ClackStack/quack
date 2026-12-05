//! Run one program directly (no shell): input on stdin, stdout and stderr kept apart, a
//! timeout and cancellation. Used for hooks, which answer on stdout.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use crate::Tree;
use crate::run::KillOnDrop;

/// Default output kept per stream; the rest is dropped.
const MAX_CAPTURE: usize = 1024 * 1024;

#[derive(Debug)]
pub struct ExecOptions {
    pub cwd: PathBuf,
    /// The whole environment: nothing else is inherited.
    pub env: BTreeMap<String, OsString>,
    pub stdin: Vec<u8>,
    /// Preserve all stdout, for hooks that explicitly request full context.
    pub full_stdout: bool,
    pub timeout: Duration,
    pub cancel: CancellationToken,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecResult {
    /// `None` when killed by a signal, timeout or cancellation.
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    /// At least one stream was truncated, failed to read, or was not drained to EOF.
    pub capture_incomplete: bool,
    pub timed_out: bool,
    pub cancelled: bool,
}

pub async fn exec(
    program: &Path,
    args: &[String],
    opts: ExecOptions,
) -> std::io::Result<ExecResult> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .current_dir(&opts.cwd)
        .env_clear()
        .envs(&opts.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    let mut child = cmd.spawn()?;
    let mut tree = KillOnDrop(Some(Tree::new(&child)));
    let stdin = child.stdin.take();
    let input = async move {
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(&opts.stdin).await;
            let _ = stdin.shutdown().await;
        }
    };
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (mut out, mut err) = (Capture::default(), Capture::default());
    let (status, timed_out, cancelled, drained) = {
        let drain = async {
            tokio::join!(
                out.read(stdout, (!opts.full_stdout).then_some(MAX_CAPTURE)),
                err.read(stderr, Some(MAX_CAPTURE)),
            );
        };
        let deadline = tokio::time::sleep(opts.timeout);
        tokio::pin!(drain, input, deadline);
        let (mut drained, mut wrote_input) = (false, false);
        let (status, timed_out, cancelled) = loop {
            tokio::select! {
                s = child.wait() => break (Some(s?), false, false),
                () = &mut deadline => break (None, true, false),
                () = opts.cancel.cancelled() => break (None, false, true),
                () = &mut drain, if !drained => drained = true,
                () = &mut input, if !wrote_input => wrote_input = true,
            }
        };
        // On exit too: nothing the program started outlives it.
        tree.kill();
        if status.is_none() {
            let _ = child.kill().await;
        }
        // Descendants may hold a pipe open. Keep what we've already read if the drain times out.
        if !drained {
            drained = tokio::time::timeout(Duration::from_millis(500), &mut drain)
                .await
                .is_ok();
        }
        (status, timed_out, cancelled, drained)
    };
    Ok(ExecResult {
        exit_code: status.and_then(|s| s.code()),
        stdout: String::from_utf8_lossy(&out.bytes).into_owned(),
        stderr: String::from_utf8_lossy(&err.bytes).into_owned(),
        capture_incomplete: !drained || out.incomplete || err.incomplete,
        timed_out,
        cancelled,
    })
}

#[derive(Default)]
struct Capture {
    bytes: Vec<u8>,
    incomplete: bool,
}

impl Capture {
    async fn read(&mut self, stream: Option<impl AsyncRead + Unpin>, limit: Option<usize>) {
        let Some(mut stream) = stream else { return };
        let mut buf = [0; 8192];
        loop {
            match stream.read(&mut buf).await {
                Ok(0) => return,
                Err(_) => {
                    self.incomplete = true;
                    return;
                }
                Ok(n) => {
                    let keep = limit.map_or(n, |cap| n.min(cap.saturating_sub(self.bytes.len())));
                    self.bytes.extend_from_slice(&buf[..keep]);
                    self.incomplete |= keep < n;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn capture_limits_are_optional() {
        let bytes = vec![b'x'; MAX_CAPTURE + 8192];
        let mut full = Capture::default();
        full.read(Some(bytes.as_slice()), None).await;
        assert_eq!(full.bytes, bytes);
        assert!(!full.incomplete);
        let mut limited = Capture::default();
        limited
            .read(Some(bytes.as_slice()), Some(MAX_CAPTURE))
            .await;
        assert_eq!(limited.bytes, bytes[..MAX_CAPTURE]);
        assert!(limited.incomplete);
    }

    #[tokio::test]
    async fn expired_drain_keeps_bytes_already_read() {
        let (mut writer, reader) = tokio::io::duplex(32);
        writer.write_all(b"partial output").await.expect("write");
        let mut capture = Capture::default();
        let drain =
            tokio::time::timeout(Duration::from_millis(25), capture.read(Some(reader), None));
        assert!(drain.await.is_err(), "the writer never closed the pipe");
        assert_eq!(capture.bytes, b"partial output");
    }

    fn opts(stdin: &str, timeout_ms: u64) -> ExecOptions {
        ExecOptions {
            cwd: std::env::temp_dir(),
            env: crate::inherited_env(None),
            stdin: stdin.as_bytes().to_vec(),
            full_stdout: false,
            timeout: Duration::from_millis(timeout_ms),
            cancel: CancellationToken::new(),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdin_in_streams_apart() {
        let sh = Path::new("/bin/sh");
        let args = ["-c".to_owned(), "cat; echo oops >&2; exit 2".to_owned()];
        let r = exec(sh, &args, opts("{\"a\":1}", 5000))
            .await
            .expect("runs");
        assert_eq!(r.exit_code, Some(2));
        assert_eq!(r.stdout, "{\"a\":1}");
        assert_eq!(r.stderr.trim(), "oops");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn timeout_kills_it() {
        let sh = Path::new("/bin/sh");
        let args = ["-c".to_owned(), "sleep 30 & sleep 30".to_owned()];
        let started = std::time::Instant::now();
        let r = exec(sh, &args, opts("", 300)).await.expect("runs");
        assert!(r.timed_out);
        assert_eq!(r.exit_code, None);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_execution_stops_grandchildren() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("quack-exec-drop-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&dir).expect("test directory");
        let mut options = opts("", 5000);
        options.cwd = dir.clone();
        let task = tokio::spawn(async move {
            exec(Path::new("/bin/sh"),&["-c".into(),"sh -c 'while test ! -f go; do sleep 0.02; done; touch done' & touch ready; wait".into()],options).await
        });
        tokio::time::timeout(Duration::from_secs(2), async {
            while !dir.join("ready").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("child started");
        task.abort();
        let _ = task.await;
        std::fs::write(dir.join("go"), "").expect("release grandchild if alive");
        tokio::time::sleep(Duration::from_millis(200)).await;
        let survived = dir.join("done").exists();
        std::fs::remove_dir_all(&dir).expect("cleanup");
        assert!(
            !survived,
            "grandchildren must stop when the execution future is dropped"
        );
    }

    /// `findstr` reads stdin and prints the lines that match; a missing file goes to stderr.
    #[cfg(windows)]
    #[tokio::test]
    async fn stdin_in_streams_apart() {
        let findstr = crate::resolve_program(
            "findstr",
            std::env::var_os("PATH").as_deref(),
            &std::env::temp_dir(),
        )
        .expect("findstr");
        let r = exec(&findstr, &["x".to_owned()], opts("x1\r\ny2\r\n", 10_000))
            .await
            .expect("runs");
        assert_eq!(r.exit_code, Some(0), "{r:?}");
        assert_eq!(r.stdout.trim(), "x1", "{r:?}");
        let args = ["x".to_owned(), "no-such-file.txt".to_owned()];
        let r = exec(&findstr, &args, opts("", 10_000)).await.expect("runs");
        assert_ne!(r.exit_code, Some(0), "{r:?}");
        assert!(r.stdout.is_empty() && !r.stderr.is_empty(), "{r:?}");
    }
}
