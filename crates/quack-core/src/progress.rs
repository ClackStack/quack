//! Turn-local observations. Keep only bounded fingerprints, not files or commands.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;

use quack_config::Guards;
use quack_protocol::ProgressMetrics;
use quack_tools::{Subject, ToolOutput};

use crate::verification::{self, Verification};

#[derive(Default)]
pub(crate) struct Progress {
    pub guards: Guards,
    pub metrics: ProgressMetrics,
    pub verification: Verification,
    pub step: u32,
    failures: Vec<(u64, u32)>,
    window: Vec<u64>,
    last_cycle: Option<(usize, usize)>,
    cycle_doses: u32,
    shell_patch_doses: u32,
    shell_fetch_doses: u32,
}

fn fingerprint(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

impl Progress {
    pub fn new(guards: Guards) -> Self {
        Self {
            guards,
            ..Self::default()
        }
    }

    pub fn observe(&mut self, subject: &Subject, name: &str, args: &str, out: &mut ToolOutput) {
        let read = matches!(name, "read" | "grep" | "glob" | "index" | "list_dir");
        let key = match subject {
            Subject::Edit(_) | Subject::Edits(_) => {
                if out.ok {
                    let inline_test = verification::contains_test_code(args);
                    self.verification
                        .edit_paths(subject.edited(), inline_test, &mut self.metrics);
                }
                fingerprint(subject.edited())
            }
            Subject::Shell(cmd) | Subject::ShellOutsideSandbox(cmd) => {
                if out.summary.starts_with("exit code ") && verification::is_check(cmd) {
                    self.verification.check(&mut self.metrics, out.ok);
                }
                fingerprint((name, cmd))
            }
            _ => fingerprint((name, args)),
        };
        if let Some(i) = self.failures.iter().position(|(k, _)| *k == key) {
            if out.ok {
                let (_, start) = self.failures.remove(i);
                self.metrics.recoveries += 1;
                self.metrics.recovery_steps += self.step - start;
            } else {
                self.metrics.repeated_failures += 1;
            }
        } else if !out.ok {
            if self.failures.len() == 32 {
                self.failures.remove(0);
            }
            self.failures.push((key, self.step));
        }
        if !read && out.ok {
            self.reset_cycle();
            return;
        }
        let mark = fingerprint((key, out.ok, &out.model));
        if read && out.ok && self.window.contains(&mark) {
            self.metrics.redundant_reads += 1;
        }
        if let Some((period, count)) = self.cycle(mark) {
            self.metrics.cycles += 1;
            if self.cycle_doses < self.guards.effective_cycle_doses() {
                self.cycle_doses += 1;
                let advice = if count == 1 {
                    "Try a different source of evidence or hypothesis."
                } else {
                    "Stop repeating this sequence. Explain the blocker if you cannot make progress."
                };
                out.model.push_str(&format!(
                    "\n\nNote: the last {period} operations repeated with unchanged results. {advice}"
                ));
            }
        }
    }

    /// Record workspace code edits performed directly by a shell command and, when a
    /// dedicated edit tool is offered, inject at most `shell_patch_max_doses` reminders.
    pub fn observe_shell_edits(
        &mut self,
        paths: &[PathBuf],
        edit_tool: Option<&str>,
        write_tool: Option<&str>,
        out: &mut ToolOutput,
    ) {
        if paths.is_empty() {
            return;
        }
        self.verification
            .edit_paths(paths, false, &mut self.metrics);
        let Some(edit_tool) = edit_tool else {
            return;
        };
        self.metrics.shell_patches += 1;
        if self.shell_patch_doses < self.guards.effective_shell_patch_doses() {
            self.shell_patch_doses += 1;
            let write_note = write_tool
                .map(|w| format!(" (or `{w}` for new files)"))
                .unwrap_or_default();
            out.model.push_str(&format!(
                "\n\nNote: this shell command modified workspace code files directly. \
                 Prefer `{edit_tool}`{write_note} for file changes so read-before-edit checks, \
                 syntax diagnostics, and diff review stay accurate."
            ));
        }
    }

    /// When `web_fetch` is available on the session's tool surface and the model runs a
    /// read-only HTTP fetch command (`curl`, `wget`, `iwr`, …) in the shell, nudge once per
    /// turn to use `web_fetch` instead.
    pub fn observe_shell_web_fetch(
        &mut self,
        subject: &Subject,
        web_fetch_tool: Option<&str>,
        out: &mut ToolOutput,
    ) {
        if !self.guards.enabled || self.shell_fetch_doses >= 1 {
            return;
        }
        let Some(web_fetch_tool) = web_fetch_tool else {
            return;
        };
        let (Subject::Shell(cmd) | Subject::ShellOutsideSandbox(cmd)) = subject else {
            return;
        };
        if !looks_like_shell_web_fetch(cmd) {
            return;
        }
        self.shell_fetch_doses += 1;
        out.model.push_str(&format!(
            "\n\nNote: `{web_fetch_tool}` is available for reading HTTP/HTTPS pages. \
             Prefer `{web_fetch_tool}` over shell commands like `curl`/`wget` when fetching web \
             pages (it works inside the sandbox and plan mode, extracts readable text, and \
             records fetches cleanly)."
        ));
    }

    fn reset_cycle(&mut self) {
        self.window.clear();
        self.last_cycle = None;
    }

    fn cycle(&mut self, mark: u64) -> Option<(usize, usize)> {
        let w = &mut self.window;
        if w.len() == 24 {
            w.remove(0);
        }
        w.push(mark);
        let n = w.len();
        // Count complete periods only, not every rotated suffix in ABABAB.
        let period = (2..=6.min(n / 2))
            .find(|&p| w[n - 2 * p..n - p] == w[n - p..] && w[n - p..].iter().any(|&m| m != mark));
        let Some(p) = period else {
            self.last_cycle = None;
            return None;
        };
        let count = self
            .last_cycle
            .filter(|(prev, _)| *prev == p)
            .map_or(0, |(_, c)| c);
        self.last_cycle = Some((p, count + 1));
        count.is_multiple_of(p).then_some((p, count / p + 1))
    }
}

/// Whether `cmd` invokes a shell HTTP fetch utility (`curl`, `wget`, `iwr`, …) to read an
/// `http://` or `https://` URL (skipping explicit POST/PUT/PATCH/DELETE/upload mutations).
fn looks_like_shell_web_fetch(cmd: &str) -> bool {
    let lower = cmd.to_ascii_lowercase();
    if !lower.contains("http://") && !lower.contains("https://") {
        return false;
    }
    for segment in cmd.split([';', '|', '&', '\n']) {
        let mut tokens = segment.split_whitespace().peekable();
        // Skip leading env assignments like `FOO=bar` or `env`.
        while let Some(tok) = tokens.peek() {
            if *tok == "env" || (tok.contains('=') && !tok.starts_with('-')) {
                tokens.next();
            } else {
                break;
            }
        }
        let Some(first) = tokens.next() else {
            continue;
        };
        let prog = first
            .trim_matches(['"', '\''])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(first)
            .to_ascii_lowercase();
        let prog = prog.strip_suffix(".exe").unwrap_or(&prog);
        if !matches!(
            prog,
            "curl" | "wget" | "iwr" | "invoke-webrequest" | "irm" | "invoke-restmethod"
        ) {
            continue;
        }
        let rest: Vec<&str> = tokens.map(|t| t.trim_matches(['"', '\''])).collect();
        if !rest.iter().any(|t| {
            let l = t.to_ascii_lowercase();
            l.contains("http://") || l.contains("https://")
        }) {
            continue;
        }
        let mut is_mutation = false;
        let mut i = 0;
        while i < rest.len() {
            let tok = rest[i];
            let low = tok.to_ascii_lowercase();
            if matches!(tok, "-d" | "-F" | "-T")
                || matches!(
                    low.as_str(),
                    "--data"
                        | "--data-raw"
                        | "--data-binary"
                        | "--data-urlencode"
                        | "--json"
                        | "--form"
                        | "--upload-file"
                        | "--post-data"
                        | "--post-file"
                )
                || low.starts_with("--data=")
                || low.starts_with("--json=")
                || low.starts_with("--post-data=")
            {
                is_mutation = true;
                break;
            }
            if (tok == "-X" || matches!(low.as_str(), "--request" | "-method"))
                && let Some(method) = rest.get(i + 1)
                && !matches!(method.to_ascii_lowercase().as_str(), "get" | "head")
            {
                is_mutation = true;
                break;
            }
            i += 1;
        }
        if !is_mutation {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_ignore_rotations_and_changed_output() {
        let mut progress = Progress::default();
        for key in [1, 2, 3, 1, 2, 3, 1, 2, 3] {
            let mut out = ToolOutput::ok(format!("file {key}"), "read");
            progress.observe(
                &Subject::Read("a".into()),
                "read",
                &key.to_string(),
                &mut out,
            );
        }
        assert_eq!(progress.metrics.cycles, 2);
        assert_eq!(progress.metrics.redundant_reads, 6);
        let mut out = ToolOutput::ok("new data", "read");
        progress.observe(&Subject::Read("a".into()), "read", "1", &mut out);
        assert_eq!(progress.metrics.redundant_reads, 6);
        assert_eq!(progress.metrics.cycles, 2);
    }

    #[test]
    fn guard_dose_caps_bound_cycle_and_shell_patch_notes() {
        let guards = Guards {
            cycle_max_doses: 1,
            shell_patch_max_doses: 1,
            ..Guards::default()
        };
        let mut progress = Progress::new(guards);
        let mut notes = 0;
        for key in [1, 2, 1, 2, 1, 2] {
            let mut out = ToolOutput::ok(format!("file {key}"), "read");
            progress.observe(
                &Subject::Read("a".into()),
                "read",
                &key.to_string(),
                &mut out,
            );
            if out.model.contains("repeated with unchanged results") {
                notes += 1;
            }
        }
        assert_eq!(progress.metrics.cycles, 2);
        assert_eq!(notes, 1);

        let mut first = ToolOutput::ok("exit code 0", "exit code 0");
        progress.observe_shell_edits(
            &[PathBuf::from("src/lib.rs")],
            Some("edit"),
            Some("write"),
            &mut first,
        );
        assert!(first.model.contains("Prefer `edit` (or `write`"));

        let mut second = ToolOutput::ok("exit code 0", "exit code 0");
        progress.observe_shell_edits(
            &[PathBuf::from("src/lib.rs")],
            Some("edit"),
            Some("write"),
            &mut second,
        );
        assert!(!second.model.contains("Prefer `edit`"));
        assert_eq!(progress.metrics.shell_patches, 2);
    }

    #[test]
    fn shell_web_fetch_nudge_fires_once_for_reads_and_skips_mutations() {
        assert!(looks_like_shell_web_fetch(
            "curl -fsSL https://docs.rs/tokio"
        ));
        assert!(looks_like_shell_web_fetch(
            "FOO=1 /usr/bin/wget https://example.com/a | head"
        ));
        assert!(looks_like_shell_web_fetch(
            "Invoke-WebRequest https://example.com"
        ));
        assert!(!looks_like_shell_web_fetch(
            "curl -X POST https://api.example.com/items"
        ));
        assert!(!looks_like_shell_web_fetch(
            "curl -d '{\"a\":1}' https://api.example.com/items"
        ));
        assert!(!looks_like_shell_web_fetch(
            "curl -F file=@a.txt https://api.example.com/upload"
        ));
        assert!(!looks_like_shell_web_fetch(
            "git clone https://github.com/org/repo.git"
        ));
        assert!(!looks_like_shell_web_fetch("curl --version"));

        let mut progress = Progress::default();
        let subj = Subject::Shell("curl -sL https://docs.rs/tokio".into());
        let mut first = ToolOutput::error("curl: (6) Could not resolve host: docs.rs");
        progress.observe_shell_web_fetch(&subj, Some("web_fetch"), &mut first);
        assert!(
            first
                .model
                .contains("Prefer `web_fetch` over shell commands"),
            "{}",
            first.model
        );

        let mut second = ToolOutput::ok("body", "exit code 0");
        progress.observe_shell_web_fetch(&subj, Some("web_fetch"), &mut second);
        assert!(
            !second.model.contains("Prefer `web_fetch`"),
            "capped at one dose per turn"
        );

        // Disabled guards suppress the nudge.
        let mut disabled = Progress::new(Guards {
            enabled: false,
            ..Guards::default()
        });
        let mut third = ToolOutput::ok("body", "exit code 0");
        disabled.observe_shell_web_fetch(&subj, Some("web_fetch"), &mut third);
        assert!(!third.model.contains("Prefer `web_fetch`"));
    }
}
