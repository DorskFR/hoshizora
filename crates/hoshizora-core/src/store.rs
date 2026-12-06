use std::path::Path;

use anyhow::Context;
use hoshizora_model::Graph;

pub fn save(graph: &Graph, path: &Path) -> anyhow::Result<()> {
    save_with(graph, path, false)
}

pub fn save_with(graph: &Graph, path: &Path, pretty: bool) -> anyhow::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let bytes = if pretty {
        serde_json::to_vec_pretty(graph)?
    } else {
        serde_json::to_vec(graph)?
    };
    std::fs::write(path, bytes).with_context(|| format!("writing {}", path.display()))
}

pub fn load(path: &Path) -> anyhow::Result<Graph> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))
}
