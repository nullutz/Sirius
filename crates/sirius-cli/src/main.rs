use serde_json::{Value, json};
use sirius_ipc::{MAX_FRAME, catalog};
use std::{
    io::{self, Read, Write},
    process::ExitCode,
};

const HELP: &str = r#"sirius-cli  本地 Sirius 工作空间控制
  tools                         列出工具和 JSON Schema
  schema <tool>                 查看工具参数
  read <sirius://...>           读取资源
  [call] <tool> [JSON | -]     调用工具，- 从标准输入读取 UTF-8 JSON 对象
  --stdio                       以 MCP stdio 服务运行
  --version                     显示版本

在 Sirius 设置中开启 CLI / MCP 接入后，同目录的客户端会自动连接。
如已设置 SIRIUS_TOKEN，则只使用指定令牌。
例如 sirius-cli get_topology_and_layout
     sirius-cli read sirius://panels
     sirius-cli list_desktop_items
     sirius-cli search_desktop_items '{"query":"记事本","match":"exact"}'
图标查询和整理需 L2。assigned 表示手工归组，pinned 表示置顶。
move_desktop_items 可跨分组移动，省略 position 时追加。reorder_desktop_items 在原面板内调序，
每项须指定从 0 开始的 position。pin_desktop_items 置顶，unpin_desktop_items 取消置顶并保留归属。
reset_desktop_items 恢复自动分类或移除外部引用。建议带上查询返回的 item_id，先用 preview=true 预览。
写入参数需含 expected_revision、operation_id。重试请用同一操作标识。
退出码 0 成功，1 主程序拒绝，2 参数或通信错误。"#;

fn args(raw: Option<&String>) -> Result<Value, String> {
    let Some(raw) = raw else { return Ok(json!({})) };
    let bytes = if raw == "-" {
        let mut data = Vec::new();
        io::stdin()
            .lock()
            .take(MAX_FRAME as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        data
    } else {
        raw.as_bytes().to_vec()
    };
    if bytes.len() > MAX_FRAME {
        return Err("JSON 超过 1 MiB".into());
    }
    serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .map_err(|e| format!("无效 JSON，第 {} 行，第 {} 列", e.line(), e.column()))
}
fn output(value: &impl serde::Serialize) -> Result<(), String> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, value).map_err(|e| e.to_string())?;
    writeln!(stdout).map_err(|e| e.to_string())
}
fn run() -> Result<ExitCode, String> {
    let argv = std::env::args().skip(1).collect::<Vec<_>>();
    let name = argv.first().map(String::as_str).unwrap_or("--help");
    let command = match (name, argv.len()) {
        ("--help" | "-h", _) => {
            println!("{HELP}");
            return Ok(ExitCode::SUCCESS);
        }
        ("--version" | "-V", 1) => {
            println!("sirius-cli {}", include_str!("../../../VERSION").trim_ascii());
            return Ok(ExitCode::SUCCESS);
        }
        ("--stdio", 1) => {
            sirius_mcp::run_stdio().map_err(|e| e.to_string())?;
            return Ok(ExitCode::SUCCESS);
        }
        ("tools", 1) => {
            output(&catalog::tools())?;
            return Ok(ExitCode::SUCCESS);
        }
        ("schema", 2) => {
            output(catalog::tool(&argv[1]).ok_or("不支持的工具")?)?;
            return Ok(ExitCode::SUCCESS);
        }
        ("read", 2) => catalog::command("read_resource", json!({"uri":argv[1]}))?,
        ("call", 2 | 3) => catalog::command(&argv[1], args(argv.get(2))?)?,
        (_, 1 | 2) => catalog::command(name, args(argv.get(1))?)?,
        _ => return Err("参数错误，请查看 sirius-cli --help".into()),
    };
    let reply = sirius_ipc::request(&sirius_ipc::local_token()?, &command)?;
    output(&reply)?;
    Ok(if reply["ok"] == true {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
fn main() -> ExitCode {
    run().unwrap_or_else(|e| {
        eprintln!("sirius-cli: {e}");
        ExitCode::from(2)
    })
}
