//! Turn-local observations. Keep only bounded fingerprints, not files or commands.
use crate::verification::{self, Verification};
use quack_protocol::ProgressMetrics;
use quack_tools::{Subject, ToolOutput};
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Default)]
pub(crate) struct Progress {
    pub metrics: ProgressMetrics,
    pub verification: Verification,
    pub step: u32,
    failures: Vec<(u64, u32)>,
    window: Vec<u64>,
    last_cycle: Option<(usize, usize)>,
}

fn fingerprint(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

impl Progress {
    pub fn observe(&mut self, subject: &Subject, name: &str, args: &str, out: &mut ToolOutput) {
        let read = matches!(name, "read" | "grep" | "glob" | "index" | "list_dir");
        let key = match subject {
            Subject::Edit(_) | Subject::Edits(_) => {
                if out.ok && subject.edited().iter().any(|p| verification::code_path(p)) {
                    self.verification.edit(&mut self.metrics);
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
}
