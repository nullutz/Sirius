//! Exercise the actual app thread, writer, widgets and pipe. Packaged runs
//! additionally pass through the shipped stdio bridge and CLI executables.
use super::*;
use serde_json::{Value, json};
use std::{
    io::Write,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn request(app: &mut App, token: &str, request: Value) -> Result<Value, String> {
    let token = token.to_string();
    let job = std::thread::spawn(move || {
        let exe = std::env::current_exe()
            .map_err(err)?
            .with_file_name("sirius-mcp.exe");
        if cfg!(test) || !exe.is_file() {
            return sirius_ipc::request(&token, &request);
        }
        let mut child = Command::new(exe)
            .arg("--stdio")
            .env("SIRIUS_TOKEN", token)
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(err)?;
        let mut input = child.stdin.take().ok_or("缺少 MCP 输入流")?;
        let resource = request["tool"] == "read_resource";
        let (method, params) = if resource {
            ("resources/read", request["arguments"].clone())
        } else {
            (
                "tools/call",
                json!({"name":request["tool"],"arguments":request["arguments"]}),
            )
        };
        for message in [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"SiriusDiag","version":"1"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":method,"params":params}),
        ] {
            writeln!(input, "{message}").map_err(err)?;
        }
        drop(input);
        let output = child.wait_with_output().map_err(err)?;
        let messages = serde_json::Deserializer::from_slice(&output.stdout)
            .into_iter::<Value>()
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        check(
            output.status.success()
                && messages.len() == 2
                && messages[0]["result"]["serverInfo"]["name"] == "sirius-mcp",
            "MCP stdio 初始化",
        )?;
        let result = &messages[1]["result"];
        if resource {
            serde_json::from_str(
                result["contents"][0]["text"]
                    .as_str()
                    .ok_or("未返回 MCP 资源")?,
            )
            .map_err(err)
        } else {
            Ok(result["structuredContent"].clone())
        }
    });
    pump(app, Duration::from_secs(18), |_| job.is_finished())?;
    job.join().map_err(|_| "客户端异常")?
}

/// Race two real pipe connections against the same state. Use a rename so
/// undo must restore the whole workspace, including the ID allocators.
fn competing_writes(app: &mut App, token: &str) -> Result<(), String> {
    let before = app.session.live.clone();
    let revision = app.revision;
    let panel = before
        .panels
        .iter()
        .position(|p| matches!(p.kind, Kind::Virtual) && !p.locked)
        .ok_or("缺少可编辑的诊断分组")?;
    let id = before.panels[panel].id;
    let gate = Arc::new(std::sync::Barrier::new(2));
    let titles = ["并发改名甲", "并发改名乙"];
    let requests = titles.map(|title| {
        json!({
            "tool":"update_panel", "arguments":{
                "panel_id":id, "title":title, "expected_revision":revision,
                "operation_id":format!("race-{title}")
            }
        })
    });
    let jobs = requests.each_ref().map(|command| {
        let gate = gate.clone();
        let token = token.to_owned();
        let command = command.clone();
        std::thread::spawn(move || {
            gate.wait();
            sirius_ipc::request(&token, &command)
        })
    });
    pump(app, Duration::from_secs(18), |_| {
        jobs.iter().all(|j| j.is_finished())
    })?;
    let [a, b] = jobs.map(|j| j.join().map_err(|_| "并发客户端异常"));
    let replies = [a??, b??];
    let winner = replies
        .iter()
        .position(|r| r["ok"] == true)
        .ok_or("并发修改均失败")?;
    let other = 1 - winner;
    let mut expected = (*before).clone();
    expected.panels[panel].title = titles[winner].to_owned();
    check(
        replies[winner]["revision"] == revision + 1
            && replies[winner]["data"]["panel_id"] == id
            && replies[other]["ok"] == false
            && replies[other]["error"]
                .as_str()
                .is_some_and(|e| !e.is_empty())
            && app.revision == revision + 1
            && app.state() == &expected,
        "同一修订上的并发请求应恰好成功一次，且只有胜方修改生效",
    )?;
    // The first rejection may race the disk acknowledgement. After that
    // acknowledgement it must still fail, and replaying the winner is inert.
    check(
        request(app, token, requests[other].clone())?["ok"] == false
            && request(app, token, requests[winner].clone())? == replies[winner]
            && app.revision == revision + 1
            && app.state() == &expected,
        "持久化回执后不得重放写入或接受过期修改",
    )?;
    let undo = request(
        app,
        token,
        json!({
            "tool":"undo_last_transaction",
            "arguments":{"expected_revision":revision+1,"operation_id":"race-undo"}
        }),
    )?;
    check(
        undo["ok"] == true
            && undo["revision"] == revision + 2
            && app.revision == revision + 2
            && app.state() == &*before,
        "一次撤销应还原并发修改前的整个工作空间",
    )
}

#[cfg(test)]
fn codex_desktop_steps(
    app: &mut App,
    phase: &std::sync::atomic::AtomicUsize,
    mut ack: std::process::ChildStdin,
    before: u64,
) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    let ready = |a: &App| a.ready && !a.guard.frozen();
    let wait = Duration::from_secs(20);
    // app-server verifies its read *before* asking for the click. Never
    // synthesize input until the designated disposable profile is visible.
    pump(app, wait, |a| {
        phase.load(Ordering::Acquire) == usize::MAX
            || (phase.load(Ordering::Acquire) == 1 && ready(a))
    })?;
    check(
        app.diagnostic
            && phase.load(Ordering::Acquire) == 1
            && app.revision == before + 3
            && app.state().spaces.name == "Codex 研发",
        "Codex 未完成工作空间事务",
    )?;
    let id = |title: &str| {
        app.state()
            .panels
            .iter()
            .find(|p| p.title == title)
            .map(|p| p.id)
            .ok_or("Codex 测试面板不存在")
    };
    let group = id("研发笔记")?;
    let card = id("当天任务")?;
    check(
        app.panels[&group].len() == 100 && app.panels[&card].shown,
        "Codex 创建的分组或任务卡片未显示预期内容",
    )?;
    app.paint_panel(card);
    let p = &app.panels[&card];
    let (_, [x, y, r, b]) = p.layout().widget_controls().next().ok_or("卡片缺少待办")?;
    let pt = (((x + r) / 2) as u16 as u32 | ((((y + b) / 2) as u16 as u32) << 16)) as isize;
    post(p.h, WM_LBUTTONDOWN, 0, pt);
    post(p.h, WM_LBUTTONUP, 0, pt);
    pump(app, wait, |a| a.revision > before + 3)?;
    check(app.revision == before + 4, "点击待办应只提交一次")?;
    writeln!(ack, "ok").map_err(err)?;
    pump(app, wait, |_| phase.load(Ordering::Acquire) != 1)?;
    check(phase.load(Ordering::Acquire) == 2, "Codex 未读回勾选状态")?;
    app.command(6);
    pump(app, wait, ready)?;
    check(
        app.revision == before + 5
            && !app.panels.contains_key(&card)
            && !app.panels.contains_key(&group),
        "本地撤销没有移除 Codex 新增的面板",
    )?;
    writeln!(ack, "ok").map_err(err)
}

