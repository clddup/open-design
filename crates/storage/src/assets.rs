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
        Self::files(&self.db, conversation, false)
    }

    fn files(db: &Connection, conversation: &str, sent: bool) -> Result<Vec<Attachment>> {
        let mut stmt = db.prepare(if sent {
            "SELECT digest,name,image FROM sent_attachments WHERE conversation=? ORDER BY rowid"
        } else {
            "SELECT digest,name,image FROM attachments WHERE conversation=? ORDER BY rowid"
        })?;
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

    /// Bind the draft and its history entry atomically. A continuation reuses
    /// the last sent set, never the files being composed for the next turn.
    pub fn submit(&mut self, id: &str, text: &str, use_draft: bool) -> Result<Vec<Attachment>> {
        self.submit_with_scope(id, text, use_draft, None)
    }

    pub fn submit_with_scope(
        &mut self,
        id: &str,
        text: &str,
        use_draft: bool,
        scope: Option<&MessageScope>,
    ) -> Result<Vec<Attachment>> {
        let tx = self.db.transaction()?;
        let (role, draft) = if use_draft {
            ("user", Self::files(&tx, id, false)?)
        } else {
            ensure!(
                tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM messages WHERE conversation=? AND role='user')",
                    [id],
                    |r| r.get::<_, bool>(0),
                )?,
                "没有可继续的用户请求"
            );
            ("resume", Vec::new())
        };
        if let Some(scope) = scope {
            tx.execute(
                "INSERT INTO messages(conversation,role,body) VALUES(?,'scope_v1',?)",
                params![id, serde_json::to_string(scope)?],
            )?;
        }
        Self::insert_message(&tx, id, role, text, &draft)?;
        let references = if draft.is_empty() {
            Self::files(&tx, id, true)?
        } else {
            tx.execute("DELETE FROM sent_attachments WHERE conversation=?", [id])?;
            tx.execute(
                "INSERT INTO sent_attachments SELECT * FROM attachments WHERE conversation=? ORDER BY rowid",
                [id],
            )?;
            tx.execute("DELETE FROM attachments WHERE conversation=?", [id])?;
            draft
        };
        tx.commit()?;
        Ok(references)
    }

    pub fn attach(&self, conversation: &str, bytes: &[u8], name: &str, image: bool) -> Result<()> {
        ensure!(
            self.attachments(conversation)?.len() < MAX_ATTACHMENTS,
            "每条消息最多添加 {MAX_ATTACHMENTS} 个附件"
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

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> Result<Store> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        Ok(Store {
            db,
            root: PathBuf::new(),
        })
    }

    fn draft(store: &Store, id: &str, name: &str) -> Result<Attachment> {
        let digest = digest(name.as_bytes());
        store.db.execute(
            "INSERT INTO attachments VALUES(?,?,?,1)",
            params![id, digest, name],
        )?;
        Ok(Attachment {
            digest,
            name: name.into(),
            image: true,
        })
    }

    #[test]
    fn continuation_is_not_a_new_brief_even_with_identical_text() -> Result<()> {
        let mut s = workspace()?;
        let id = s.create(None)?;
        assert!(s.submit(&id, "继续", false).is_err());
        assert!(s.messages(&id)?.is_empty());
        s.submit(&id, "继续", true)?;
        s.message(&id, "paused", "paused")?;
        s.submit(&id, "继续", false)?;
        s.db.execute_batch(include_str!("schema.sql"))?;
        assert_eq!(s.list()?[0].last_turn, Some(LastTurn::Unfinished));
        s.message(&id, "status", "done")?;
        assert_eq!(s.list()?[0].last_turn, None);
        let messages = s.messages(&id)?;
        assert_eq!(messages[0].role, "user");
        assert_eq!(messages[2].role, "resume");
        Ok(())
    }

    #[test]
    fn selection_scope_roundtrips_with_the_submitted_message() -> Result<()> {
        let mut s = workspace()?;
        let id = s.create(None)?;
        let scope = MessageScope {
            ids: vec!["card".into()],
            restrict: true,
            region: None,
        };
        s.submit_with_scope(&id, "调整这个卡片", true, Some(&scope))?;
        assert_eq!(s.messages(&id)?[0].scope, Some(scope));
        Ok(())
    }

    #[test]
    fn upgrade_moves_only_remaining_files_from_the_last_user_message_once() -> Result<()> {
        let mut s = workspace()?;
        s.db.execute_batch("DROP TABLE sent_attachments; PRAGMA user_version=2;")?;
        let id = s.create(None)?;
        let removed = draft(&s, &id, "removed.png")?;
        s.detach(&id, &removed.digest)?;
        let sent = draft(&s, &id, "sent.png")?;
        s.append_message(&id, "user", "old", &[sent, removed])?;
        s.message(&id, "assistant", "reply")?;
        let pending = draft(&s, &id, "next.png")?;
        s.capture(&id, &[pending])?;
        s.db.execute_batch(include_str!("schema.sql"))?;
        let files = s.attachments(&id)?;
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "next.png");
        let refs = s.submit(&id, "continue", false)?;
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].name, "sent.png");
        draft(&s, &id, "sent.png")?;
        s.db.execute_batch(include_str!("schema.sql"))?;
        assert_eq!(s.attachments(&id)?.len(), 2);
        Ok(())
    }

    #[test]
    fn deleting_a_conversation_cleans_its_rows_and_unshared_design() -> Result<()> {
        let mut s = workspace()?;
        let first = s.create(None)?;
        let design = s.list()?.first().unwrap().design.clone();
        let shared = s.create(Some(&design))?;
        s.message(&first, "user", "first")?;
        draft(&s, &first, "first.png")?;
        s.db.execute(
            "INSERT INTO edits(design,revision,body,task) VALUES(?,1,'{}','task')",
            params![design],
        )?;
        assert_eq!(s.delete(&first)?, design);
        assert!(s.messages(&first)?.is_empty());
        assert!(s.attachments(&first)?.is_empty());
        assert_eq!(s.list()?.len(), 1);
        assert_eq!(s.revision(&design)?, 0);
        assert_eq!(s.delete(&shared)?, design);
        assert!(s.list()?.is_empty());
        assert!(s.revision(&design).is_err());
        Ok(())
    }

    #[test]
    fn failed_send_rolls_back_history_context_and_draft_together() -> Result<()> {
        let mut s = workspace()?;
        let id = s.create(None)?;
        let other = s.create(None)?;
        draft(&s, &other, "other.png")?;
        draft(&s, &id, "first.png")?;
        s.submit(&id, "first", true)?;
        draft(&s, &id, "next.png")?;
        s.db.execute_batch(
            "CREATE TEMP TRIGGER block BEFORE DELETE ON attachments
            BEGIN SELECT RAISE(ABORT,'failed write'); END;",
        )?;
        assert!(s.submit(&id, "next", true).is_err());
        assert_eq!(s.messages(&id)?.len(), 1);
        assert_eq!(s.attachments(&id)?[0].name, "next.png");
        assert_eq!(Store::files(&s.db, &id, true)?[0].name, "first.png");
        s.db.execute_batch("DROP TRIGGER block;")?;
        s.submit(&id, "next", true)?;
        assert!(s.attachments(&id)?.is_empty());
        assert_eq!(s.attachments(&other)?[0].name, "other.png");
        let refs = s.submit(&id, "follow up", true)?;
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].name, "next.png");
        assert!(s.messages(&id)?[2].references.is_empty());
        Ok(())
    }
}
