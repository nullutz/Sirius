//! Shared MCP transports for the standalone bridge and CLI.
mod http;
mod rpc;
use serde_json::Value;
use sirius_ipc::MAX_FRAME;
use std::io::{self, BufRead, Read, Write};
use tokio::runtime::{Builder, Runtime};

fn runtime() -> io::Result<Runtime> {
    Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
}

pub fn run_http(port: u16) -> io::Result<()> {
    let token = sirius_ipc::env_token().map_err(io::Error::other)?;
    runtime()?.block_on(http::listen(port, token))
}

/// Discovery works before Sirius opens. Resolve the session only when an
/// operation needs the desktop, so this process survives grant changes.
pub fn run_stdio() -> io::Result<()> {
    let rt = runtime()?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = input
            .by_ref()
            .take((MAX_FRAME + 2) as u64)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            return Ok(());
        }
        if line.last() == Some(&b'\n') {
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
        } else if n > MAX_FRAME {
            // Discard the entire frame, never interpret its suffix as a command.
            input.skip_until(b'\n')?;
        }
        let response = if line.len() > MAX_FRAME {
            rpc::error(&Value::Null, -32600, sirius_i18n::t("请求超过 1 MiB"))
        } else if let Ok(value) = serde_json::from_slice(&line) {
            let Some(reply) = rt.block_on(rpc::dispatch(rpc::Transport::Stdio, value)) else {
                continue;
            };
            reply
        } else {
            rpc::error(&Value::Null, -32700, "Parse error")
        };
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}