/// Run only in the test harness, never in a user's installed application.
/// Explicit SDK opt-in is required even when --include-ignored is passed.
#[cfg(test)]
fn sdk_exercise(app: &mut App) -> Result<(), String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let sdk = std::env::var_os("SIRIUS_MCP_SDK_DIR")
        .map(PathBuf::from)
        .and_then(|p| p.canonicalize().ok())
        .filter(|p| p.join("dist/esm/client/index.js").is_file());
    let exe = std::env::current_exe().map_err(err)?;
    let sibling = exe
        .parent()
        .and_then(|p| p.parent())
        .map(|p| p.join("sirius-mcp.exe"));
    let bridge = sibling
        .filter(|p| p.is_file())
        .unwrap_or_else(|| root.join("../../target/release/sirius-mcp.exe"));
    let Some(sdk) = sdk.filter(|_| bridge.is_file()) else {
        let _ = writeln!(
            std::io::stderr(),
            "SKIPPED diagnostic MCP SDK: requires SIRIUS_MCP_SDK_DIR and a built sirius-mcp.exe"
        );
        return Ok(());
    };
    // Exercise automatic discovery only in a disposable install directory.
    // Never publish the test grants under a production executable path.
    let install = tempfile::tempdir().map_err(err)?;
    let exe = install.path().join("sirius-mcp.exe");
    fs::copy(bridge, &exe).map_err(err)?;
    let token = app.control.sdk_session(&install, app.sink.clone())?;
    let mut node = Command::new("node");
    node.arg(root.join("../sirius-mcp/tests/diagnostic.mjs"))
        .env("SIRIUS_TOKEN", token)
        .env("SIRIUS_MCP_SDK_DIR", sdk)
        .env("SIRIUS_MCP_EXE", exe)
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut child = match node.spawn() {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let _ = writeln!(
                std::io::stderr(),
                "SKIPPED diagnostic MCP SDK: Node.js unavailable"
            );
            return Ok(());
        }
        Err(e) => return Err(err(e)),
    };
    let before = app.revision;
    let has_codex = std::env::var_os("SIRIUS_CODEX_TEST_EXE").is_some_and(|s| !s.is_empty());
    let original = app.session.live.clone();
    let mut expected_panels = original.panels.clone();
    if has_codex {
        // The client moves a single report into the Rust files panel, then
        // resets the report. Its peers keep their original order in manual mode.
        let target = expected_panels
            .iter_mut()
            .find(|p| p.kind == Kind::Builtin(sirius_index::Category::Development))
            .ok_or("缺少开发文件面板")?;
        target.remember_order(&app.panels[&target.id].rows);
    }
    let output = child.stdout.take().unwrap();
    let ack = child.stdin.take().unwrap();
    let phase = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let stage = phase.clone();
    let job = std::thread::spawn(move || {
        use std::{
            io::{BufRead, BufReader},
            sync::atomic::Ordering,
        };
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            match line.as_str() {
                "click" => stage.store(1, Ordering::Release),
                "undo" => stage.store(2, Ordering::Release),
                _ => {}
            }
        }
        stage.store(usize::MAX, Ordering::Release);
        child.wait()
    });
    if has_codex {
        codex_desktop_steps(app, &phase, ack, before)?;
    }
    pump(app, Duration::from_secs(50), |_| job.is_finished())?;
    let status = job.join().map_err(|_| "SDK 客户端异常")?.map_err(err)?;
    check(
        status.success() && app.revision == before + if has_codex { 12 } else { 4 },
        "官方 SDK 与可选 Codex 客户端的操作和修订数",
    )?;
    check(
        app.state().panels == expected_panels
            && app.state().layouts == original.layouts
            && app.state().pins == original.pins,
        "SDK 联调后面板布局和图标归属应恢复，Codex 调序后保留手动排序",
    )?;
    let _ = writeln!(
        std::io::stderr(),
        "PASS diagnostic MCP SDK: stdio + HTTP, live disposable app"
    );
    Ok(())
}

