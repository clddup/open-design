use super::*;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryLinks {
    pub undo: Option<u64>,
    pub redo: Option<u64>,
}

impl Store {
    /// A snapshot import or a revision from a pre-history client starts a new undo chain.
    pub fn history_links(&self, design: &str, revision: u64) -> Result<HistoryLinks> {
        let (undo, redo) = self
            .db
            .query_row(
                "SELECT undo_revision,redo_revision FROM history_v1 WHERE design=? AND revision=?",
                params![design, i64::try_from(revision)?],
                |row| Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<i64>>(1)?)),
            )
            .optional()?
            .unwrap_or_default();
        let links = HistoryLinks {
            undo: undo.map(u64::try_from).transpose()?,
            redo: redo.map(u64::try_from).transpose()?,
        };
        ensure!(
            links
                .undo
                .into_iter()
                .chain(links.redo)
                .all(|r| r < revision),
            "作品历史指向无效版本"
        );
        Ok(links)
    }
}

#[test]
fn links_are_atomic_with_edits_and_old_revisions_start_without_links() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("schema.sql"))?;
    let mut store = Store {
        db,
        root: PathBuf::new(),
    };
    store.create(None)?;
    let session = store.list()?.remove(0);
    let design = &session.design;
    let mut doc = Document::default();
    let edit = serde_json::from_value(serde_json::json!({"put":[{
        "id":"a","name":"A","x":0,"y":0,"width":40,"height":40,"z":0,
        "fill":"#123456","content":{"kind":"artboard"}
    }]}))?;
    doc.apply(0, &edit)?;
    let links = HistoryLinks {
        undo: Some(0),
        redo: None,
    };
    store.db.execute_batch(
        "CREATE TEMP TRIGGER fail_save BEFORE INSERT ON history_v1
         BEGIN SELECT RAISE(ABORT,'failed history write'); END;",
    )?;
    assert!(
        store
            .append(&session, &doc, &edit, "画板", "a", links)
            .is_err()
    );
    assert_eq!(store.revision(design)?, 0);
    assert!(store.edit_at(design, 1)?.is_none());
    assert_eq!(store.history_links(design, 1)?, HistoryLinks::default());
    store.db.execute_batch("DROP TRIGGER fail_save")?;
    store.append(&session, &doc, &edit, "画板", "a", links)?;
    assert_eq!(store.history_links(design, 1)?, links);
    store.db.execute_batch("DROP TABLE history_v1")?;
    store.db.execute_batch(include_str!("schema.sql"))?;
    assert_eq!(store.history_links(design, 1)?, HistoryLinks::default());
    assert_eq!(store.load(design, 1)?.nodes(), doc.nodes());
    Ok(())
}
