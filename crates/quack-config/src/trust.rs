//! Project trust records in `<user data>/trust.toml` (docs/plan/01-configuration.md#project-trust).
//!
//! A decision is stored with the canonical repo path and a fingerprint of every file in
//! `.quack/` outside the text and worktree folders. When the fingerprint changes,
//! the project layer is skipped until the user approves it again. A record without a
//! `hash` grants standing approval, but still requires a complete scan of regular files.

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::sha256::Sha256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrustDecision {
    Trusted,
    /// Load `config.toml` only: no item directories that can run executables.
    SettingsOnly,
    Ignored,
}

impl TrustDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::SettingsOnly => "settings-only",
            Self::Ignored => "ignored",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "trusted" | "trust" => Some(Self::Trusted),
            "settings-only" | "settings" => Some(Self::SettingsOnly),
            "ignored" | "ignore" => Some(Self::Ignored),
            _ => None,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct TrustFile {
    #[serde(default)]
    project: Vec<TrustRecord>,
}

#[derive(Debug, Deserialize)]
struct TrustRecord {
    path: String,
    decision: TrustDecision,
    #[serde(default)]
    hash: String,
}

impl TrustRecord {
    fn matches(&self, snapshot: &Snapshot) -> bool {
        self.hash.is_empty() || self.hash == snapshot.fingerprint
    }
}

/// Text folders and Quack's worktree storage are not trust-sensitive inputs.
const EXEMPT_DIRS: &[&str] = &["skills", "commands", "memory", "worktrees"];

/// Item folders named in the trust prompt, with what one file in each is.
const KINDS: &[(&str, &str)] = &[
    ("mcp.d", "MCP server"),
    ("hooks.d", "hook"),
    ("lsp.d", "language server"),
    ("providers.d", "provider"),
    ("profiles.d", "profile"),
    ("agents.d", "agent"),
    ("grammars", "grammar query file"),
];

const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;
const MAX_DEPTH: usize = 32;

fn lookup(user_data: &Path, workspace_root: &Path) -> Option<TrustRecord> {
    let text = crate::diagnostic::read_text(&user_data.join("trust.toml")).ok()?;
    let file: TrustFile = toml::from_str(&text).ok()?;
    let want = workspace_root.canonicalize().ok()?;
    file.project
        .into_iter()
        .rfind(|r| Path::new(&r.path).canonicalize().ok().as_deref() == Some(want.as_path()))
}

pub(crate) fn active_decision(
    user_data: &Path,
    workspace_root: &Path,
    project: &Path,
) -> Option<TrustDecision> {
    let record = lookup(user_data, workspace_root)?;
    if record.decision == TrustDecision::Ignored {
        return None;
    }
    let snapshot = inspect(project).ok()??;
    record.matches(&snapshot).then_some(record.decision)
}

pub(crate) fn check(
    dirs: &crate::Dirs,
    policy: crate::settings::ProjectConfigPolicy,
) -> (crate::ProjectStatus, Option<String>, ProjectSummary) {
    use crate::ProjectStatus;
    use crate::settings::ProjectConfigPolicy;

    let empty = ProjectSummary::default();
    if policy == ProjectConfigPolicy::Never {
        let state = if dirs.project.exists() {
            ProjectStatus::DisabledByPolicy
        } else {
            ProjectStatus::None
        };
        return (state, None, empty);
    }
    let record = (policy == ProjectConfigPolicy::TrustedOnly)
        .then(|| lookup(&dirs.user_data, &dirs.workspace_root))
        .flatten();
    if record
        .as_ref()
        .is_some_and(|r| r.decision == TrustDecision::Ignored)
    {
        return (ProjectStatus::Ignored, None, empty);
    }
    match inspect(&dirs.project) {
        Ok(None) => (ProjectStatus::None, None, empty),
        Ok(Some(snapshot)) => {
            let (state, fingerprint) = match record {
                _ if policy == ProjectConfigPolicy::Always => (ProjectStatus::Trusted, None),
                Some(r) if r.matches(&snapshot) => {
                    let state = if r.decision == TrustDecision::SettingsOnly {
                        ProjectStatus::SettingsOnly
                    } else {
                        ProjectStatus::Trusted
                    };
                    (state, (!r.hash.is_empty()).then_some(snapshot.fingerprint))
                }
                Some(_) => (ProjectStatus::Changed, None),
                None if snapshot.summary.is_empty() => (ProjectStatus::Trusted, None),
                None => (ProjectStatus::Untrusted, None),
            };
            (state, fingerprint, snapshot.summary)
        }
        Err(error) => {
            let state = if record.is_some() || policy == ProjectConfigPolicy::Always {
                ProjectStatus::Changed
            } else {
                ProjectStatus::Untrusted
            };
            (
                state,
                None,
                ProjectSummary {
                    error: Some(error),
                    ..empty
                },
            )
        }
    }
}