pub(super) fn exercise(app: &mut App) -> Result<(), String> {
    check(app.diagnostic, "仅允许诊断模式")?;
    let before = app.session.live.clone();
    let token = app.control.diagnostic_session(app.sink.clone())?;
    let cli = std::env::current_exe()
        .map_err(err)?
        .with_file_name("sirius-cli.exe");
    if !cfg!(test) && cli.is_file() {
        let key = token.clone();
        let job = std::thread::spawn(move || {
            Command::new(cli)
                .arg("list_workspaces")
                .env("SIRIUS_TOKEN", key)
                .creation_flags(0x08000000)
                .output()
        });
        pump(app, Duration::from_secs(10), |_| job.is_finished())?;
        let out = job.join().map_err(|_| "CLI 异常")?.map_err(err)?;
        let v: Value = serde_json::from_slice(&out.stdout).map_err(err)?;
        check(
            out.status.success() && v["data"][0]["active"] == true,
            "CLI 未读取到当前工作空间",
        )?;
    }
    let read = request(
        app,
        &token,
        json!({"tool":"get_topology_and_layout","arguments":{}}),
    )?;
    check(
        read["ok"] == true && read["revision"] == app.revision,
        "布局读取",
    )?;
    competing_writes(app, &token)?;
    let rev = app.revision;
    let batch = json!({"tool":"batch","arguments":{"expected_revision":rev,"operation_id":"demo","commands":[
        {"tool":"create_workspace","arguments":{"name":"研发","template":"coding"}},
        {"tool":"create_panel","arguments":{"title":"项目文件"}},
        {"tool":"organize_desktop_items","arguments":{"preview":false,"groups":[{"panel_title":"项目文件","extensions":["txt"]}]}},
        {"tool":"upsert_widget_content","arguments":{"title":"今日任务","components":[
            {"type":"ProgressBar","value":0.0},
            {"type":"Checklist","items":[{"id":"task","text":"检查测试结果","checked":false}]}
        ]}}
    ]}});
    let response = request(app, &token, batch.clone())?;
    check(
        response["ok"] == true && app.state().spaces.name == "研发" && app.revision == rev + 1,
        "原子创建工作空间、分组及任务卡片",
    )?;
    let id = response["data"][3]["panel_id"]
        .as_u64()
        .ok_or("缺少卡片 ID")?;
    check(
        request(app, &token, batch.clone())? == response && app.revision == rev + 1,
        "重试不应重复创建",
    )?;
    let mut stale = batch;
    stale["arguments"]["operation_id"] = "stale".into();
    check(
        request(app, &token, stale)?["ok"] == false && app.revision == rev + 1,
        "拒绝过期写入",
    )?;
    pump(app, Duration::from_secs(12), |a| a.ready)?;
    let group = response["data"][1]["panel_id"]
        .as_u64()
        .ok_or("未创建项目分组")?;
    check(
        app.panels[&group].len() == 100,
        "项目分组必须含 100 个实际的测试文件引用",
    )?;
    let preview = request(
        app,
        &token,
        json!({"tool":"organize_desktop_items","arguments":{"preview":true,"groups":[{"panel_title":"项目文件","extensions":["zip"]}]}}),
    )?;
    check(
        preview["data"]["reassigned"] == 100
            && app.panels[&group].len() == 100
            && app.revision == rev + 1,
        "虚拟整理预览需准确且不写入",
    )?;
    app.paint_panel(id);
    let layout = app.panels[&id].layout();
    let (_, [x, y, r, b]) = layout.widget_controls().next().ok_or("未找到可交互待办")?;
    let point = (((x + r) / 2) as u16 as u32 | ((((y + b) / 2) as u16 as u32) << 16)) as isize;
    app.input(id, WM_LBUTTONDOWN, 0, point);
    app.input(id, WM_LBUTTONUP, 0, point);
    let v = request(
        app,
        &token,
        json!({"tool":"read_resource","arguments":{"uri":format!("sirius://panels/{id}")}}),
    )?;
    let parts = &v["data"]["components"];
    check(
        parts[0]["value"] == 1.0 && parts[1]["items"][0]["checked"] == true,
        "客户端读取面板任务进度",
    )?;
    app.command(6);
    check(
        app.state().panels == before.panels
            && app.state().layouts == before.layouts
            && app.state().pins == before.pins
            && app.state().spaces_list() == before.spaces_list(),
        "一次撤销整个工作空间事务",
    )?;
    #[cfg(test)]
    {
        pump(app, Duration::from_secs(12), |a| {
            a.ready && !a.guard.frozen()
        })?;
        sdk_exercise(app)?;
    }
    app.control.stop();
    pump(app, Duration::from_secs(12), |a| {
        a.ready && !a.guard.frozen()
    })
}
