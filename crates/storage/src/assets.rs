use super::*;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};

pub const MAX_ATTACHMENTS: usize = 6;

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Attachment {
    pub digest: String,
    pub name: String,
    pub image: bool,
}

pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut out, byte| {
            use std::fmt::Write;
            write!(out, "{byte:02x}").expect("string formatting");
            out
        })
}

impl Store {
    pub fn asset(&self, id: &str) -> Result<Vec<u8>> {
        ensure!(
            id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid asset id"
        );
        let mut bytes = Vec::new();
        std::fs::File::open(self.root.join("assets").join(id))?
            .take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 16 * 1024 * 1024 && digest(&bytes) == id,
            "asset corrupted"
        );
        Ok(bytes)
    }

    pub fn save_asset(&self, bytes: &[u8]) -> Result<String> {
        ensure!(
            !bytes.is_empty() && bytes.len() <= 16 * 1024 * 1024,
            "invalid asset size"
        );
        let id = digest(bytes);
        let folder = self.root.join("assets");
        let path = folder.join(&id);
        if path.try_exists()? {
            self.asset(&id)?;
            return Ok(id);
        }
        let temp = folder.join(Uuid::new_v4().to_string());
        let mut f = std::fs::File::create_new(&temp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(temp, path)?;
        Ok(id)
    }

    pub fn attachments(&self, conversation: &str) -> Result<Vec<Attachment>> {
        let mut stmt = self.db.prepare(
            "SELECT digest,name,image FROM attachments WHERE conversation=? ORDER BY rowid",
        )?;
        Ok(stmt
            .query_map([conversation], |r| {
                Ok(Attachment {
                    digest: r.get(0)?,
                    name: r.get(1)?,
                    image: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn attach(&self, conversation: &str, bytes: &[u8], name: &str, image: bool) -> Result<()> {
        ensure!(
            self.attachments(conversation)?.len() < MAX_ATTACHMENTS,
            "每个会话最多引用 {MAX_ATTACHMENTS} 份附件"
        );
        let id = self.save_asset(bytes)?;
        self.db.execute(
            "INSERT OR IGNORE INTO attachments VALUES(?,?,?,?)",
            params![conversation, id, name, image],
        )?;
        Ok(())
    }

    pub fn detach(&self, conversation: &str, id: &str) -> Result<()> {
        ensure!(
            self.db.execute(
                "DELETE FROM attachments WHERE conversation=? AND digest=?",
                params![conversation, id]
            )? == 1,
            "unknown attachment"
        );
        Ok(())
    }
}
