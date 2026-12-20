use super::*;

pub struct DesignEntry {
    pub design: String,
    pub conversation: String,
    pub title: String,
    pub revision: u64,
}

impl Store {
    // Public design selectors only: no messages, references or model settings.
    pub fn design_catalog(&self, only: Option<&str>) -> Result<Vec<DesignEntry>> {
        let mut stmt = self.db.prepare_cached(
            "SELECT d.id,c.id,c.title,d.revision
            FROM conversations c JOIN designs d ON c.design=d.id
            WHERE (?1 IS NULL OR d.id=?1) ORDER BY c.active_order DESC,c.rowid DESC",
        )?;
        let rows = stmt.query_map([only], |row| {
            Ok(DesignEntry {
                design: row.get(0)?,
                conversation: row.get(1)?,
                title: row.get(2)?,
                revision: {
                    let n: i64 = row.get(3)?;
                    n.try_into()
                        .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(3, n))?
                },
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
