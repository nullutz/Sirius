use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sirius-cli"));
    command.env_remove("SIRIUS_TOKEN");
    command
}

#[test]
fn local_access_for_command_and_stdio_alias() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("sirius-cli.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_sirius-cli"), &exe).unwrap();
    let token = sirius_ipc::generate_token().unwrap();
    let _server =
        sirius_ipc::serve_local(&token, dir.path(), |v| json!({"ok":true,"data":v})).unwrap();
    let mut command = Command::new(&exe);
    command.env_remove("SIRIUS_TOKEN").arg("list_workspaces");
    let result = command.output().unwrap();
    assert!(result.status.success());
    let direct: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(direct["data"]["tool"], "list_workspaces");
    let denied = command.env("SIRIUS_TOKEN", "incorrect").output().unwrap();
    assert_eq!(denied.status.code(), Some(2));

    let mut child = Command::new(&exe)
        .env_remove("SIRIUS_TOKEN")
        .arg("--stdio")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let request =
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_workspaces"}});
    writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    let reply: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(reply["id"], 1);
    assert_eq!(reply["result"]["structuredContent"], direct);
}

#[test]
fn schema_discovery_is_offline_and_errors_do_not_include_token() {
    let schema = cli().args(["schema", "create_panel"]).output().unwrap();
    let value: Value = serde_json::from_slice(&schema.stdout).unwrap();
    assert_eq!(
        value["inputSchema"]["required"],
        json!(["title", "expected_revision", "operation_id"])
    );
    let secret = "not-a-valid-token";
    let denied = cli()
        .env("SIRIUS_TOKEN", secret)
        .arg("list_workspaces")
        .output()
        .unwrap();
    assert_eq!(denied.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&denied.stderr).contains(secret));
}

#[test]
fn icon_search_and_move_preserve_exact_names_and_reject_paths() {
    let schema = cli()
        .args(["schema", "move_desktop_items"])
        .output()
        .unwrap();
    assert!(schema.status.success());
    let tool: Value = serde_json::from_slice(&schema.stdout).unwrap();
    assert_eq!(tool["inputSchema"]["properties"]["items"]["maxItems"], 100);
    let token = sirius_ipc::generate_token().unwrap();
    let _server = sirius_ipc::serve(&token, |v| json!({"ok":true,"data":v})).unwrap();
    let name = "图标 + 研发.lnk";
    let call = |tool: &str, args: &Value| {
        cli()
            .env("SIRIUS_TOKEN", &token)
            .args([tool, &args.to_string()])
            .output()
            .unwrap()
    };
    let search = json!({"query":name,"match":"exact","panel_title":"应用","kind":"shortcut","pinned":false,"assigned":true});
    let mut change = json!({"workspace_id":2,"preview":true,"items":[
        {"name":name,"item_id":"ab".repeat(32),"source_panel_id":1,"target_panel_title":"常用","position":0}
    ]});
    let action = json!({"workspace_id":2,"preview":true,"items":[{"name":name,"source_panel_title":"常用"}]});
    let mut reorder = action.clone();
    reorder["items"][0]["position"] = json!(3);
    for (tool, args) in [
        ("search_desktop_items", &search),
        ("move_desktop_items", &change),
        ("reorder_desktop_items", &reorder),
        ("pin_desktop_items", &action),
        ("unpin_desktop_items", &action),
        ("reset_desktop_items", &action),
    ] {
        let out = call(tool, args);
        assert!(out.status.success());
        let response: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(response["data"], json!({"tool":tool,"arguments":args}));
    }
    assert_eq!(
        call("reorder_desktop_items", &action).status.code(),
        Some(2)
    );
    assert_eq!(call("pin_desktop_items", &reorder).status.code(), Some(2));
    change["items"][0]["name"] = json!("C:\\private\\项目.lnk");
    let err = call("move_desktop_items", &change);
    assert_eq!(err.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&err.stderr).contains("private"));
}

#[test]
fn named_snapshot_delete_schema_and_utf8_arguments_round_trip() {
    let tool = "delete_layout_snapshot";
    let schema = cli().args(["schema", tool]).output().unwrap();
    assert!(schema.status.success());
    let value: Value = serde_json::from_slice(&schema.stdout).unwrap();
    assert_eq!(
        value["inputSchema"]["required"],
        json!(["workspace_id", "name", "expected_revision", "operation_id"])
    );
    let token = sirius_ipc::generate_token().unwrap();
    let _server = sirius_ipc::serve(&token, |v| json!({"ok":true,"data":v})).unwrap();
    let args =
        json!({"name":" 研发 & HQ ","workspace_id":3,"expected_revision":5,"operation_id":"drop"});
    let out = cli()
        .env("SIRIUS_TOKEN", token)
        .args([tool, &args.to_string()])
        .output()
        .unwrap();
    assert!(out.status.success());
    let response: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(response["data"], json!({"tool":tool,"arguments":args}));
}

#[test]
fn cli_utf8_stdin_and_business_error_exit_codes() {
    let token = sirius_ipc::generate_token().unwrap();
    let _server = sirius_ipc::serve(&token, |v| match v["tool"].as_str() {
        Some("create_panel") => json!({"ok":true,"revision":3,"data":v["arguments"]}),
        _ => json!({"ok":false,"error":"拒绝"}),
    })
    .unwrap();
    let mut child = cli()
        .env("SIRIUS_TOKEN", &token)
        .args(["call", "create_panel", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let args = json!({"title":"项目 ⭐","expected_revision":2,"operation_id":"test-1"});
    writeln!(child.stdin.take().unwrap(), "{args}").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["data"], args);
    let denied = cli()
        .env("SIRIUS_TOKEN", token)
        .args(["read", "sirius://history"])
        .output()
        .unwrap();
    assert_eq!(denied.status.code(), Some(1));
    let reply: Value = serde_json::from_slice(&denied.stdout).unwrap();
    assert_eq!(reply["error"], "拒绝");
}
