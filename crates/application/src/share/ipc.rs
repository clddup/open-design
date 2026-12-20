//! One local endpoint per workspace or explicit, short-lived board grant.
use super::*;

#[cfg(windows)]
use tokio::net::windows::named_pipe::{NamedPipeServer as Stream, ServerOptions};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream as Stream};

pub(super) struct Listener {
    pub path: PathBuf,
    #[cfg(windows)]
    pipe: Stream,
    #[cfg(unix)]
    socket: UnixListener,
    #[cfg(unix)]
    _lock: std::fs::File,
}

impl Listener {
    pub fn bind(root: &Path, grant: Option<&str>) -> Result<Self> {
        let root = root.canonicalize()?;
        let name = grant.map(str::to_owned).unwrap_or_else(|| {
            storage::digest(root.as_os_str().as_encoded_bytes())[..32].to_owned()
        });
        Self::open(&name)
    }
}

#[cfg(windows)]
impl Listener {
    fn open(name: &str) -> Result<Self> {
        let path = PathBuf::from(format!(r"\\.\pipe\OpenDesign-{name}"));
        let pipe = ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .create(&path)
            .context("无法创建本机 MCP 管道，请检查工作区是否已打开")?;
        Ok(Self { path, pipe })
    }

    pub async fn accept(&mut self) -> std::io::Result<Stream> {
        self.pipe.connect().await?;
        let next = ServerOptions::new()
            .reject_remote_clients(true)
            .create(&self.path)?;
        Ok(std::mem::replace(&mut self.pipe, next))
    }
}

#[cfg(unix)]
impl Listener {
    fn open(name: &str) -> Result<Self> {
        use std::fs::{self, File};
        use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt};
        // Keep the socket path below macOS's sun_path limit, including for long workspace names.
        let uid = fs::metadata(std::env::var_os("HOME").context("缺少用户目录")?)?.uid();
        let dir = PathBuf::from(format!("/tmp/opendesign-{uid}"));
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => (),
        }
        let meta = dir.symlink_metadata()?;
        ensure!(
            meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0,
            "MCP 目录权限无效"
        );
        let path = dir.join(format!("{name}.sock"));
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))?;
        lock.try_lock().context("此工作区的 MCP 已在运行")?;
        if path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_socket())
        {
            fs::remove_file(&path)?;
        }
        let socket = UnixListener::bind(&path)?;
        Ok(Self {
            path,
            socket,
            _lock: lock,
        })
    }

    pub async fn accept(&mut self) -> std::io::Result<Stream> {
        self.socket.accept().await.map(|(stream, _)| stream)
    }
}

#[cfg(unix)]
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
