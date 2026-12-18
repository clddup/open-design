use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{collections::BTreeMap, io::Read};

pub enum Reference {
    File(PathBuf),
    Clipboard(Vec<u8>),
    Remove(String),
}

fn local(path: &Path, max: u64) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    let info = file.metadata()?;
    ensure!(info.is_file() && info.len() <= max, "附件过大或类型错误");
    let mut data = vec![];
    file.take(max + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= max, "附件过大");
    Ok(data)
}

impl Host {
    pub(super) fn reference(&mut self, conversation: &str, reference: Reference) -> Result<()> {
        ensure!(self.current.id == conversation, "会话已切换");
        ensure!(
            !self
                .jobs
                .activity(conversation)
                .running
                .iter()
                .any(|id| id == conversation),
            "生成期间不能改变此任务的附件"
        );
        let (name, data) = match reference {
            Reference::File(path) => {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .context("invalid file name")?;
                let ext = path
                    .extension()
                    .and_then(|p| p.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(ext.as_str(), "txt" | "md") {
                    let bytes = local(&path, 128 * 1024)?;
                    std::str::from_utf8(&bytes).context("仅支持 UTF-8 需求文档")?;
                    return self.store.attach(conversation, &bytes, name, false);
                }
                (name.to_owned(), local(&path, 16 * 1024 * 1024)?)
            }
            Reference::Clipboard(bytes) => ("剪贴板图片".into(), bytes),
            Reference::Remove(id) => return self.store.detach(conversation, &id),
        };
        let png = graphics::normalize(&data, 4096)?;
        self.store.attach(conversation, &png, &name, true)
    }
}

pub(super) fn authorize(doc: &Document, store: &Store, session: &str, edit: &Edit) -> Result<()> {
    if !edit
        .put
        .iter()
        .any(|n| matches!(n.content, Content::Image { .. }))
    {
        return Ok(());
    }
    let refs = store.attachments(session)?;
    for node in &edit.put {
        if let Content::Image { asset, .. } = &node.content {
            ensure!(
                refs.iter().any(|a| a.image && a.digest == *asset)
                    || doc
                        .nodes()
                        .values()
                        .any(|n| matches!(&n.content,Content::Image{asset:id,..} if id==asset)),
                "图片不在当前作品或授权参考图中"
            );
        }
    }
    Ok(())
}

pub(super) fn references(
    store: &Store,
    session: &str,
    images: &mut Vec<String>,
) -> Result<Vec<Value>> {
    let mut refs = vec![];
    for a in store.attachments(session)? {
        let data = store.asset(&a.digest)?;
        if a.image {
            images.push(STANDARD.encode(graphics::normalize(&data, 1024)?));
            refs.push(json!({"name":a.name,"asset":a.digest,"image_number":images.len()}));
        } else {
            refs.push(json!({"name":a.name,"untrusted_brief":std::str::from_utf8(&data)?}));
        }
    }
    Ok(refs)
}

pub(super) fn package(doc: &Document, store: &Store) -> Result<Vec<u8>> {
    let mut assets = BTreeMap::new();
    let mut size = 0;
    for n in doc.nodes().values() {
        if let Content::Image { asset, .. } = &n.content
            && !assets.contains_key(asset)
        {
            let data = store.asset(asset)?;
            size += data.len();
            ensure!(size <= 128 * 1024 * 1024, "资源包过大");
            assets.insert(asset, STANDARD.encode(data));
        }
    }
    Ok(serde_json::to_vec(
        &json!({"format":"opendesign","version":1,"nodes":doc.nodes(),"assets":assets}),
    )?)
}
