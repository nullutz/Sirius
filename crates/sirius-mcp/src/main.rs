//! Standalone MCP adapter. Never launches or mutates the desktop directly.
use std::process::ExitCode;

fn run() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    match (args.first().map(String::as_str), args.len()) {
        (None, 0) | (Some("--stdio"), 1) => sirius_mcp::run_stdio(),
        (Some("--http"), 2) => sirius_mcp::run_http(
            args[1]
                .parse::<u16>()
                .map_err(|_| sirius_i18n::t("端口必须为 0–65535 的整数"))?,
        ),
        (Some("--help" | "-h"), 1) => {
            println!("sirius-mcp [--stdio | --http PORT]");
            println!("{}", sirius_i18n::t("默认使用 stdio。"));
            println!("{}", sirius_ipc::connection_help());
            println!("{}", sirius_ipc::icon_help());
            println!("{}", sirius_i18n::t("HTTP 必须设置 SIRIUS_TOKEN。仅限 http://127.0.0.1:PORT/mcp，需同源 Origin 和 Bearer 令牌，端口 0 自动分配。"));
            return Ok(());
        }
        (Some("--version" | "-V"), 1) => {
            println!("sirius-mcp {}", include_str!("../../../VERSION").trim_ascii());
            return Ok(());
        }
        _ => return Err(sirius_i18n::t("参数错误，使用 --help 查看说明").into()),
    }
    .map_err(|e| e.to_string())
}
fn main() -> ExitCode {
    sirius_i18n::init();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sirius-mcp: {e}");
            ExitCode::FAILURE
        }
    }
}
