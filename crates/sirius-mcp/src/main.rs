//! Standalone MCP adapter. Never launches or mutates the desktop directly.
use std::process::ExitCode;

fn run() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    match (args.first().map(String::as_str), args.len()) {
        (None, 0) | (Some("--stdio"), 1) => sirius_mcp::run_stdio(),
        (Some("--http"), 2) => sirius_mcp::run_http(
            args[1]
                .parse::<u16>()
                .map_err(|_| "端口必须为 0–65535 的整数")?,
        ),
        (Some("--help" | "-h"), 1) => {
            println!(
                "sirius-mcp [--stdio | --http PORT]\n\
                 默认使用 stdio。在同目录的 Sirius 设置中开启 CLI / MCP 接入后自动连接。\n\
                 如已设置 SIRIUS_TOKEN，则只使用指定令牌。\n\
                 图标查询和整理需 L2。用 list_desktop_items 或 search_desktop_items 获取名称、item_id 和 position。\n\
                 move_desktop_items 移入分组，reorder_desktop_items 在原面板内调序，position 从 0 开始。\n\
                 pin_desktop_items 置顶，unpin_desktop_items 取消置顶并保留归属。reset_desktop_items 恢复自动分类或移除外部引用。\n\
                 HTTP 必须设置 SIRIUS_TOKEN。仅限 http://127.0.0.1:PORT/mcp，需同源 Origin 和 Bearer 令牌，端口 0 自动分配。"
            );
            return Ok(());
        }
        (Some("--version" | "-V"), 1) => {
            println!("sirius-mcp {}", include_str!("../../../VERSION").trim_ascii());
            return Ok(());
        }
        _ => return Err("参数错误，使用 --help 查看说明".into()),
    }
    .map_err(|e| e.to_string())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sirius-mcp: {e}");
            ExitCode::FAILURE
        }
    }
}
