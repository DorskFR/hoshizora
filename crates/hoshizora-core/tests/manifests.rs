#![cfg(unix)]

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use hoshizora_core::{Index, Packs, build_graph};

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("hoshizora-manifests-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("repo/web")).unwrap();
    std::fs::create_dir_all(dir.join("repo/py")).unwrap();
    std::fs::write(
        dir.join("repo/web/util.ts"),
        "export function hello() { return 1; }\n",
    )
    .unwrap();
    std::fs::write(dir.join("repo/py/app.py"), "def run():\n    return 1\n").unwrap();
    dir
}

fn index(root: &Path) -> Index {
    let files = hoshizora_adapters::index_tree(root).unwrap();
    assert_eq!(files.len(), 2);
    Index::new(build_graph(root, files, &Packs::builtin()))
}

fn dead(index: &Index, id: &str) -> bool {
    index
        .node(id)
        .unwrap_or_else(|| panic!("no node {id}"))
        .dead
}

#[test]
fn manifests_linked_to_dev_zero_are_skipped() {
    let dir = scratch("zero");
    let root = dir.join("repo");
    symlink("/dev/zero", root.join("web/package.json")).unwrap();
    symlink("/dev/zero", root.join("py/pyproject.toml")).unwrap();
    symlink("/dev/zero", root.join("pyproject.toml")).unwrap();

    let idx = index(&root);
    assert!(idx.node("fn:web/util.ts#hello").is_some());
    assert!(idx.node("fn:py/app.py#run").is_some());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn manifests_linked_outside_the_checkout_are_not_read() {
    let dir = scratch("outside");
    let root = dir.join("repo");
    std::fs::write(dir.join("package.json"), r#"{"main": "util.ts"}"#).unwrap();
    std::fs::write(
        dir.join("pyproject.toml"),
        "[project.scripts]\napp = \"py.app:run\"\n",
    )
    .unwrap();
    symlink(dir.join("package.json"), root.join("web/package.json")).unwrap();
    symlink(dir.join("pyproject.toml"), root.join("pyproject.toml")).unwrap();

    let idx = index(&root);
    assert!(dead(&idx, "fn:web/util.ts#hello"));
    assert!(dead(&idx, "fn:py/app.py#run"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn regular_manifests_still_mark_entry_points() {
    let dir = scratch("regular");
    let root = dir.join("repo");
    std::fs::write(root.join("web/package.json"), r#"{"main": "util.ts"}"#).unwrap();
    std::fs::write(
        root.join("pyproject.toml"),
        "[project.scripts]\napp = \"py.app:run\"\n",
    )
    .unwrap();

    let idx = index(&root);
    assert!(!dead(&idx, "fn:web/util.ts#hello"));
    assert!(!dead(&idx, "fn:py/app.py#run"));
    std::fs::remove_dir_all(&dir).unwrap();
}
