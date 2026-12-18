//! Portable V1 packages contain only editable objects and the images those objects use.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MAX_PACKAGE: usize = 224 * 1024 * 1024;
const MAX_ASSETS: usize = 128 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Package<T> {
    format: String,
    version: u32,
    nodes: T,
    assets: BTreeMap<String, String>,
}

fn used(nodes: &BTreeMap<String, Node>) -> BTreeSet<&String> {
    nodes
        .values()
        .filter_map(|n| match &n.content {
            Content::Image { asset, .. } => Some(asset),
            _ => None,
        })
        .collect()
}

pub(super) fn encode(doc: &Document, store: &Store) -> Result<Vec<u8>> {
    let mut assets = BTreeMap::new();
    let mut total = 0;
    for id in used(doc.nodes()) {
        let data = store.asset(id)?;
        total += data.len();
        ensure!(total <= MAX_ASSETS, "作品素材超出 128 MB");
        assets.insert(id.clone(), STANDARD.encode(data));
    }
    let output = serde_json::to_vec(&Package {
        format: "opendesign".into(),
        version: 1,
        nodes: doc.nodes(),
        assets,
    })?;
    ensure!(output.len() <= MAX_PACKAGE, "作品文件过大");
    Ok(output)
}

fn decode(data: &[u8]) -> Result<(Document, BTreeMap<String, Vec<u8>>)> {
    let Package {
        format,
        version,
        mut nodes,
        assets,
    }: Package<BTreeMap<String, Node>> =
        serde_json::from_slice(data).context("无法解析作品文件")?;
    ensure!(format == "opendesign" && version == 1, "不支持的作品版本");
    ensure!(!nodes.is_empty(), "作品为空");
    ensure!(
        used(&nodes).into_iter().eq(assets.keys()),
        "素材缺失或包含未使用的素材"
    );
    let mut remap = BTreeMap::new();
    let mut images = BTreeMap::new();
    let mut total = 0;
    for (id, encoded) in assets {
        let bytes = STANDARD.decode(encoded)?;
        ensure!(storage::digest(&bytes) == id, "图片摘要不匹配");
        // Discard metadata before untrusted packages can reach any provider or external client.
        let png = graphics::normalize(&bytes, 4096)?;
        total += bytes.len().max(png.len());
        ensure!(total <= MAX_ASSETS, "作品素材超出 128 MB");
        let digest = storage::digest(&png);
        remap.insert(id, digest.clone());
        images.insert(digest, png);
    }
    for n in nodes.values_mut() {
        if let Content::Image { asset, .. } = &mut n.content {
            *asset = remap[asset].clone();
        }
    }
    Ok((Document::restore(1, nodes)?, images))
}

impl Host {
    pub(super) fn import(&mut self, path: &Path) -> Result<()> {
        // Opening a named pipe can block the host before handle-based checks run.
        ensure!(path.metadata()?.is_file(), "请选择普通作品文件");
        let data = assets::local(path, MAX_PACKAGE as u64)?;
        let (doc, images) = decode(&data)?;
        Scene::with_assets(&doc, |id| images.get(id).cloned().context("缺少图片"))?;
        for bytes in images.values() {
            self.store.save_asset(bytes)?;
        }
        let title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("导入作品");
        let id = self.store.import(&doc, title)?;
        self.switch(&id)
    }
}
