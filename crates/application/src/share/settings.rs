use super::*;
use std::io::{ErrorKind, Read, Write};

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Preference {
    version: u8,
    all_designs: bool,
}

impl Host {
    fn mcp_preference(&self) -> PathBuf {
        self.store.root.join("mcp.json")
    }

    fn save_mcp_preference(&self, all_designs: bool) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.store.root)?;
        file.write_all(&serde_json::to_vec(&Preference {
            version: 1,
            all_designs,
        })?)?;
        file.as_file().sync_all()?;
        file.persist(self.mcp_preference())
            .context("无法保存 MCP 设置")?;
        Ok(())
    }

    pub(super) fn clear_mcp_preference(&self) -> Result<()> {
        match std::fs::remove_file(self.mcp_preference()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).context("服务已停止，但未能清除自动启动设置"),
        }
    }

    pub(in crate::share) fn workspace_scope(
        &self,
        all: bool,
    ) -> Result<Option<Arc<HashMap<String, u64>>>> {
        if !all {
            return Ok(None);
        }
        let revisions = self
            .store
            .design_catalog(None)?
            .into_iter()
            .map(|entry| (entry.design, entry.revision))
            .collect();
        Ok(Some(Arc::new(revisions)))
    }

    fn start_mcp(&mut self, all: bool) -> Result<()> {
        let label = if all { "全部作品" } else { "当前作品" };
        self.listen(
            self.current.design.clone(),
            "MCP".into(),
            None,
            label.into(),
            Some(all),
        )?;
        self.mcp_error = None;
        Ok(())
    }

    pub(crate) fn restore_mcp(&mut self) -> Result<()> {
        let file = match std::fs::File::open(self.mcp_preference()) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            other => other?,
        };
        let meta = file.metadata()?;
        ensure!(meta.is_file() && meta.len() <= 1024, "MCP 设置无效");
        let saved: Preference = serde_json::from_reader(file.take(1024)).context("MCP 设置无效")?;
        ensure!(saved.version == 1, "不支持的 MCP 设置版本");
        self.start_mcp(saved.all_designs)
    }

    pub(crate) fn set_mcp(&mut self, enabled: bool) -> Result<()> {
        if let Some(current) = self.shares.iter().find(|s| s.access.follows_active) {
            if enabled && !current.worker.is_finished() {
                return Ok(());
            }
            self.revoke(current.access.id.clone())?;
        }
        if enabled {
            self.start_mcp(false)?;
            if let Err(error) = self.save_mcp_preference(false) {
                self.shares.retain(|s| !s.access.follows_active);
                return Err(error);
            }
        }
        Ok(())
    }

    pub(crate) fn set_mcp_scope(&mut self, all: bool) -> Result<()> {
        let i = self
            .shares
            .iter()
            .position(|s| s.access.follows_active && !s.worker.is_finished())
            .context("请先开启 MCP 服务")?;
        if self.shares[i].access.all_designs == all {
            return Ok(());
        }
        let workspace = self.workspace_scope(all)?;
        let revision = self.editor().doc.revision();
        self.save_mcp_preference(all)?;
        let service = &mut self.shares[i];
        service.access.all_designs = all;
        service.access.label = if all { "全部作品" } else { "当前作品" }.into();
        service.scope.send_modify(|scope| {
            let scope = Arc::make_mut(scope);
            scope.start = revision;
            scope.workspace = workspace;
        });
        Ok(())
    }
}
