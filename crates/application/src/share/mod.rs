//! One ephemeral local listener per explicit grant. No shared endpoint for editing or credentials.
use super::*;
use design_api::read::Query;
use serde_json::{Value, json};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::watch,
    task::JoinHandle,
};
mod query;

#[derive(Clone)]
pub struct Access {
    pub id: String,
    pub client: String,
    pub label: String,
    pub design: String,
    pub board: Option<String>,
    pub port: u16,
    pub follows_active: bool,
    capability: String,
    last: Arc<AtomicU64>,
}

impl Access {
    pub fn seconds_since_access(&self) -> Option<u64> {
        let stamp = self.last.load(Ordering::Relaxed);
        (stamp > 0).then(|| now().saturating_sub(stamp))
    }

    pub fn configuration(&self) -> Result<String> {
        let executable = std::env::current_exe()?
            .with_file_name(format!("od-mcp{}", std::env::consts::EXE_SUFFIX));
        let env = std::collections::BTreeMap::from([
            ("OD_MCP_PORT", self.port.to_string()),
            ("OD_MCP_CAPABILITY", self.capability.clone()),
            // Some MCP clients clear the environment, but Winsock needs SystemRoot.
            #[cfg(windows)]
            (
                "SystemRoot",
                std::env::var("SystemRoot").context("缺少 Windows 系统目录")?,
            ),
        ]);
        Ok(serde_json::to_string_pretty(
            &json!({"mcpServers":{"opendesign":{"command": executable, "env": env}}}),
        )?)
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

struct Scope {
    root: PathBuf,
    design: String,
    board: Option<String>,
    start: u64,
}

pub(super) struct Service {
    access: Access,
    worker: JoinHandle<()>,
    scope: watch::Sender<Arc<Scope>>,
}

impl Drop for Service {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

impl Host {
    pub(super) fn grants(&self) -> Vec<Access> {
        self.shares
            .iter()
            .filter(|s| !s.worker.is_finished())
            .map(|s| s.access.clone())
            .collect()
    }

    fn grant_label(&self, board: Option<&str>) -> Result<String> {
        let range = if let Some(id) = board {
            let node = self
                .editor()
                .doc
                .nodes()
                .get(id)
                .filter(|n| matches!(n.content, Content::Artboard))
                .context("请选择单个画板")?;
            format!("画板「{}」", node.name)
        } else {
            "整份作品".to_owned()
        };
        let title = self
            .store
            .list()?
            .into_iter()
            .find(|c| c.id == self.current.id)
            .context("会话已关闭")?
            .title;
        Ok(format!("{title} / {range}"))
    }

    pub(super) fn grant(
        &mut self,
        design: String,
        client: String,
        board: Option<String>,
    ) -> Result<()> {
        ensure!(
            self.preview.is_none() && design == self.current.design,
            "请在当前设计授权"
        );
        ensure!(
            !client.trim().is_empty() && client.len() <= 128,
            "请输入客户端名称"
        );
        ensure!(self.shares.len() < 16, "授权数量过多");
        let doc = &self.editor().doc;
        ensure!(!doc.nodes().is_empty(), "请先创建设计");
        let label = self.grant_label(board.as_deref())?;
        self.listen(design, client, board, label, false)
    }

    pub(super) fn set_mcp(&mut self, enabled: bool) -> Result<()> {
        let current = self.shares.iter().find(|s| s.access.follows_active);
        if let Some(current) = current {
            if enabled && !current.worker.is_finished() {
                return Ok(());
            }
            self.revoke(current.access.id.clone())?;
        }
        if enabled {
            self.listen(
                self.current.design.clone(),
                "MCP".into(),
                None,
                "当前作品".into(),
                true,
            )?;
        }
        Ok(())
    }

    pub(super) fn follow_design(&mut self, revision: u64) {
        for service in &mut self.shares {
            if service.access.follows_active && service.access.design != self.current.design {
                service.access.design.clone_from(&self.current.design);
                service.scope.send_replace(Arc::new(Scope {
                    root: self.store.root.clone(),
                    design: self.current.design.clone(),
                    board: None,
                    start: revision,
                }));
            }
        }
    }

    fn listen(
        &mut self,
        design: String,
        client: String,
        board: Option<String>,
        label: String,
        follows_active: bool,
    ) -> Result<()> {
        let (scope, receiver) = watch::channel(Arc::new(Scope {
            root: self.store.root.clone(),
            design: design.clone(),
            board: board.clone(),
            start: self.editor().doc.revision(),
        }));
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let access = Access {
            id: Uuid::new_v4().to_string(),
            client,
            label,
            design,
            board,
            follows_active,
            port: listener.local_addr()?.port(),
            capability: Uuid::new_v4().to_string(),
            last: Arc::new(AtomicU64::new(0)),
        };
        let _guard = self.jobs.runtime.enter();
        let listener = TcpListener::from_std(listener)?;
        let worker = tokio::spawn(serve(listener, receiver, access.clone()));
        self.shares.push(Service {
            access,
            worker,
            scope,
        });
        Ok(())
    }

    pub(super) fn revoke(&mut self, id: String) -> Result<()> {
        let i = self
            .shares
            .iter()
            .position(|s| s.access.id == id)
            .context("授权不存在")?;
        let service = self.shares.remove(i);
        service.worker.abort();
        self.jobs.runtime.block_on(async {
            while !service.worker.is_finished() {
                tokio::task::yield_now().await;
            }
        });
        Ok(())
    }
}

async fn serve(listener: TcpListener, mut scope: watch::Receiver<Arc<Scope>>, access: Access) {
    loop {
        let (stream, _) = match listener.accept().await {
            Ok(pair) => pair,
            Err(error) => {
                eprintln!("MCP transport: {error}");
                break;
            }
        };
        let active = scope.borrow_and_update().clone();
        let result = tokio::select! {
            biased;
            changed=scope.changed()=> {
                if changed.is_err(){ break; }
                continue;
            }
            result=tokio::time::timeout(Duration::from_secs(12),handle(stream,active,&access))=>result
        };
        match result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => eprintln!("MCP read failed: {error}"),
            Err(_) => eprintln!("MCP read timed out"),
        }
    }
}

async fn handle(
    mut stream: tokio::net::TcpStream,
    scope: Arc<Scope>,
    access: &Access,
) -> Result<()> {
    let mut request = Vec::new();
    let mut reader = BufReader::new(&mut stream).take(128 * 1024);
    tokio::time::timeout(
        Duration::from_secs(2),
        reader.read_until(b'\n', &mut request),
    )
    .await??;
    ensure!(request.last() == Some(&b'\n'), "incomplete request");
    let query: Query =
        serde_json::from_slice(&request).map_err(|_| anyhow::anyhow!("invalid read request"))?;
    ensure!(query.capability == access.capability, "unauthorized");
    access.last.store(now(), Ordering::Relaxed);
    let result = tokio::task::spawn_blocking(move || {
        let store =
            Store::reader(&scope.root).map_err(|_| anyhow::anyhow!("workspace unavailable"))?;
        scope.answer(&store, query.read)
    })
    .await?;
    let response = result.unwrap_or_else(
        |e| json!({"isError":true,"content":[{"type":"text","text":e.to_string()}]}),
    );
    let mut data = serde_json::to_vec(&response)?;
    ensure!(data.len() < 12 * 1024 * 1024, "read response too large");
    data.push(b'\n');
    stream.write_all(&data).await?;
    Ok(())
}
