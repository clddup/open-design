//! Minimal MCP stdio process. Only typed read requests can reach the host.
use anyhow::{Context, Result, ensure};
use design_api::read::{Read, descriptions};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read as _, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Deserialize)]
struct Rpc {
    jsonrpc: String,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[cfg(windows)]
fn connect(path: &Path) -> Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    ensure!(
        path.to_string_lossy().starts_with(r"\\.\pipe\OpenDesign-"),
        "无效的本机 MCP 管道"
    );
    let start = std::time::Instant::now();
    loop {
        match std::fs::File::options()
            .read(true)
            .write(true)
            .security_qos_flags(0)
            .open(path)
        {
            Err(e) if e.raw_os_error() == Some(231) && start.elapsed() < Duration::from_secs(2) => {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => return Ok(result?),
        }
    }
}

#[cfg(unix)]
fn connect(path: &Path) -> Result<std::os::unix::net::UnixStream> {
    let stream = std::os::unix::net::UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    Ok(stream)
}

struct Server {
    endpoint: PathBuf,
    initialized: bool,
}

impl Server {
    fn call(&self, mut params: Value) -> Result<Value> {
        if let Some(object) = params.as_object_mut() {
            object.remove("_meta");
            object.entry("arguments").or_insert(json!({}));
        }
        let read: Read = serde_json::from_value(params)?;
        let mut stream = connect(&self.endpoint)
            .context("无法连接本机 OpenDesign。请打开对应工作区并开启 MCP 服务后重试，不要根据名称猜测设计。")?;
        let mut request = serde_json::to_vec(&read)?;
        request.push(b'\n');
        stream.write_all(&request)?;
        let mut data = Vec::new();
        BufReader::new(stream)
            .take(12 * 1024 * 1024)
            .read_until(b'\n', &mut data)?;
        ensure!(data.last() == Some(&b'\n'), "incomplete host response");
        Ok(serde_json::from_slice(&data)?)
    }

    fn dispatch(&mut self, request: Rpc) -> Option<Value> {
        let id = request.id?;
        if request.jsonrpc != "2.0" || !(id.is_string() || id.is_i64()) {
            return Some(error(Value::Null, -32600, "Invalid request"));
        }
        let result = match request.method.as_str() {
            "initialize" => {
                self.initialized = true;
                let version = request.params["protocolVersion"]
                    .as_str()
                    .filter(|v| matches!(*v, "2025-11-25" | "2025-06-18" | "2025-03-26"))
                    .unwrap_or("2025-11-25");
                json!({"protocolVersion":version,"capabilities":{"tools":{}},
                    "serverInfo":{"name":"opendesign","version":env!("CARGO_PKG_VERSION")},
                    "instructions":format!("{}\n{}", design_api::read::HANDOFF, design_api::read::WEB_LAYOUT)})
            }
            "ping" => json!({}),
            _ if !self.initialized => return Some(error(id, -32002, "Initialize first")),
            "tools/list" => json!({"tools":descriptions()}),
            "tools/call" => self.call(request.params).unwrap_or_else(
                |e| json!({"isError":true,"content":[{"type":"text","text":e.to_string()}]}),
            ),
            _ => return Some(error(id, -32601, "Method not found")),
        };
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn main() -> Result<()> {
    let mut server = Server {
        endpoint: std::env::var_os("OD_MCP_ENDPOINT")
            .context("请用 OpenDesign 接入提示词重新配置此客户端")?
            .into(),
        initialized: false,
    };
    let mut stdin = std::io::stdin().lock();
    let mut stdout = std::io::stdout().lock();
    loop {
        let mut data = Vec::new();
        if stdin
            .by_ref()
            .take(128 * 1024)
            .read_until(b'\n', &mut data)?
            == 0
        {
            return Ok(());
        }
        ensure!(data.last() == Some(&b'\n'), "invalid or oversized message");
        let response = match serde_json::from_slice(&data) {
            Ok(request) => server.dispatch(request),
            Err(e) if e.is_data() => Some(error(Value::Null, -32600, "Invalid request")),
            Err(_) => Some(error(Value::Null, -32700, "Parse error")),
        };
        if let Some(value) = response {
            serde_json::to_writer(&mut stdout, &value)?;
            stdout.write_all(b"\n")?;
            stdout.flush()?;
        }
    }
}
