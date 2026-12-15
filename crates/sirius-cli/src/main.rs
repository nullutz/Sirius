use serde_json::{Value, json};
use sirius_ipc::{MAX_FRAME, catalog};
use std::{
    io::{self, Read, Write},
    process::ExitCode,
};

fn help() {
    use sirius_i18n::t;
    println!("sirius-cli  {}", t("本地 Sirius 工作空间控制"));
    for (usage, text) in [
        ("tools", "列出工具和 JSON Schema"),
        ("schema <tool>", "查看工具参数"),
        ("read <sirius://...>", "读取资源"),
        (
            "[call] <tool> [JSON | -]",
            "调用工具，- 从标准输入读取 UTF-8 JSON 对象",
        ),
        ("--stdio", "以 MCP stdio 服务运行"),
        ("--version", "显示版本"),
    ] {
        println!("  {usage:<29} {}", t(text));
    }
    println!("\n{}", sirius_ipc::connection_help());
    println!("\n{}", t("示例"));
    println!("  sirius-cli get_topology_and_layout");
    println!("  sirius-cli read sirius://panels");
    println!("  sirius-cli list_desktop_items");
    println!(r#"  sirius-cli search_desktop_items '{{"query":"Sirius","match":"exact"}}'"#);
    println!("\n{}", sirius_ipc::icon_help());
    println!(
        "{}",
        t("写入参数需含 expected_revision、operation_id。重试请用同一操作标识。")
    );
    println!("{}", t("退出码 0 成功，1 主程序拒绝，2 参数或通信错误。"));
}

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
        return Err(sirius_i18n::t("JSON 超过 1 MiB").into());
    }
    serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .map_err(|e| sirius_i18n::tf!("无效 JSON，第 {} 行，第 {} 列", e.line(), e.column()))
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
            help();
            return Ok(ExitCode::SUCCESS);
        }
        ("--version" | "-V", 1) => {
            println!(
                "sirius-cli {}",
                include_str!("../../../VERSION").trim_ascii()
            );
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
            output(catalog::tool(&argv[1]).ok_or(sirius_i18n::t("不支持的工具"))?)?;
            return Ok(ExitCode::SUCCESS);
        }
        ("read", 2) => catalog::command("read_resource", json!({"uri":argv[1]}))?,
        ("call", 2 | 3) => catalog::command(&argv[1], args(argv.get(2))?)?,
        (_, 1 | 2) => catalog::command(name, args(argv.get(1))?)?,
        _ => return Err(sirius_i18n::t("参数错误，请查看 sirius-cli --help").into()),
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
    sirius_i18n::init();
    run().unwrap_or_else(|e| {
        eprintln!("sirius-cli: {e}");
        ExitCode::from(2)
    })
}
