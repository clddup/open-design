use super::*;

const VERSION: u32 = 1;

pub(super) fn save(tx: &Connection, design: &str, doc: &Document) -> Result<()> {
    let body = serde_json::to_vec(doc.nodes())?;
    tx.execute(
        "INSERT INTO snapshots(design,revision,version,body,digest) VALUES(?,?,?,?,?)",
        params![
            design,
            i64::try_from(doc.revision())?,
            VERSION,
            body,
            digest(&body)
        ],
    )?;
    Ok(())
}

impl Store {
    pub(super) fn checkpoint(&self, design: &str, target: u64) -> Result<Document> {
        let mut query = self.db.prepare(
            "SELECT revision,version,body,digest FROM snapshots
             WHERE design=? AND revision<=? ORDER BY revision DESC LIMIT 1",
        )?;
        let mut rows = query.query(params![design, i64::try_from(target)?])?;
        let Some(row) = rows.next()? else {
            return Ok(Document::default());
        };
        let revision = u64::try_from(row.get::<_, i64>(0)?)?;
        ensure!(row.get::<_, u32>(1)? == VERSION, "不支持的作品快照版本");
        let body = row.get::<_, Vec<u8>>(2)?;
        ensure!(
            digest(&body) == row.get::<_, String>(3)?,
            "作品快照损坏：版本 {revision}"
        );
        Document::restore(revision, serde_json::from_slice(&body)?)
    }

    /// Publish the imported work and its first conversation together, never over an existing work.
    pub fn import(&mut self, doc: &Document, title: &str) -> Result<String> {
        ensure!(doc.revision() == 1 && !doc.nodes().is_empty(), "无效作品");
        ensure!(!title.trim().is_empty() && title.len() <= 512, "无效作品名");
        let tx = self.db.transaction()?;
        let id = Uuid::new_v4().to_string();
        let design = Uuid::new_v4().to_string();
        tx.execute("INSERT INTO designs(id,revision) VALUES (?,1)", [&design])?;
        save(&tx, &design, doc)?;
        tx.execute(
            "INSERT INTO conversations(id,design,title,active_order)
             SELECT ?,?,?,coalesce(max(active_order),0)+1 FROM conversations",
            params![id, design, title],
        )?;
        tx.execute(
            "INSERT INTO messages(conversation,role,body,revision) VALUES(?,'edit','导入作品',1)",
            [&id],
        )?;
        tx.commit()?;
        Ok(id)
    }
}
