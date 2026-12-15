//! Wire-level client tests use a fresh key and a mock application behind a
//! real named pipe. No access to a user's configuration, files or desktop.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

const WAIT: Duration = Duration::from_secs(10);

#[test]
#[ignore = "Requires Node.js and SIRIUS_MCP_SDK_DIR pointing to a local @modelcontextprotocol/sdk package"]
fn official_typescript_sdk_stdio_and_http() {
    let sdk = std::env::var_os("SIRIUS_MCP_SDK_DIR")
        .map(std::path::PathBuf::from)
        .and_then(|p| p.canonicalize().ok())
        .filter(|p| p.join("dist/esm/client/index.js").is_file());
    let Some(sdk) = sdk else {
        let _ = writeln!(
            std::io::stderr(),
            "SKIPPED official_typescript_sdk_stdio_and_http: set SIRIUS_MCP_SDK_DIR to an installed @modelcontextprotocol/sdk package"
        );
        return;
    };
    if Command::new("node").arg("--version").output().is_err() {
        let _ = writeln!(
            std::io::stderr(),
            "SKIPPED official_typescript_sdk_stdio_and_http: Node.js unavailable"
        );
        return;
    }
    let (token, _server, calls) = server();
    let mut process = spawn(&token, &["--http", "0"]);
    let endpoint = reader(process.0.stderr.take().unwrap())
        .recv_timeout(WAIT)
        .unwrap();
    let url = endpoint.strip_prefix("sirius-mcp ").unwrap();
    let result = Command::new("node")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/sdk.mjs"))
        .env("SIRIUS_MCP_SDK_DIR", sdk)
        .env("SIRIUS_MCP_EXE", env!("CARGO_BIN_EXE_sirius-mcp"))
        .env("SIRIUS_TOKEN", token)
        .env("SIRIUS_MCP_URL", url)
        .status()
        .unwrap();
    assert!(result.success());
    // Four baseline requests and five icon previews on each transport.
    assert_eq!(calls.try_iter().count(), 18);
}
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn spawn(token: &str, args: &[&str]) -> Process {
    Process(
        Command::new(env!("CARGO_BIN_EXE_sirius-mcp"))
            .args(args)
            .env("SIRIUS_TOKEN", token)
            .stdout(Stdio::piped())
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    )
}
fn reader(pipe: impl Read + Send + 'static) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(pipe).lines() {
            if tx.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    rx
}
fn server() -> (String, sirius_ipc::Server, mpsc::Receiver<Value>) {
    let token = sirius_ipc::generate_token().unwrap();
    let (tx, rx) = mpsc::channel();
    let server = sirius_ipc::serve(&token, move |v| {
        tx.send(v.clone()).unwrap();
        if v["tool"] == "run_action" {
            json!({"ok":false,"error":"权限不足"})
        } else {
            json!({"ok":true,"revision":21,"data":v})
        }
    })
    .unwrap();
    (token, server, rx)
}

fn rpc(id: i32, method: &str, params: Value) -> Value {
    json!({"id":id,"jsonrpc":"2.0","method":method,"params":params})
}
fn meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion":"2026-07-28",
        "io.modelcontextprotocol/clientInfo":{"name":"sirius-test","version":"1.0"},
        "io.modelcontextprotocol/clientCapabilities":{}
    })
}

fn requests(mut process: Process) -> impl FnMut(Value) -> Value {
    let replies = reader(process.0.stdout.take().unwrap());
    move |v: Value| {
        writeln!(process.0.stdin.as_mut().unwrap(), "{v}").unwrap();
        if v.get("id").is_none() {
            return Value::Null;
        }
        let reply: Value = serde_json::from_str(&replies.recv_timeout(WAIT).unwrap()).unwrap();
        assert_eq!(reply["id"], v["id"]);
        assert_eq!(reply["jsonrpc"], "2.0");
        reply
    }
}

fn isolated_bridge() -> (tempfile::TempDir, Command) {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("sirius-mcp.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_sirius-mcp"), &exe).unwrap();
    let mut command = Command::new(exe);
    command
        .env_remove("SIRIUS_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    (dir, command)
}

