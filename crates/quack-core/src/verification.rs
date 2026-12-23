//! Evidence, not a test oracle: only completed foreground checks count.
use quack_protocol::ProgressMetrics;

pub(crate) fn code_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| !matches!(ext, "md" | "txt" | "rst" | "adoc" | "pyc" | "log"))
        || matches!(
            path.file_name().and_then(|s| s.to_str()),
            Some("Makefile" | "Dockerfile" | "Justfile")
        )
}

#[derive(Default)]
pub(crate) struct Verification {
    edited: bool,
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

    pub fn check(&mut self, metrics: &mut ProgressMetrics, ok: bool) {
        self.current = Some(ok);
        metrics.verification_attempts += 1;
        metrics.verification_passes += u32::from(ok);
    }

    pub fn reminder(&self) -> Option<&'static str> {
        if !self.edited {
            return None;
        }
        match self.current {
            Some(true) => None,
            Some(false) => Some("The last recognised check failed."),
            None if self.stale => Some("The code changed after the last recognised check."),
            None => {
                Some("No successful build, lint or test command was recognised after editing code.")
            }
        }
    }
}

pub(crate) fn is_check(command: &str) -> bool {
    // A pipeline or second command can mask the check's exit status.
    if command.contains([';', '|', '&', '\n', '`', '$', '<', '>']) {
        return false;
    }
    let mut words = command.split_whitespace();
    let Some(program) = words.next() else {
        return false;
    };
    let program = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let sub = words.next().unwrap_or_default();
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
                    words.next(),
                    Some("pytest" | "unittest" | "mypy" | "compileall")
                )
        }
        "npm" | "pnpm" | "yarn" | "bun" | "make" | "task" => {
            let target = if sub == "run" {
                words.next().unwrap_or_default()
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
    fn checks_are_not_arbitrary_commands() {
        for command in [
            "ls",
            "echo cargo test",
            "pytest || true",
            "cargo run",
            "git status",
            "python3 script.py",
        ] {
            assert!(!is_check(command));
        }
        for command in [
            "cargo test -p core",
            "python3 -m pytest",
            "pnpm run lint",
            "go test ./...",
        ] {
            assert!(is_check(command));
        }
    }
    #[test]
    fn evidence_expires_after_edits() {
        let mut v = Verification::default();
        let mut m = ProgressMetrics::default();
        assert!(v.reminder().is_none());
        v.edit(&mut m);
        assert!(v.reminder().is_some());
        v.check(&mut m, true);
        assert!(v.reminder().is_none());
        v.edit(&mut m);
        v.edit(&mut m);
        assert_eq!(m.stale_checks, 1);
        assert!(v.reminder().expect("stale").contains("changed"));
        v.check(&mut m, false);
        assert!(v.reminder().expect("failed").contains("failed"));
    }
}
