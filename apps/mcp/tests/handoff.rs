use application::{Action, Command, Host, Selection};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command as Process, Stdio};
use uuid::Uuid;

struct Client(Child);

impl Client {
    fn new(config: &str) -> Self {
        let settings: Value = serde_json::from_str(config).unwrap();
        let env = &settings["mcpServers"]["opendesign"]["env"];
        let process = Process::new(env!("CARGO_BIN_EXE_od-mcp"))
            .env_clear()
            .envs(
                env.as_object()
                    .unwrap()
                    .iter()
                    .map(|(k, v)| (k, v.as_str().unwrap())),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut client = Self(process);
        assert!(client.rpc("initialize",json!({"protocolVersion":"2025-11-25"}))["capabilities"]["tools"].is_object());
        let tools = client.rpc("tools/list", json!({}));
        let list = tools["tools"].as_array().unwrap();
        assert_eq!(list.len(), 8);
        assert!(
            list.iter()
                .all(|t| t["annotations"]["readOnlyHint"] == true)
        );
        client
    }
    fn rpc(&mut self, method: &str, params: Value) -> Value {
        let stdin = self.0.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
        )
        .unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        BufReader::new(self.0.stdout.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        let mut response: Value = serde_json::from_str(&line).unwrap();
        assert!(response.get("error").is_none(), "{response}");
        response["result"].take()
    }
    fn call(&mut self, name: &str, args: Value) -> Value {
        self.rpc("tools/call", json!({"name":name,"arguments":args}))
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.0.stdin.take();
        assert!(self.0.wait().unwrap().success());
    }
}

fn change(host: &mut Host, ids: Vec<String>, action: Action) {
    let s = host.snapshot().unwrap();
    host.handle(Command::Change(
        Selection {
            base: s.revision,
            design: s.current.design,
            ids,
        },
        action,
    ))
    .unwrap()
}

#[test]
fn scoped_continuous_handoff_over_stdio() {
    let dir = std::env::temp_dir().join(format!("od-read-{}", Uuid::new_v4()));
    let mut host = Host::open(&dir).unwrap();
    change(&mut host, vec![], Action::Artboard);
    change(&mut host, vec![], Action::Artboard);
    let snapshot = host.snapshot().unwrap();
    let id = snapshot.current.design;
    let first = snapshot.scene.hit((40., 40.)).unwrap().to_string();
    let second = snapshot.scene.hit((1100., 40.)).unwrap().to_string();
    change(
        &mut host,
        vec![second.clone()],
        Action::AddText("unshared".into()),
    );
    host.handle(Command::Grant {
        design: id.clone(),
        client: "local".into(),
        board: Some(first.clone()),
    })
    .unwrap();
    let access = host.snapshot().unwrap().grants.remove(0);
    let mut client = Client::new(&access.configuration().unwrap());
    let args = verify_scope(&mut client, &id);
    change(
        &mut host,
        vec![first],
        Action::AddText("new version".into()),
    );
    verify_updates(&mut client, &id, &args);
    verify_denials(&mut client, &id, &second);
    assert!(access.seconds_since_access().is_some());
    host.handle(Command::Revoke(access.id)).unwrap();
    assert_eq!(client.call("get_design", args)["isError"], true);
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}

fn verify_scope(client: &mut Client, id: &str) -> Value {
    let list = client.call("list_designs", json!({}));
    assert_eq!(list["structuredContent"]["designs"][0]["design_id"], id);
    let args = json!({"design_id":id,"revision":3});
    let data = client.call("get_nodes", args.clone());
    assert_eq!(
        data["structuredContent"]["data"]["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(!data.to_string().contains("unshared"));
    assert_eq!(
        client.call("get_preview", args.clone())["content"][0]["type"],
        "image"
    );
    args
}
fn verify_updates(client: &mut Client, id: &str, args: &Value) {
    assert!(
        !client
            .call("get_nodes", args.clone())
            .to_string()
            .contains("new version")
    );
    assert_eq!(
        client.call("get_design", json!({"design_id":id}))["structuredContent"]["revision"],
        4
    );
    assert!(
        client
            .call("get_nodes", json!({"design_id":id,"revision":4}))
            .to_string()
            .contains("new version")
    );
    let diff = client.call(
        "get_changes",
        json!({"design_id":id,"since":3,"revision":4}),
    );
    assert_eq!(
        diff["structuredContent"]["data"]["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
fn verify_denials(client: &mut Client, id: &str, second: &str) {
    for (tool, input) in [
        (
            "get_preview",
            json!({"design_id":id,"revision":4,"artboard":second}),
        ),
        (
            "get_nodes",
            json!({"design_id":id,"revision":3,"ids":[second]}),
        ),
        ("get_design", json!({"design_id":id,"revision":2})),
        ("get_nodes", json!({"design_id":"other","revision":4})),
        (
            "get_nodes",
            json!({"design_id":id,"revision":3,"filePath":"untrusted"}),
        ),
        ("apply", json!({})),
    ] {
        assert_eq!(client.call(tool, input)["isError"], true);
    }
}
