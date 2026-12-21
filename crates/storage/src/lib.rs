mod assets;
mod catalog;
pub use assets::{Attachment, MAX_ATTACHMENTS, digest};
pub use catalog::DesignEntry;
mod history;
mod snapshots;
pub use history::HistoryLinks;
// Synchronous local storage. Only the host worker opens this connection.
use anyhow::{Context, Result, ensure};
use design_core::{Document, Edit};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub struct Store {
    db: Connection,
    pub root: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastTurn {
    Unfinished,
    Stopped,
    Paused,
    Failed,
}

#[derive(Clone, Debug)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub design: String,
    pub pinned: bool,
    pub day: String,
    pub last_turn: Option<LastTurn>,
    pub view: Option<[f32; 3]>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct ReviewScope {
    pub domain: String,
    pub targets: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct MessageScope {
    pub ids: Vec<String>,
    pub restrict: bool,
    pub region: Option<[f32; 4]>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Message {
    pub role: String,
    pub body: String,
    pub revision: Option<u64>,
    #[serde(skip)]
    pub references: Vec<Attachment>,
    #[serde(skip)]
    pub review_scope: Option<ReviewScope>,
    #[serde(skip)]
    pub scope: Option<MessageScope>,
}

pub fn home() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("OD_WORKSPACE") {
        return Ok(path.into());
    }
    let (base, suffix) = if cfg!(windows) {
        ("LOCALAPPDATA", "OpenDesign")
    } else {
        ("HOME", "Library/Application Support/OpenDesign")
    };
    Ok(PathBuf::from(std::env::var_os(base).context("missing user data directory")?).join(suffix))
}

impl Store {
    pub fn open(root: &Path) -> Result<Self> {
        for dir in ["assets", "designs", "previews", "cache"] {
            std::fs::create_dir_all(root.join(dir))?;
        }
        let db = Connection::open(root.join("workspace.sqlite"))?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        ensure!(version <= 3, "This workspace requires a newer app.");
        db.execute_batch(include_str!("schema.sql"))?;
        Ok(Self {
            db,
            root: root.to_owned(),
        })
    }

    pub fn create(&mut self, existing: Option<&str>) -> Result<String> {
        let tx = self.db.transaction()?;
        let id = Uuid::new_v4().to_string();
        let design = match existing {
            Some(id) => id.to_owned(),
            None => {
                let key = Uuid::new_v4().to_string();
                tx.execute("INSERT INTO designs(id) VALUES (?)", [&key])?;
                key
            }
        };
        tx.execute(
            "INSERT INTO conversations(id,design,title) VALUES (?,?,'新会话')",
            params![id, design],
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn activate(&self, id: &str) -> Result<()> {
        ensure!(self.db.execute("UPDATE conversations SET active_order=(SELECT MAX(active_order)+1 FROM conversations) WHERE id=?",[id])?==1,"unknown conversation");
        Ok(())
    }

    pub fn delete(&mut self, id: &str) -> Result<String> {
        let tx = self.db.transaction()?;
        let design: String = tx
            .query_row("SELECT design FROM conversations WHERE id=?", [id], |row| {
                row.get(0)
            })
            .optional()?
            .context("会话不存在")?;
        for table in ["messages", "attachments", "sent_attachments"] {
            tx.execute(&format!("DELETE FROM {table} WHERE conversation=?"), [id])?;
        }
        ensure!(
            tx.execute("DELETE FROM conversations WHERE id=?", [id])? == 1,
            "会话不存在"
        );
        let shared: i64 = tx.query_row(
            "SELECT COUNT(*) FROM conversations WHERE design=?",
            [&design],
            |row| row.get(0),
        )?;
        if shared == 0 {
            tx.execute("DELETE FROM history_v1 WHERE design=?", [&design])?;
            tx.execute("DELETE FROM edits WHERE design=?", [&design])?;
            tx.execute("DELETE FROM snapshots WHERE design=?", [&design])?;
            tx.execute("DELETE FROM designs WHERE id=?", [&design])?;
        }
        tx.commit()?;
        Ok(design)
    }

    pub fn update(&self, c: &Conversation) -> Result<()> {
        ensure!(
            !c.title.trim().is_empty() && c.title.len() <= 512,
            "invalid title"
        );
        ensure!(
            self.db.execute(
                "UPDATE conversations SET title=?, pinned=? WHERE id=?",
                params![c.title, c.pinned, c.id]
            )? == 1,
            "unknown conversation"
        );
        Ok(())
    }

    pub fn save_view(&self, id: &str, view: [f32; 3]) -> Result<()> {
        ensure!(
            view.iter().all(|f| f.is_finite()) && (0.001..=32.).contains(&view[2]),
            "invalid viewport"
        );
        ensure!(
            self.db.execute(
                "UPDATE conversations SET x=?,y=?,zoom=? WHERE id=?",
                params![view[0], view[1], view[2], id]
            )? == 1,
            "unknown conversation"
        );
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<Conversation>> {
        let mut stmt = self.db.prepare_cached(
            "SELECT id,title,design,pinned,
            CASE date(updated,'localtime') WHEN date('now','localtime') THEN '今天'
            WHEN date('now','localtime','-1 day') THEN '昨天' ELSE date(updated,'localtime') END,
            x,y,zoom, (SELECT role FROM messages WHERE conversation=conversations.id
                AND role IN ('user','resume','status','stopped','paused','failed') ORDER BY rowid DESC LIMIT 1)
            FROM conversations ORDER BY active_order DESC,rowid DESC",
        )?;
        Ok(stmt
            .query_map([], |row| {
                let zoom: Option<f32> = row.get(7)?;
                Ok(Conversation {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    design: row.get(2)?,
                    pinned: row.get(3)?,
                    day: row.get(4)?,
                    last_turn: match row.get::<_, Option<String>>(8)?.as_deref() {
                        Some("user" | "resume") => Some(LastTurn::Unfinished),
                        Some("failed") => Some(LastTurn::Failed),
                        Some("paused") => Some(LastTurn::Paused),
                        Some("stopped") => Some(LastTurn::Stopped),
                        _ => None,
                    },
                    view: if let Some(scale) = zoom {
                        Some([row.get(5)?, row.get(6)?, scale])
                    } else {
                        None
                    },
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn messages(&self, id: &str) -> Result<Vec<Message>> {
        Ok(self.messages_after(id, 0)?.1)
    }

    /// Messages are append-only. A cursor is local to an open workspace and conversation.
    pub fn messages_after(&self, id: &str, mut cursor: i64) -> Result<(i64, Vec<Message>)> {
        let mut stmt = self.db.prepare_cached(
            "SELECT role,body,revision,rowid FROM messages
             WHERE conversation=? AND rowid>? ORDER BY rowid",
        )?;
        let mut messages = Vec::new();
        let mut rows = stmt.query(params![id, cursor])?;
        let mut references = Vec::new();
        let mut scope = None;
        while let Some(row) = rows.next()? {
            let mut role: String = row.get(0)?;
            let mut body: String = row.get(1)?;
            if role == "references" {
                references = serde_json::from_str(&body)?;
                continue;
            }
            if role == "scope_v1" {
                scope = Some(serde_json::from_str(&body)?);
                continue;
            }
            let mut review_scope = None;
            if role == "scoped_review_v1" {
                let (scope, text): (ReviewScope, String) = serde_json::from_str(&body)?;
                review_scope = Some(scope);
                body = text;
                role = "review".into();
            }
            cursor = row.get(3)?;
            messages.push(Message {
                role,
                body,
                revision: row.get::<_, Option<i64>>(2)?.map(|v| v as u64),
                references: std::mem::take(&mut references),
                review_scope,
                scope: scope.take(),
            });
        }
        Ok((cursor, messages))
    }

    pub fn message(&mut self, id: &str, role: &str, text: &str) -> Result<()> {
        if role == "user" {
            return self.submit(id, text, true).map(drop);
        }
        self.append_message(id, role, text, &[])
    }

    pub fn capture(&mut self, id: &str, images: &[Attachment]) -> Result<()> {
        let text = images
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join("、");
        self.append_message(id, "capture", &text, images)
    }

    fn append_message(
        &mut self,
        id: &str,
        role: &str,
        text: &str,
        refs: &[Attachment],
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        Self::insert_message(&tx, id, role, text, refs)?;
        tx.commit()?;
        Ok(())
    }

    fn insert_message(
        tx: &rusqlite::Transaction<'_>,
        id: &str,
        role: &str,
        text: &str,
        refs: &[Attachment],
    ) -> Result<()> {
        if !refs.is_empty() {
            tx.execute(
                "INSERT INTO messages(conversation,role,body) VALUES(?,'references',?)",
                params![id, serde_json::to_string(refs)?],
            )?;
        }
        tx.execute(
            "INSERT INTO messages(conversation,role,body) VALUES(?,?,?)",
            params![id, role, text],
        )?;
        let title = text
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(24)
            .collect::<String>();
        tx.execute(
            "UPDATE conversations SET updated=CURRENT_TIMESTAMP,
            title=CASE WHEN title='新会话' AND ?='user' AND ?!='' THEN ? ELSE title END WHERE id=?",
            params![role, title, title, id],
        )?;
        Ok(())
    }

    pub fn review(
        &self,
        id: &str,
        revision: u64,
        body: &str,
        scope: Option<ReviewScope>,
    ) -> Result<()> {
        let (role, content) = match scope {
            Some(scope) => ("scoped_review_v1", serde_json::to_string(&(scope, body))?),
            None => ("review", body.to_owned()),
        };
        let changed = self.db.execute(
            "INSERT INTO messages(conversation,role,body,revision)
             SELECT c.id,?,?,d.revision FROM conversations c
             JOIN designs d ON c.design=d.id WHERE c.id=? AND d.revision=?",
            params![role, content, id, i64::try_from(revision)?],
        )?;
        ensure!(changed == 1, "stale review: design revision changed");
        Ok(())
    }

    pub fn revision(&self, design: &str) -> Result<u64> {
        self.db
            .query_row("SELECT revision FROM designs WHERE id=?", [design], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
            .context("unknown design")?
            .try_into()
            .context("invalid revision")
    }

    /// An imported snapshot can exist without an edit at its initial revision.
    pub fn edit_at(&self, design: &str, revision: u64) -> Result<Option<Edit>> {
        let body = self
            .db
            .query_row(
                "SELECT body FROM edits WHERE design=? AND revision=?",
                params![design, i64::try_from(revision)?],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        body.as_deref()
            .map(serde_json::from_str)
            .transpose()
            .context("无法读取作品编辑记录")
    }

    pub fn load(&self, design: &str, revision: u64) -> Result<Document> {
        let mut doc = self.checkpoint(design, revision)?;
        let mut stmt = self.db.prepare(
            "SELECT revision,body FROM edits WHERE design=? AND revision>? AND revision<=? ORDER BY revision",
        )?;
        let mut rows = stmt.query(params![
            design,
            i64::try_from(doc.revision())?,
            i64::try_from(revision)?
        ])?;
        while let Some(row) = rows.next()? {
            let rev = u64::try_from(row.get::<_, i64>(0)?)?;
            ensure!(doc.revision() + 1 == rev, "missing edit before {rev}");
            let edit = serde_json::from_str::<Edit>(&row.get::<_, String>(1)?)?;
            doc.apply(doc.revision(), &edit)?;
        }
        ensure!(revision == doc.revision(), "revision unavailable");
        Ok(doc)
    }

    pub fn append(
        &mut self,
        conversation: &Conversation,
        candidate: &Document,
        edit: &Edit,
        label: &str,
        group: &str,
        links: HistoryLinks,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        let design = &conversation.design;
        let new = i64::try_from(candidate.revision())?;
        ensure!(new > 0, "invalid revision");
        let base = new - 1;
        ensure!(
            tx.execute(
                "UPDATE designs SET revision=? WHERE id=? AND revision=?",
                params![new, design, base]
            )? == 1,
            "conflict: reopen current design"
        );
        tx.execute(
            "INSERT INTO edits(design,revision,body,task) VALUES(?,?,?,?)",
            params![design, new, serde_json::to_string(edit)?, group],
        )?;
        tx.execute(
            "INSERT INTO history_v1(design,revision,undo_revision,redo_revision) VALUES(?,?,?,?)",
            params![
                design,
                new,
                links.undo.map(i64::try_from).transpose()?,
                links.redo.map(i64::try_from).transpose()?
            ],
        )?;
        tx.execute(
            "INSERT INTO messages(conversation,role,body,revision) VALUES(?,'edit',?,?)",
            params![conversation.id, label, new],
        )?;
        tx.execute(
            "UPDATE conversations SET updated=CURRENT_TIMESTAMP WHERE id=?",
            [&conversation.id],
        )?;
        if new % 64 == 0 {
            snapshots::save(&tx, design, candidate)?;
        }
        tx.commit()?;
        Ok(())
    }
}

impl Store {
    /// The read service cannot write even if a query accidentally uses a mutating statement.
    pub fn reader(root: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(
            root.join("workspace.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        Ok(Self {
            db,
            root: root.to_owned(),
        })
    }
}