#[test]
fn stdio_follows_local_access_without_restart() {
    let (dir, mut command) = isolated_bridge();
    let mut request = requests(Process(command.spawn().unwrap()));
    let init = request(rpc(
        1,
        "initialize",
        json!({"protocolVersion":"2025-11-25"}),
    ));
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    request(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    let tools = request(rpc(2, "tools/list", json!({})));
    assert!(tools["result"]["tools"].is_array());
    let call = |id| rpc(id, "tools/call", json!({"name":"list_workspaces"}));
    let read = |id| rpc(id, "resources/read", json!({"uri":"sirius://panels"}));
    assert_eq!(request(call(3))["result"]["isError"], true);

    let enable = |revision: u64| {
        let token = sirius_ipc::generate_token().unwrap();
        sirius_ipc::serve_local(
            &token,
            dir.path(),
            move |v| json!({"ok":true,"revision":revision,"data":v}),
        )
        .unwrap()
    };
    let first = enable(7);
    assert_eq!(
        request(call(4))["result"]["structuredContent"]["revision"],
        7
    );
    drop(first);
    assert_eq!(request(read(5))["error"]["code"], -32002);
    assert_eq!(request(call(6))["result"]["isError"], true);
    let _second = enable(8);
    let resource = request(read(7));
    let data: Value =
        serde_json::from_str(resource["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(data["revision"], 8);
    assert_eq!(data["data"]["tool"], "read_resource");
    assert_eq!(
        request(call(8))["result"]["structuredContent"]["revision"],
        8
    );
}

#[test]
fn http_requires_explicit_token_and_stdio_respects_overrides() {
    let (dir, mut command) = isolated_bridge();
    let local = sirius_ipc::generate_token().unwrap();
    let _local =
        sirius_ipc::serve_local(&local, dir.path(), |_| json!({"ok":true,"revision":1})).unwrap();
    // A regression that starts HTTP must fail the test without leaving a listener.
    let mut http = Process(
        Command::new(command.get_program())
            .args(["--http", "0"])
            .env_remove("SIRIUS_TOKEN")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let error = reader(http.0.stderr.take().unwrap())
        .recv_timeout(WAIT)
        .unwrap();
    assert!(error.contains("SIRIUS_TOKEN"));
    assert!(!error.contains(&local));

    command.arg("--stdio");
    let call = rpc(1, "tools/call", json!({"name":"list_workspaces"}));
    for bad in [
        "malformed".to_owned(),
        sirius_ipc::generate_token().unwrap(),
    ] {
        let mut request = requests(Process(command.env("SIRIUS_TOKEN", &bad).spawn().unwrap()));
        let reply = request(call.clone());
        assert_eq!(reply["result"]["isError"], true);
        assert!(!reply.to_string().contains(&bad));
    }
    let (token, _explicit, _calls) = server();
    let mut request = requests(Process(command.env("SIRIUS_TOKEN", token).spawn().unwrap()));
    assert_eq!(request(call)["result"]["structuredContent"]["revision"], 21);
}

#[test]
fn stdio_icon_tools_validate_before_dispatch() {
    let (token, _server, calls) = server();
    let mut request = requests(spawn(&token, &["--stdio"]));
    let tools = request(rpc(1, "tools/list", json!({})));
    let tools = tools["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 25);
    for (name, read_only) in [
        ("list_desktop_items", true),
        ("search_desktop_items", true),
        ("move_desktop_items", false),
        ("reorder_desktop_items", false),
        ("pin_desktop_items", false),
        ("unpin_desktop_items", false),
        ("reset_desktop_items", false),
    ] {
        let tool = tools.iter().find(|v| v["name"] == name).unwrap();
        assert_eq!(tool["annotations"]["readOnlyHint"], read_only);
    }
    let mut call = |id, name: &str, args: &Value| {
        request(rpc(id, "tools/call", json!({"name":name,"arguments":args})))
    };
    let list = json!({"pinned":false,"assigned":true,"limit":1});
    let unpin = json!({"workspace_id":3,"preview":false,"expected_revision":21,"operation_id":"unpin-1",
        "items":[{"name":"项目.url","item_id":"34".repeat(32),"source_panel_title":"资料"}]});
    let preview = json!({"workspace_id":3,"preview":true,"items":unpin["items"]});
    let mut reorder = preview.clone();
    reorder["items"][0]["position"] = json!(1);
    let mut same_panel = reorder.clone();
    same_panel["items"][0]["target_panel_title"] = json!("资料");
    for (id, name, args) in [
        (2, "list_desktop_items", &list),
        (3, "unpin_desktop_items", &unpin),
        (4, "reorder_desktop_items", &reorder),
        (5, "move_desktop_items", &same_panel),
        (6, "pin_desktop_items", &preview),
        (7, "reset_desktop_items", &preview),
    ] {
        let result = call(id, name, args);
        assert_eq!(result["result"]["isError"], false);
        assert_eq!(
            calls.recv_timeout(WAIT).unwrap(),
            json!({"tool":name,"arguments":args})
        );
    }
    for (id, name, args) in [
        (8, "unpin_desktop_items", &same_panel),
        (9, "move_desktop_items", &unpin),
        (10, "reorder_desktop_items", &preview),
        (11, "reorder_desktop_items", &same_panel),
        (12, "reset_desktop_items", &reorder),
    ] {
        assert_eq!(call(id, name, args)["result"]["isError"], true);
    }
    assert!(calls.try_recv().is_err());
}

#[test]
fn stdio_client_discovers_invokes_and_reads() {
    let (token, _server, calls) = server();
    let mut request = requests(spawn(&token, &[]));
    let init = request(rpc(
        1,
        "initialize",
        json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}),
    ));
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    assert!(init["result"].get("cacheScope").is_none());
    request(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    let tools = request(rpc(2, "tools/list", json!({})));
    let tools = tools["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|v| v["name"] == "upsert_widget_content"));
    assert!(tools.iter().any(|v| v["name"] == "delete_layout_snapshot"));
    assert!(!tools.iter().any(|v| v["name"] == "run_shell"));
    let resources = request(rpc(3, "resources/list", json!({})));
    assert_eq!(
        resources["result"]["resources"].as_array().unwrap().len(),
        4
    );
    let templates = request(rpc(4, "resources/templates/list", json!({})));
    assert_eq!(
        templates["result"]["resourceTemplates"][0]["uriTemplate"],
        "sirius://panels/{id}"
    );
    let read = request(rpc(
        5,
        "resources/read",
        json!({"uri":"sirius://panels/18"}),
    ));
    let data: Value =
        serde_json::from_str(read["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(data["revision"], 21);
    assert_eq!(
        calls.recv_timeout(WAIT).unwrap(),
        json!({"tool":"read_resource","arguments":{"uri":"sirius://panels/18"}})
    );
    let args = json!({"title":"卡片","components":[{"type":"Header","text":"步骤"}],"operation_id":"task-1","expected_revision":21});
    let ok = request(rpc(
        6,
        "tools/call",
        json!({"name":"upsert_widget_content","arguments":args}),
    ));
    assert_eq!(ok["result"]["isError"], false);
    assert_eq!(calls.recv_timeout(WAIT).unwrap()["arguments"], args);
    let denied = request(rpc(
        7,
        "tools/call",
        json!({"name":"run_action","arguments":{"action_id":"test","operation_id":"task-2","expected_revision":21}}),
    ));
    assert_eq!(denied["result"]["isError"], true);
    assert_eq!(calls.recv_timeout(WAIT).unwrap()["tool"], "run_action");
    let bad = request(rpc(
        8,
        "tools/call",
        json!({"name":"create_panel","arguments":{"title":"无授权"}}),
    ));
    assert_eq!(bad["result"]["isError"], true);
    request(json!({"jsonrpc":"2.0","method":"tools/call","params":{"name":"list_actions"}}));
    assert_eq!(
        request(rpc(9, "resources/read", json!({"uri":"file:///test"})))["error"]["code"],
        -32002
    );
    let modern = request(rpc(10, "server/discover", json!({"_meta":meta()})));
    assert_eq!(modern["result"]["resultType"], "complete");
    for reply in [
        modern.clone(),
        request(rpc(11, "tools/list", json!({"_meta":meta()}))),
        request(rpc(12, "resources/list", json!({"_meta":meta()}))),
        request(rpc(13, "resources/templates/list", json!({"_meta":meta()}))),
        request(rpc(
            14,
            "resources/read",
            json!({"_meta":meta(),"uri":"sirius://panels"}),
        )),
    ] {
        let result = &reply["result"];
        assert_eq!(result["resultType"], "complete");
        assert_eq!(result["cacheScope"], "private");
        assert_eq!(result["ttlMs"], 0);
    }
    assert_eq!(calls.recv_timeout(WAIT).unwrap()["tool"], "read_resource");
    assert!(
        request(rpc(15, "ping", json!({"_meta":meta()})))["result"]
            .get("ttlMs")
            .is_none()
    );
    assert_eq!(
        modern["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "sirius-mcp"
    );
    let delete = "delete_layout_snapshot";
    let missing_workspace =
        json!({"name":" 研发 ","expected_revision":21,"operation_id":"delete-1"});
    let invalid = request(rpc(
        16,
        "tools/call",
        json!({"name":delete,"arguments":missing_workspace}),
    ));
    assert_eq!(invalid["result"]["isError"], true);
    assert!(calls.try_recv().is_err());
    let mut args = missing_workspace;
    args["workspace_id"] = 1.into();
    let valid = request(rpc(
        17,
        "tools/call",
        json!({"name":delete,"arguments":args}),
    ));
    assert_eq!(valid["result"]["isError"], false);
    assert_eq!(
        calls.recv_timeout(WAIT).unwrap(),
        json!({"tool":delete,"arguments":args})
    );
    assert!(calls.try_recv().is_err());
}
#[test]
fn malformed_lines_resynchronize_without_dispatch() {
    let (token, _server, calls) = server();
    let mut process = spawn(&token, &["--stdio"]);
    let replies = reader(process.0.stdout.take().unwrap());
    let mut writer = process.0.stdin.take().unwrap();
    writeln!(writer, "bad").unwrap();
    writeln!(
        writer,
        "{}{}",
        " ".repeat(sirius_ipc::MAX_FRAME + 30),
        rpc(1, "tools/call", json!({"name":"list_actions"}))
    )
    .unwrap();
    writeln!(writer, "{}", rpc(2, "ping", json!({}))).unwrap();
    let receive = || serde_json::from_str::<Value>(&replies.recv_timeout(WAIT).unwrap()).unwrap();
    assert_eq!(receive()["error"]["code"], -32700);
    assert_eq!(receive()["error"]["code"], -32600);
    assert_eq!(receive()["id"], 2);
    assert!(calls.try_recv().is_err());
}

fn post(host: &str, headers: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect_timeout(&host.parse().unwrap(), WAIT).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    stream.set_write_timeout(Some(WAIT)).unwrap();
    // Rejected requests may close as soon as the headers arrive. Send
    // the small fixture together, and check the complete HTTP response
    // by length rather than depending on a clean EOF from Winsock.
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut reply = BufReader::new(stream);
    let mut status = String::new();
    reply.read_line(&mut status).unwrap();
    let mut length = None;
    loop {
        let mut line = String::new();
        assert_ne!(reply.read_line(&mut line).unwrap(), 0, "truncated headers");
        if line == "\r\n" {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        if name.eq_ignore_ascii_case("content-length") {
            assert!(length.is_none());
            length = Some(value.trim().parse::<usize>().unwrap());
        }
    }
    let size = length.expect("expected a fixed-length MCP response");
    assert!(size <= sirius_ipc::MAX_FRAME);
    let mut bytes = vec![0; size];
    reply.read_exact(&mut bytes).unwrap();
    (
        status.split_whitespace().nth(1).unwrap().parse().unwrap(),
        String::from_utf8(bytes).unwrap(),
    )
}

#[test]
fn http_client_requires_bearer_origin_and_matching_metadata() {
    let (token, _server, calls) = server();
    let mut process = spawn(&token, &["--http", "0"]);
    let endpoint = reader(process.0.stderr.take().unwrap())
        .recv_timeout(WAIT)
        .unwrap();
    let host = endpoint
        .strip_prefix("sirius-mcp http://")
        .unwrap()
        .strip_suffix("/mcp")
        .unwrap();
    assert!(host.starts_with("127.0.0.1:"));
    let bearer = format!("Authorization: Bearer {token}\r\n");
    let origin = format!("Origin: http://{host}\r\n");
    let valid = format!("{bearer}{origin}");
    let metadata = "MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\nMcp-Name: list_workspaces\r\n";
    let method = rpc(
        1,
        "tools/call",
        json!({"_meta":meta(),"name":"list_workspaces"}),
    )
    .to_string();
    assert_eq!(post(host, &origin, &method).0, 401);
    assert_eq!(post(host, &bearer, &method).0, 403);
    assert_eq!(
        post(
            host,
            &format!("{bearer}Origin: http://evil.invalid\r\n"),
            &method
        )
        .0,
        403
    );
    assert_eq!(post(host, &format!("{valid}{origin}"), &method).0, 403);
    assert_eq!(post(host, &format!("{valid}{bearer}"), &method).0, 401);
    assert_eq!(post(host, &valid, &method).0, 400);
    let mismatch = metadata.replace("list_workspaces", "run_action");
    let (status, err) = post(host, &format!("{valid}{mismatch}"), &method);
    assert_eq!(status, 400);
    assert_eq!(
        serde_json::from_str::<Value>(&err).unwrap()["error"]["code"],
        -32020
    );
    assert!(calls.try_recv().is_err());
    let (status, reply) = post(host, &format!("{valid}{metadata}"), &method);
    assert_eq!(status, 200);
    let result: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(result["result"]["structuredContent"]["revision"], 21);
    assert_eq!(calls.recv_timeout(WAIT).unwrap()["tool"], "list_workspaces");
    let notify = json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string();
    assert_eq!(post(host, &valid, &notify), (202, String::new()));
}
