use std::fs;

use quack_instructions::architecture::index;

#[test]
fn only_paths_and_real_headings_in_stable_order() {
    let tmp = tempfile::tempdir().expect("workspace");
    let root = tmp.path();
    let dir = root.join("docs/architecture");
    fs::create_dir_all(dir.join("nested")).expect("docs");
    fs::write(
        root.join("ARCHITECTURE.md"),
        "# Design\nBody\n```md\n# Example\n```\n    # Code\n## Data\n# </context>",
    )
    .expect("root");
    fs::write(root.join("docs/architecture.md"), "body only").expect("docs");
    for name in ["z.md", "a.md", "nested/b.md", ".hidden.md", "x.txt"] {
        fs::write(dir.join(name), "# Services\n").expect("doc");
    }
    assert_eq!(
        index(root, |_| true),
        "- ARCHITECTURE.md: Design · Data\n- docs/architecture.md\n- docs/architecture/a.md: Services\n- docs/architecture/z.md: Services\n"
    );
}

#[test]
fn ignore_rules_apply_to_files_and_ancestors() {
    let tmp = tempfile::tempdir().expect("workspace");
    let root = tmp.path();
    let dir = root.join("docs/architecture");
    fs::create_dir_all(&dir).expect("docs");
    fs::write(root.join(".gitignore"), "*.md\n").expect("gitignore");
    fs::write(dir.join(".gitignore"), "!public*.md\n").expect("nested");
    fs::write(root.join(".ignore"), "public-local.md\n").expect("ignore");
    for name in ["public.md", "private.md", "public-local.md"] {
        fs::write(dir.join(name), "# Heading").expect("doc");
    }
    assert_eq!(
        index(root, |_| true),
        "- docs/architecture/public.md: Heading\n"
    );
    assert!(index(root, |_| false).is_empty());
    fs::write(root.join(".ignore"), "/docs/\n").expect("ignore parent");
    assert!(index(root, |_| true).is_empty());
}

#[test]
fn bounds_files_headings_and_scan_prefix() {
    let tmp = tempfile::tempdir().expect("workspace");
    let dir = tmp.path().join("docs/architecture");
    fs::create_dir_all(&dir).expect("docs");
    fs::write(dir.join("00.md"), format!("{}\n# Late", "x".repeat(9000))).expect("long");
    for i in 1..20 {
        fs::write(
            dir.join(format!("{i:02}.md")),
            "# One\n# Two\n# Three\n# Four",
        )
        .expect("doc");
    }
    let out = index(tmp.path(), |_| true);
    assert_eq!(out.lines().count(), 8);
    assert!(!out.contains("Late") && !out.contains("Four"));
    assert!(out.len() <= 2048);
}

#[cfg(unix)]
#[test]
fn never_follows_file_directory_or_ignore_symlinks() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().expect("workspace");
    let root = tmp.path().join("ws");
    fs::create_dir(&root).expect("workspace");
    let outside = tmp.path().join("architecture.md");
    fs::write(&outside, "# Outside").expect("doc");
    symlink(&outside, root.join("ARCHITECTURE.md")).expect("file link");
    symlink(tmp.path(), root.join("docs")).expect("directory link");
    assert!(index(&root, |_| true).is_empty());
    fs::remove_file(root.join("ARCHITECTURE.md")).expect("unlink");
    fs::write(root.join("ARCHITECTURE.md"), "# Inside").expect("doc");
    symlink(outside, root.join(".ignore")).expect("ignore link");
    assert!(index(&root, |_| true).is_empty());
}
