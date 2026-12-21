//! The host serves only typed design reads over local IPC.
use super::*;
use design_api::read::Read;
use serde_json::{Value, json};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::watch,
    task::JoinHandle,
};
mod catalog;
mod instructions;
pub use instructions::design_prompt;
mod ipc;
mod query;
mod settings;
use ipc::Listener;

#[derive(Clone)]
pub struct Access {
    pub id: String,
    pub client: String,
    pub label: String,
    pub design: String,
    pub board: Option<String>,
    pub follows_active: bool,
    pub all_designs: bool,
    endpoint: PathBuf,
    last: Arc<AtomicU64>,
}

impl Access {
    pub fn seconds_since_access(&self) -> Option<u64> {
        let stamp = self.last.load(Ordering::Relaxed);
        (stamp > 0).then(|| now().saturating_sub(stamp))
    }

    fn executable() -> Result<PathBuf> {
        Ok(std::env::current_exe()?
            .with_file_name(format!("od-mcp{}", std::env::consts::EXE_SUFFIX)))
    }

    pub fn configuration(&self) -> Result<String> {
        let executable = Self::executable()?;
        let env = json!({"OD_MCP_ENDPOINT":self.endpoint});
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

#[derive(Clone)]
struct Scope {
    root: PathBuf,
    design: String,
    board: Option<String>,
    start: u64,
    application: bool,
    workspace: Option<Arc<HashMap<String, u64>>>,
    iconify: IconifySettings,
}

pub(super) struct Service {
    access: Access,
    worker: JoinHandle<()>,
    scope: watch::Sender<Arc<Scope>>,
}

impl Service {
    pub(super) fn set_iconify(&self, settings: IconifySettings) {
        self.scope.send_modify(|scope| {
            Arc::make_mut(scope).iconify = settings.clone();
        });
    }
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
        self.listen(design, client, board, label, None)
    }

    pub(super) fn follow_design(&mut self, revision: u64) {
        for service in &mut self.shares {
            if service.access.follows_active && service.access.design != self.current.design {
                service.access.design.clone_from(&self.current.design);
                service.scope.send_modify(|scope| {
                    let scope = Arc::make_mut(scope);
                    scope.design.clone_from(&self.current.design);
                    scope.start = revision;
                });
            }
        }
    }

    fn listen(
        &mut self,
        design: String,
        client: String,
        board: Option<String>,
        label: String,
        application: Option<bool>,
    ) -> Result<()> {
        let all_designs = application == Some(true);
        let (scope, receiver) = watch::channel(Arc::new(Scope {
            application: application.is_some(),
            workspace: self.workspace_scope(all_designs)?,
            root: self.store.root.clone(),
            design: design.clone(),
            board: board.clone(),
            start: self.editor().doc.revision(),
            iconify: self.jobs.iconify_settings(),
        }));
        let _guard = self.jobs.runtime.enter();
        let id = Uuid::new_v4().to_string();
        let listener = Listener::bind(&self.store.root, application.is_none().then_some(&id))?;
        let access = Access {
            id,
            client,
            label,
            design,
            board,
            follows_active: application.is_some(),
            all_designs,
            endpoint: listener.path.clone(),
            last: Arc::new(AtomicU64::new(0)),
        };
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
        if service.access.follows_active {
            self.clear_mcp_preference()?;
        }
        Ok(())
    }
}

async fn serve(mut listener: Listener, mut scope: watch::Receiver<Arc<Scope>>, access: Access) {
    loop {
        let stream = match listener.accept().await {
            Ok(pair) => pair,
            Err(error) => {
                eprintln!("MCP transport: {error}");
                break;
            }
        };
        let active = scope.borrow_and_update().clone();
        let workspace = active.workspace.clone();
        let result = tokio::select! {
            biased;
            changed=scope.wait_for(|next| match (&workspace,&next.workspace) {
                (Some(before),Some(after))=>!Arc::ptr_eq(before,after),
                _=>!Arc::ptr_eq(&active,next),
            })=> {
                if changed.is_err(){ break; }
                continue;
            }
            result=tokio::time::timeout(Duration::from_secs(12),handle(stream,active.clone(),&access))=>result
        };
        match result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => eprintln!("MCP read failed: {error}"),
            Err(_) => eprintln!("MCP read timed out"),
        }
    }
}

async fn handle(
    mut stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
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
    let read: Read =
        serde_json::from_slice(&request).map_err(|_| anyhow::anyhow!("invalid read request"))?;
    access.last.store(now(), Ordering::Relaxed);
    let result = tokio::task::spawn_blocking(move || {
        let store =
            Store::reader(&scope.root).map_err(|_| anyhow::anyhow!("workspace unavailable"))?;
        scope.answer(&store, read)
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
