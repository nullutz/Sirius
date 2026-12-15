use serde_json::{Value, json};
use sirius_ipc::{catalog, request_async};

pub const MODERN: &str = "2026-07-28";
pub const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
pub const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const INSTRUCTIONS: &str = "Call get_topology_and_layout before writes. Use expected_revision and a unique operation_id for each transaction. Reuse the same ID only for a retry of the same request. \
    Desktop icons require L2. Use list_desktop_items or search_desktop_items to get the workspace_id, exact name and item_id. \
    The assigned flag indicates manual group membership. The pinned flag indicates placement at the top of the panel. \
    Use move_desktop_items to change panels or reorder_desktop_items within a panel. Positions are zero-based. \
    Use pin_desktop_items or unpin_desktop_items to change top placement while keeping group membership. \
    Use reset_desktop_items to restore automatic grouping or remove an external reference. \
    Preview icon changes with preview=true. These tools leave disk files in place. \
    Physical file moves require a preview and local user confirmation.";

pub fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn info() -> Value {
    json!({"name":"sirius-mcp","version":include_str!("../../../VERSION").trim_ascii()})
}
fn capabilities() -> Value {
    json!({"tools":{},"resources":{}})
}

pub enum Transport<'a> {
    Stdio,
    Http(&'a str),
}

async fn invoke(transport: Transport<'_>, name: &str, args: Value) -> Value {
    let result = async {
        let command = catalog::command(name, args)?;
        match transport {
            Transport::Stdio => request_async(&sirius_ipc::local_token()?, &command).await,
            Transport::Http(token) => request_async(token, &command).await,
        }
    }
    .await;
    result.unwrap_or_else(|error| json!({"ok":false,"error":error}))
}

/// Stateless HTTP and stdio support both per-request negotiation and the
/// legacy initialize handshake. Notifications never dispatch a command.
pub async fn dispatch(transport: Transport<'_>, req: Value) -> Option<Value> {
    if req["jsonrpc"] != "2.0"
        || !req["method"].is_string()
        || req.get("result").is_some()
        || req.get("error").is_some()
    {
        return Some(error(&Value::Null, -32600, "Invalid Request"));
    }
    let id = req.get("id")?;
    if !(id.is_string() || id.is_i64() || id.is_u64()) {
        return Some(error(&Value::Null, -32600, "Invalid request ID"));
    }
    let params = &req["params"];
    if req.get("params").is_some() && !params.is_object() {
        return Some(error(id, -32602, "Invalid params"));
    }
    let method = req["method"].as_str()?;
    let meta = &params["_meta"];
    let modern = meta.get(VERSION_KEY).is_some() || method == "server/discover";
    if modern {
        if meta[VERSION_KEY] != MODERN {
            let mut err = error(id, -32022, "Unsupported protocol version");
            err["error"]["data"] = json!({"supported":[MODERN],"requested":meta[VERSION_KEY]});
            return Some(err);
        }
        let client = &meta["io.modelcontextprotocol/clientInfo"];
        if !client["name"].is_string()
            || !client["version"].is_string()
            || !meta["io.modelcontextprotocol/clientCapabilities"].is_object()
        {
            return Some(error(id, -32602, "Missing client metadata"));
        }
    }
    let mut result = match method {
        "server/discover" => json!({
            "supportedVersions":[MODERN],"capabilities":capabilities(),"instructions":INSTRUCTIONS
        }),
        "initialize" if !modern => {
            let Some(requested) = params["protocolVersion"].as_str() else {
                return Some(error(id, -32602, "Missing protocolVersion"));
            };
            let version = if LEGACY.contains(&requested) {
                requested
            } else {
                LEGACY[0]
            };
            json!({"protocolVersion":version,"capabilities":capabilities(),"serverInfo":info(),"instructions":INSTRUCTIONS})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":catalog::tools()}),
        "tools/call" => {
            let Some(name) = params["name"]
                .as_str()
                .filter(|name| catalog::tool(name).is_some())
            else {
                return Some(error(id, -32602, "Unknown tool"));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let reply = invoke(transport, name, args).await;
            json!({"isError":reply["ok"]!=true,"content":[{"type":"text","text":reply.to_string()}],"structuredContent":reply})
        }
        "resources/list" => json!({"resources":catalog::RESOURCES.iter().map(|(uri,name)|
            json!({"uri":uri,"name":sirius_i18n::t(name),"mimeType":"application/json"})).collect::<Vec<_>>()}),
        "resources/templates/list" => {
            json!({"resourceTemplates":[{"uriTemplate":"sirius://panels/{id}","name":sirius_i18n::t("面板详情"),"mimeType":"application/json"}]})
        }
        "resources/read" => {
            let Some(uri) = params["uri"]
                .as_str()
                .filter(|uri| catalog::valid_resource(uri))
            else {
                return Some(error(id, -32002, "Resource not found"));
            };
            let reply = invoke(transport, "read_resource", json!({"uri":uri})).await;
            if reply["ok"] != true {
                return Some(error(
                    id,
                    -32002,
                    reply["error"].as_str().unwrap_or("Resource unavailable"),
                ));
            }
            json!({"contents":[{"uri":uri,"mimeType":"application/json","text":reply.to_string()}]})
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    if modern {
        // Required by 2026-07-28 CacheableResult. A client must see the
        // current layout and permissions, even immediately after a write.
        if matches!(
            method,
            "server/discover"
                | "tools/list"
                | "resources/list"
                | "resources/templates/list"
                | "resources/read"
        ) {
            result["cacheScope"] = json!("private");
            result["ttlMs"] = json!(0);
        }
        result["resultType"] = json!("complete");
        result["_meta"] = json!({"io.modelcontextprotocol/serverInfo":info()});
    }
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