/// Store a decision for the workspace, replacing any earlier one. Comments and other
/// records in `trust.toml` are kept.
pub(crate) fn record(
    user_data: &Path,
    workspace_root: &Path,
    project: &Path,
    decision: TrustDecision,
) -> Result<PathBuf, String> {
    let fingerprint = if decision == TrustDecision::Ignored {
        if fs::symlink_metadata(project).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
            return Err(format!("{} does not exist", project.display()));
        }
        None
    } else {
        Some(
            inspect(project)?
                .ok_or("the project config directory is missing")?
                .fingerprint,
        )
    };
    let file = user_data.join("trust.toml");
    let text = match fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("cannot read {}: {e}", file.display())),
    };
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| format!("{}: {e}", file.display()))?;
    let root = workspace_root
        .canonicalize()
        .map_err(|e| format!("cannot resolve {}: {e}", workspace_root.display()))?;
    let path = root.display().to_string();
    let item = doc
        .entry("project")
        .or_insert(toml_edit::Item::ArrayOfTables(Default::default()));
    let records = item
        .as_array_of_tables_mut()
        .ok_or_else(|| format!("{}: `project` is not a list of tables", file.display()))?;
    records.retain(|t| {
        t.get("path")
            .and_then(|p| p.as_str())
            .and_then(|p| Path::new(p).canonicalize().ok())
            .is_none_or(|p| p != root)
    });
    let mut t = toml_edit::Table::new();
    t.insert("path", toml_edit::value(path));
    t.insert("decision", toml_edit::value(decision.as_str()));
    if let Some(fingerprint) = fingerprint {
        t.insert("hash", toml_edit::value(fingerprint));
    }
    records.push(t);
    fs::create_dir_all(user_data)
        .map_err(|e| format!("cannot create {}: {e}", user_data.display()))?;
    crate::atomic::write_via_tmp(&file, &doc.to_string())?;
    Ok(file)
}

struct Snapshot {
    fingerprint: String,
    summary: ProjectSummary,
}

fn inspect(project: &Path) -> Result<Option<Snapshot>, String> {
    let failed = |path: &Path, reason: &dyn std::fmt::Display| {
        format!(
            "Cannot verify project config at {}: {reason}",
            path.display()
        )
    };
    let meta = match fs::symlink_metadata(project) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(failed(project, &e)),
    };
    if linked(&meta) || !meta.is_dir() {
        return Err(failed(
            project,
            &"use a real directory, not a link or special file",
        ));
    }

    let mut files = Vec::new();
    let mut total_entries = 0;
    let mut stack = vec![(project.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| failed(&dir, &e))? {
            total_entries += 1;
            if total_entries > MAX_ENTRIES {
                return Err(failed(project, &"too many project config entries"));
            }
            let entry = entry.map_err(|e| failed(&dir, &e))?;
            let path = entry.path();
            let name = entry.file_name();
            if depth == 0
                && EXEMPT_DIRS
                    .iter()
                    .any(|exempt| name.eq_ignore_ascii_case(exempt))
            {
                continue;
            }
            let meta = fs::symlink_metadata(&path).map_err(|e| failed(&path, &e))?;
            if linked(&meta) {
                return Err(failed(
                    &path,
                    &"links are not supported; replace the link with a local file or directory",
                ));
            }
            if meta.is_dir() {
                if depth == MAX_DEPTH {
                    return Err(failed(&path, &"project configuration is nested too deeply"));
                }
                stack.push((path, depth + 1));
            } else if meta.is_file() {
                files.push(path);
            } else {
                return Err(failed(&path, &"not a regular file"));
            }
        }
    }
    files.sort();

    let mut h = Sha256::default();
    let mut total_bytes = 0;
    let mut names = Vec::new();
    let mut bytes = Vec::new();
    for path in &files {
        let relative = path.strip_prefix(project).map_err(|e| failed(path, &e))?;
        let rel = relative.as_os_str().as_encoded_bytes();
        let limit = MAX_FILE_BYTES.min(MAX_TOTAL_BYTES - total_bytes);
        bytes.clear();
        fs::File::open(path)
            .map_err(|e| failed(path, &e))?
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| failed(path, &e))?;
        if bytes.len() as u64 > limit {
            return Err(failed(
                path,
                &"project config exceeds the 4 MiB per-file or 32 MiB total verification limit",
            ));
        }
        total_bytes += bytes.len() as u64;
        h.update(&(rel.len() as u64).to_be_bytes());
        h.update(rel);
        h.update(&(bytes.len() as u64).to_be_bytes());
        h.update(&bytes);
        names.push(relative);
    }
    Ok(Some(Snapshot {
        fingerprint: format!("v2:{}", h.hex()),
        summary: ProjectSummary::from_paths(names),
    }))
}

fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions and other reparse points can redirect paths without being symlinks.
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// What a project's `.quack/` would add, for the trust prompt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectSummary {
    /// `config.toml` exists.
    pub settings: bool,
    /// `(count, what)` for each item folder with files, e.g. `(2, "MCP server")`.
    pub items: Vec<(usize, &'static str)>,
    /// Other files that need trust (scripts, unknown folders).
    pub other: usize,
    pub(crate) error: Option<String>,
}

impl ProjectSummary {
    pub fn read(project: &Path) -> Self {
        match inspect(project) {
            Ok(snapshot) => snapshot.map_or_else(Self::default, |s| s.summary),
            Err(error) => Self {
                error: Some(error),
                ..Self::default()
            },
        }
    }

    fn from_paths<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Self {
        let mut s = Self::default();
        let mut counts = vec![0usize; KINDS.len()];
        for rel in paths {
            if rel == Path::new("config.toml") {
                s.settings = true;
            } else if let Some(i) = KINDS.iter().position(|(dir, _)| rel.starts_with(dir)) {
                counts[i] += 1;
            } else {
                s.other += 1;
            }
        }
        s.items = KINDS
            .iter()
            .zip(counts)
            .filter(|(_, n)| *n > 0)
            .map(|((_, what), n)| (n, *what))
            .collect();
        s
    }

    /// Nothing in the folder can run anything or change settings.
    pub fn is_empty(&self) -> bool {
        self.error.is_none() && !self.settings && self.items.is_empty() && self.other == 0
    }

    /// "settings, 2 MCP servers, 1 hook".
    pub fn describe(&self) -> String {
        if let Some(error) = &self.error {
            return error.clone();
        }
        let mut parts = Vec::new();
        if self.settings {
            parts.push("settings".to_owned());
        }
        for (n, what) in &self.items {
            parts.push(format!("{n} {what}{}", if *n == 1 { "" } else { "s" }));
        }
        if self.other > 0 {
            parts.push(format!(
                "{} other file{}",
                self.other,
                if self.other == 1 { "" } else { "s" }
            ));
        }
        parts.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        fs::write(p, text).expect("write");
    }

    fn fingerprint(project: &Path) -> String {
        inspect(project)
            .expect("verify")
            .expect("project")
            .fingerprint
    }

    #[test]
    fn fingerprint_ignores_text_folders_and_sees_changes() {
        let tmp = tempfile::tempdir().expect("tmp");
        let p = tmp.path();
        write(p, "config.toml", "[ui]\nascii = true");
        write(p, "mcp.d/gh.toml", "command = [\"gh\"]");
        let first = fingerprint(p);
        write(p, "skills/x/SKILL.md", "text");
        write(p, "memory/notes/a.md", "text");
        assert_eq!(fingerprint(p), first, "text folders need no trust");
        write(p, "mcp.d/gh.toml", "command = [\"rg\"]");
        assert_ne!(fingerprint(p), first);
        write(p, "mcp.d/gh.toml", "command = [\"gh\"]");
        write(p, "mcp.d/sub/new.toml", "");
        assert_ne!(fingerprint(p), first, "new files count");
    }

