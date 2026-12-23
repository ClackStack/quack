//! A small reference index, separate from AGENTS.md and never treated as instructions.

use std::fs;
use std::io::Read;
use std::path::Path;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

const MAX_ENTRIES: usize = 128;
const MAX_FILES: usize = 8;
const MAX_BYTES: usize = 2048;
const PREFIX: u64 = 8192;
const MAX_RULE_BYTES: u64 = 64 * 1024;

fn ordinary(path: &Path, directory: bool) -> bool {
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    // Windows junctions can redirect a directory without being symbolic links.
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    if directory {
        meta.is_dir()
    } else {
        meta.is_file()
    }
}

// Only consult ignore files inside the root. Fail closed for unsafe, invalid or
// oversized rules rather than reading documents that might be excluded.
#[derive(Default)]
struct Rules {
    git: Vec<Gitignore>,
    local: Vec<Gitignore>,
}

impl Rules {
    fn enter(&mut self, dir: &Path) -> Option<()> {
        if !ordinary(dir, true) {
            return None;
        }
        for (name, rules) in [(".gitignore", &mut self.git), (".ignore", &mut self.local)] {
            let path = dir.join(name);
            if matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            {
                continue;
            }
            if !ordinary(&path, false) {
                return None;
            }
            let mut text = String::new();
            fs::File::open(&path)
                .ok()?
                .take(MAX_RULE_BYTES + 1)
                .read_to_string(&mut text)
                .ok()?;
            if text.len() as u64 > MAX_RULE_BYTES {
                return None;
            }
            let mut builder = GitignoreBuilder::new(dir);
            for line in text.lines() {
                builder.add_line(None, line).ok()?;
            }
            rules.push(builder.build().ok()?);
        }
        Some(())
    }

    fn ignored(&self, path: &Path, directory: bool) -> bool {
        for rules in self.local.iter().rev().chain(self.git.iter().rev()) {
            let found = rules.matched(path, directory);
            if !found.is_none() {
                return found.is_ignore();
            }
        }
        false
    }
}

/// Called once, on opening a new session in a fully trusted workspace.
/// Probe two known files and at most one flat directory, never the workspace tree.
pub fn index(root: &Path, readable: impl Fn(&Path) -> bool) -> String {
    let mut rules = Rules::default();
    let mut out = String::new();
    let mut count = 0;
    let mut add = |rules: &Rules, path: &Path| {
        if count >= MAX_FILES
            || rules.ignored(path, false)
            || !ordinary(path, false)
            || !readable(path)
        {
            return;
        }
        count += 1;
        let Some(relative) = path.strip_prefix(root).ok().and_then(Path::to_str) else {
            return;
        };
        if relative.len() > 200
            || relative.contains(['<', '>'])
            || relative.chars().any(char::is_control)
        {
            return;
        }
        let Ok(file) = fs::File::open(path) else {
            return;
        };
        let mut bytes = Vec::new();
        if file.take(PREFIX).read_to_end(&mut bytes).is_err() || bytes.contains(&0) {
            return;
        }
        #[cfg(windows)]
        let relative = relative.replace('\\', "/");
        let mut row = format!("- {relative}");
        headings(&String::from_utf8_lossy(&bytes), &mut row);
        row.push('\n');
        if out.len() + row.len() <= MAX_BYTES {
            out.push_str(&row);
        }
    };
    if rules.enter(root).is_none() {
        return out;
    }
    add(&rules, &root.join("ARCHITECTURE.md"));
    let docs = root.join("docs");
    if rules.ignored(&docs, true) || rules.enter(&docs).is_none() {
        return out;
    }
    add(&rules, &docs.join("architecture.md"));
    let dir = docs.join("architecture");
    if rules.ignored(&dir, true) || rules.enter(&dir).is_none() {
        return out;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    let entries: Vec<_> = entries.take(MAX_ENTRIES + 1).collect();
    // Never pick an arbitrary filesystem-order subset of an oversized directory.
    if entries.len() <= MAX_ENTRIES {
        let mut paths: Vec<_> = entries.into_iter().flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path.extension().is_some_and(|ext| ext == "md")
                && !path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            {
                add(&rules, &path);
            }
        }
    }
    out
}

fn headings(text: &str, row: &mut String) {
    let mut fence: Option<(char, usize)> = None;
    let mut count = 0;
    for line in text.trim_start_matches('\u{feff}').lines() {
        if line.starts_with("    ") {
            continue;
        }
        let line = line.trim_start_matches(' ');
        if let Some((marker, width)) = fence {
            let tail = line.trim_start_matches(marker);
            if line.len() - tail.len() >= width && tail.trim().is_empty() {
                fence = None;
            }
            continue;
        }
        if line.starts_with("```") || line.starts_with("~~~") {
            let marker = char::from(line.as_bytes()[0]);
            fence = Some((marker, line.len() - line.trim_start_matches(marker).len()));
            continue;
        }
        let title = line.trim_start_matches('#');
        if !(1..=6).contains(&(line.len() - title.len())) || !title.starts_with([' ', '\t']) {
            continue;
        }
        let title = title.trim();
        if title.is_empty()
            || title.len() > 96
            || title.contains(['<', '>'])
            || title.chars().any(char::is_control)
        {
            continue;
        }
        row.push_str(if count == 0 { ": " } else { " · " });
        row.push_str(title);
        count += 1;
        if count == 3 {
            break;
        }
    }
}
