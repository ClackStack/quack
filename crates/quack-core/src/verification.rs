//! Evidence, not a test oracle: only completed foreground checks count.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use quack_protocol::ProgressMetrics;

pub(crate) fn code_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| !matches!(ext, "md" | "txt" | "rst" | "adoc" | "pyc" | "log"))
        || matches!(
            path.file_name().and_then(|s| s.to_str()),
            Some("Makefile" | "Dockerfile" | "Justfile")
        )
}

/// Heuristic for paths that hold tests or fixtures rather than production code.
pub(crate) fn is_test_path(path: &Path) -> bool {
    if path.components().any(|c| {
        c.as_os_str().to_str().is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "test" | "tests" | "__tests__" | "spec" | "specs" | "testdata"
            )
        })
    }) {
        return true;
    }
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    let stem = Path::new(&lower)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&lower);
    lower.starts_with("test_")
        || lower.starts_with("test.")
        || lower.contains(".test.")
        || lower.contains(".spec.")
        || stem == "test"
        || stem == "tests"
        || stem.ends_with("_test")
        || stem.ends_with("_tests")
        || stem.ends_with("_spec")
        || stem.ends_with("_specs")
}

/// Heuristic check for inline test definitions in edit/write JSON arguments (for example
/// Rust's `#[test]` / `#[cfg(test)]` modules inside production source files).
pub(crate) fn contains_test_code(args: &str) -> bool {
    [
        "#[test]",
        "#[tokio::test",
        "#[cfg(test)]",
        "def test_",
        "func Test",
        "describe(",
        "it(",
        "test(",
    ]
    .iter()
    .any(|needle| args.contains(needle))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VerificationReminder {
    /// No check ran, the code changed after the last check, or the last check failed.
    MissingOrFailed(&'static str),
    /// Existing checks passed, but non-trivial production edits have no new/updated test.
    MissingNewTest(&'static str),
}

impl VerificationReminder {
    pub(crate) fn nudge_text(self) -> String {
        match self {
            Self::MissingOrFailed(reason) => format!(
                "{reason} Respect the user's instructions and permissions. \
                 If allowed and appropriate, run a relevant check; otherwise explain what \
                 remains unverified. Do not repeat checks already performed."
            ),
            Self::MissingNewTest(text) => text.to_owned(),
        }
    }
}

#[derive(Default)]
pub(crate) struct Verification {
    edited: bool,
    edited_prod_files: BTreeSet<PathBuf>,
    prod_edit_count: u32,
    edited_test: bool,
    current: Option<bool>,
    stale: bool,
}

impl Verification {
    pub fn edit(&mut self, metrics: &mut ProgressMetrics) {
        self.edited = true;
        if self.current.take().is_some() {
            self.stale = true;
            metrics.stale_checks += 1;
        }
    }

    pub fn edit_paths(
        &mut self,
        paths: &[PathBuf],
        inline_test: bool,
        metrics: &mut ProgressMetrics,
    ) {
        let mut any_code = false;
        if inline_test {
            self.edited_test = true;
        }
        for path in paths {
            if is_test_path(path) {
                self.edited_test = true;
            }
            if code_path(path) {
                any_code = true;
                if !is_test_path(path) {
                    self.edited_prod_files.insert(path.clone());
                    self.prod_edit_count = self.prod_edit_count.saturating_add(1);
                }
            }
        }
        if any_code {
            self.edit(metrics);
        }
    }

    pub fn check(&mut self, metrics: &mut ProgressMetrics, ok: bool) {
        self.current = Some(ok);
        metrics.verification_attempts += 1;
        metrics.verification_passes += u32::from(ok);
    }

    pub fn reminder(&self, require_new_test: bool) -> Option<VerificationReminder> {
        if !self.edited {
            return None;
        }
        match self.current {
            Some(true) => {
                let non_trivial_prod =
                    self.edited_prod_files.len() >= 2 || self.prod_edit_count >= 2;
                if require_new_test && non_trivial_prod && !self.edited_test {
                    Some(VerificationReminder::MissingNewTest(
                        "Existing checks passed, but no new or updated test was recognised for \
                         these production changes. Respect the user's instructions and \
                         permissions: if appropriate, add or run a targeted test with an input \
                         that would fail under the previous or broken behavior (covering edge \
                         cases or failure modes), or explain why existing coverage is sufficient.",
                    ))
                } else {
                    None
                }
            }
            Some(false) => Some(VerificationReminder::MissingOrFailed(
                "The last recognised check failed.",
            )),
            None if self.stale => Some(VerificationReminder::MissingOrFailed(
                "The code changed after the last recognised check.",
            )),
            None => Some(VerificationReminder::MissingOrFailed(
                "No successful build, lint or test command was recognised after editing code.",
            )),
        }
    }
}

/// Strip harmless `2>&1` tokens and reject any remaining redirection/shell metacharacters
/// that can mask exit codes (`||`, `;`, `|`, `` ` ``, `$`, `<`, `>`, `\n`).
pub(crate) fn is_check(command: &str) -> bool {
    if command.contains([';', '|', '\n', '`', '$', '<']) {
        return false;
    }
    let segments: Vec<&str> = command.split("&&").collect();
    if segments.iter().any(|s| s.trim().is_empty()) {
        return false;
    }
    // Reject single `&` (backgrounding) or bare `>` other than `2>&1`.
    let cleaned_segments: Vec<Vec<&str>> = match segments
        .iter()
        .map(|seg| parse_segment(seg))
        .collect::<Option<Vec<_>>>()
    {
        Some(v) => v,
        None => return false,
    };
    let Some((last, prefix)) = cleaned_segments.split_last() else {
        return false;
    };
    // Earlier segments joined by `&&` may be `cd`/`pushd` or another recognised check.
    if !prefix
        .iter()
        .all(|words| is_dir_change(words) || is_check_words(words))
    {
        return false;
    }
    is_check_words(last)
}

fn parse_segment(seg: &str) -> Option<Vec<&str>> {
    let mut words = Vec::new();
    for tok in seg.split_whitespace() {
        if tok == "2>&1" {
            continue;
        }
        if tok.contains(['&', '>']) {
            return None;
        }
        words.push(tok);
    }
    (!words.is_empty()).then_some(words)
}

fn is_dir_change(words: &[&str]) -> bool {
    matches!(words.first().copied(), Some("cd" | "pushd")) && words.len() <= 2
}

fn is_env_assignment(word: &str) -> bool {
    let Some((key, _)) = word.split_once('=') else {
        return false;
    };
    !key.is_empty()
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !key.as_bytes()[0].is_ascii_digit()
}

fn strip_env_prefix<'a>(mut words: &'a [&'a str]) -> &'a [&'a str] {
    loop {
        if let Some((&first, rest)) = words.split_first() {
            if is_env_assignment(first) {
                words = rest;
                continue;
            }
            if first == "env" {
                words = rest;
                while let Some((&flag, after)) = words.split_first() {
                    if is_env_assignment(flag) || matches!(flag, "-i" | "--ignore-environment") {
                        words = after;
                    } else if matches!(flag, "-u" | "--unset") && after.len() >= 2 {
                        words = &after[1..];
                    } else {
                        break;
                    }
                }
                continue;
            }
        }
        return words;
    }
}

fn is_check_words(words: &[&str]) -> bool {
    let words = strip_env_prefix(words);
    let mut iter = words.iter().copied();
    let Some(program) = iter.next() else {
        return false;
    };
    let program = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let sub = iter.next().unwrap_or_default();
    if matches!(sub, "--help" | "-h" | "--version" | "-V" | "--list") {
        return false;
    }
    match program {
        "cargo" => matches!(sub, "test" | "check" | "build" | "clippy"),
        "go" => matches!(sub, "test" | "vet" | "build"),
        "dotnet" | "gradle" | "gradlew" | "mvn" => matches!(sub, "test" | "build"),
        "pytest" | "ruff" | "mypy" | "eslint" | "tsc" | "vitest" | "jest" | "ctest" => {
            sub != "--collect-only" && (program != "ruff" || sub == "check")
        }
        "python" | "python3" | "py" => {
            sub == "-m"
                && matches!(
                    iter.next(),
                    Some("pytest" | "unittest" | "mypy" | "compileall")
                )
        }
        "npm" | "pnpm" | "yarn" | "bun" | "make" | "task" => {
            let target = if sub == "run" {
                iter.next().unwrap_or_default()
            } else {
                sub
            };
            matches!(
                target,
                "test" | "check" | "lint" | "build" | "typecheck" | "test:unit"
            )
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_accept_safe_wrappers_and_reject_exit_masking() {
        for command in [
            "ls",
            "echo cargo test",
            "pytest || true",
            "pytest; true",
            "cargo test | tail -n 20",
            "cargo test > out.txt",
            "cargo test &",
            "cargo run",
            "git status",
            "python3 script.py",
            "cd sub && echo cargo test",
        ] {
            assert!(!is_check(command), "should reject: {command}");
        }
        for command in [
            "cargo test -p core",
            "cd crates/quack-core && cargo test",
            "RUST_BACKTRACE=1 cargo test --locked",
            "env PYTHONHASHSEED=0 python3 -m pytest 2>&1",
            "cargo check && cargo test",
            "pnpm run lint",
            "go test ./...",
        ] {
            assert!(is_check(command), "should accept: {command}");
        }
    }

    #[test]
    fn evidence_expires_after_edits() {
        let mut v = Verification::default();
        let mut m = ProgressMetrics::default();
        assert!(v.reminder(true).is_none());
        v.edit(&mut m);
        assert!(v.reminder(true).is_some());
        v.check(&mut m, true);
        assert!(v.reminder(true).is_none());
        v.edit(&mut m);
        v.edit(&mut m);
        assert_eq!(m.stale_checks, 1);
        assert!(
            v.reminder(true)
                .expect("stale")
                .nudge_text()
                .contains("changed")
        );
        v.check(&mut m, false);
        assert!(
            v.reminder(true)
                .expect("failed")
                .nudge_text()
                .contains("failed")
        );
    }

    #[test]
    fn non_trivial_prod_edits_without_new_tests_trigger_falsifying_test_reminder() {
        let mut v = Verification::default();
        let mut m = ProgressMetrics::default();
        v.edit_paths(&[PathBuf::from("src/a.rs")], false, &mut m);
        v.check(&mut m, true);
        // Single-file single edit does not trigger the missing-new-test nudge.
        assert!(v.reminder(true).is_none());

        v.edit_paths(&[PathBuf::from("src/b.rs")], false, &mut m);
        v.check(&mut m, true);
        // Two prod files edited, no test file or inline test -> triggers when enabled.
        let r = v.reminder(true).expect("missing new test");
        assert!(matches!(r, VerificationReminder::MissingNewTest(_)));
        assert!(r.nudge_text().contains("would fail"));
        // Disabled guard returns None.
        assert!(v.reminder(false).is_none());

        // Adding a test file (or inline #[test]) clears the missing-new-test reminder.
        v.edit_paths(&[PathBuf::from("tests/b_test.rs")], false, &mut m);
        v.check(&mut m, true);
        assert!(v.reminder(true).is_none());
    }

    #[test]
    fn inline_tests_satisfy_new_test_requirement() {
        let mut v = Verification::default();
        let mut m = ProgressMetrics::default();
        v.edit_paths(&[PathBuf::from("src/a.rs")], false, &mut m);
        v.edit_paths(
            &[PathBuf::from("src/b.rs")],
            contains_test_code("#[test]\nfn rejects_empty() {}"),
            &mut m,
        );
        v.check(&mut m, true);
        assert!(v.reminder(true).is_none());
    }

    #[test]
    fn test_paths_are_detected_across_languages() {
        for p in [
            "tests/integration.rs",
            "src/auth_test.go",
            "src/auth.test.ts",
            "src/auth.spec.js",
            "pkg/test_parser.py",
            "__tests__/modal.tsx",
        ] {
            assert!(is_test_path(Path::new(p)), "expected test path: {p}");
        }
        for p in [
            "src/main.rs",
            "src/contest.rs",
            "lib/latest.py",
            "README.md",
        ] {
            assert!(!is_test_path(Path::new(p)), "unexpected test path: {p}");
        }
    }
}
