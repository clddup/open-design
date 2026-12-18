//! Minimal MCP stdio process. Only typed read requests can reach the host.
use anyhow::{Context, Result, ensure};
use design_api::read::{Query, Read, descriptions};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read as _, Write},
    net::{SocketAddr, TcpStream},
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

struct Server {
    port: u16,
    capability: String,
    initialized: bool,
}

impl Server {
    fn call(&self, mut params: Value) -> Result<Value> {
        if let Some(object) = params.as_object_mut() {
            object.remove("_meta");
            object.entry("arguments").or_insert(json!({}));
        }
        let read: Read = serde_json::from_value(params)?;
        let query = Query {
            read,
            capability: self.capability.clone(),
        };
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
            .context("OpenDesign 未运行或授权已失效")?;
        stream.set_read_timeout(Some(Duration::from_secs(15)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        serde_json::to_writer(&mut stream, &query)?;
        stream.write_all(b"\n")?;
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
                    "serverInfo":{"name":"opendesign","version":env!("CARGO_PKG_VERSION")}})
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
        port: std::env::var("OD_MCP_PORT")?.parse()?,
        capability: std::env::var("OD_MCP_CAPABILITY")?,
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