    #[test]
    fn summary_counts_what_would_load() {
        let tmp = tempfile::tempdir().expect("tmp");
        let p = tmp.path();
        assert!(ProjectSummary::read(p).is_empty());
        write(p, "skills/x/SKILL.md", "text");
        assert!(ProjectSummary::read(p).is_empty());
        write(p, "config.toml", "");
        write(p, "mcp.d/a.toml", "");
        write(p, "mcp.d/b.toml", "");
        write(p, "hooks.d/c.toml", "");
        write(p, "run.sh", "");
        assert_eq!(
            ProjectSummary::read(p).describe(),
            "settings, 2 MCP servers, 1 hook, 1 other file"
        );
    }

    #[test]
    fn record_replaces_the_decision_and_keeps_comments() {
        let tmp = tempfile::tempdir().expect("tmp");
        let data = tmp.path().join("data");
        let repo = tmp.path().join("repo");
        let project = repo.join(".quack");
        write(&project, "config.toml", "");
        write(&data, "trust.toml", "# mine\n");
        record(&data, &repo, &project, TrustDecision::Ignored).expect("record");
        record(&data, &repo, &project, TrustDecision::Trusted).expect("record");
        let text = fs::read_to_string(data.join("trust.toml")).expect("read");
        assert!(text.contains("# mine\n"), "{text}");
        assert_eq!(text.matches("[[project]]").count(), 1, "{text}");
        assert_eq!(
            active_decision(&data, &repo, &project),
            Some(TrustDecision::Trusted)
        );
        write(&project, "mcp.d/x.toml", "command = [\"x\"]");
        assert_eq!(active_decision(&data, &repo, &project), None);
    }

    #[test]
    fn refuses_to_approve_a_file_over_the_verification_limit() {
        let tmp = tempfile::tempdir().expect("tmp");
        let repo = tmp.path();
        let project = repo.join(".quack");
        fs::create_dir(&project).expect("project dir");
        fs::File::create(project.join("config.toml"))
            .expect("file")
            .set_len(MAX_FILE_BYTES + 1)
            .expect("large file");
        let error = record(
            &repo.join("data"),
            repo,
            &project,
            TrustDecision::SettingsOnly,
        )
        .expect_err("incomplete fingerprint must not be saved");
        assert!(error.contains("verification limit"), "{error}");
    }

    #[test]
    fn covers_files_beyond_the_old_depth_limit() {
        let tmp = tempfile::tempdir().expect("tmp");
        let p = tmp.path();
        let deep = format!("{}config.toml", "sub/".repeat(12));
        write(p, &deep, "first");
        let before = fingerprint(p);
        write(p, &deep, "other");
        assert_ne!(fingerprint(p), before);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_project_root_links_and_links_to_files_or_directories() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().expect("tmp");
        let root = tmp.path();
        let project = root.join(".quack");
        write(root, "shared/config.toml", "[ui]\nascii = true");
        let shared = root.join("shared");
        symlink(&shared, &project).expect("project link");
        assert!(inspect(&project).is_err());
        fs::remove_file(&project).expect("unlink project");
        fs::create_dir(&project).expect("project directory");
        for (target, name) in [
            (shared.join("config.toml"), "config.toml"),
            (shared, "hooks.d"),
        ] {
            let link = project.join(name);
            symlink(target, &link).expect("link");
            assert!(inspect(&project).is_err());
            fs::remove_file(link).expect("unlink");
        }
    }

    #[cfg(unix)]
    #[test]
    fn linked_settings_are_not_loaded_after_project_approval() {
        use std::os::unix::fs::symlink;

        use crate::{LayerKind, ProjectStatus, testing::Fixture};

        let f = Fixture::new();
        f.write("repo/.quack/config.toml", "[ui]\nascii = true\n");
        f.load()
            .trust_project(TrustDecision::Trusted)
            .expect("approve");
        let approved = f.load();
        assert!(approved.settings.ui.ascii);

        let file = f.path("repo/.quack/config.toml");
        let local = f.path("repo/shared.toml");
        fs::rename(&file, &local).expect("move settings");
        symlink(local, file).expect("link settings");

        assert!(approved.project_trust_changed());
        assert!(
            !approved
                .item_layers()
                .iter()
                .any(|(kind, _)| *kind == LayerKind::Project)
        );
        let fresh = f.load();
        assert_eq!(fresh.project, ProjectStatus::Changed);
        assert!(!fresh.settings.ui.ascii);
        assert!(
            fresh
                .project_summary()
                .describe()
                .contains("links are not supported")
        );
    }
}
