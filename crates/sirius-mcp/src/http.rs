//! Stateless JSON Streamable HTTP, no SSE or session identifiers.
use crate::rpc;
use base64::{Engine, engine::general_purpose::STANDARD};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    HeaderMap, Method, Request, Response, StatusCode as Status,
    body::{Bytes, Incoming},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::Value;
use sirius_ipc::MAX_FRAME;
use std::{convert::Infallible, io, net::Ipv4Addr, sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::Semaphore, time::timeout};

type Reply = Response<Full<Bytes>>;
struct Endpoint {
    token: String,
    host: String,
    origin: String,
}

fn response(status: Status, json: Option<Value>) -> Reply {
    let mut builder = Response::builder()
        .status(status)
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .header("Connection", "close");
    if status == Status::METHOD_NOT_ALLOWED {
        builder = builder.header("Allow", "POST")
    }
    if status == Status::UNAUTHORIZED {
        builder = builder.header("WWW-Authenticate", "Bearer")
    }
    let bytes = if let Some(v) = json {
        builder = builder.header("Content-Type", "application/json");
        Bytes::from(v.to_string())
    } else {
        Bytes::new()
    };
    builder
        .body(Full::new(bytes))
        .expect("static HTTP response headers")
}

// Never treat malformed or duplicate authentication headers as a valid value.
fn one<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let first = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(first)
}
fn accepted(headers: &HeaderMap, mime: &str) -> bool {
    headers
        .get_all("accept")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|v| {
            v.split(';')
                .next()
                .is_some_and(|v| v.trim().eq_ignore_ascii_case(mime))
        })
}
fn check_name(header: &str, expected: &str) -> bool {
    if let Some(encoded) = header
        .strip_prefix("=?base64?")
        .and_then(|s| s.strip_suffix("?="))
    {
        return STANDARD
            .decode(encoded)
            .is_ok_and(|bytes| bytes == expected.as_bytes());
    }
    header == expected
}
fn matches_metadata(headers: &HeaderMap, msg: &Value) -> bool {
    let version = one(headers, "mcp-protocol-version");
    let params = &msg["params"];
    let body_version = params["_meta"].get(rpc::VERSION_KEY);
    if body_version.is_none() && version != Some(rpc::MODERN) {
        return !headers.contains_key("mcp-protocol-version")
            || version.is_some_and(|v| rpc::LEGACY.contains(&v));
    }
    if version.is_none()
        || body_version.and_then(Value::as_str) != version
        || one(headers, "mcp-method") != msg["method"].as_str()
        || headers.keys().any(|k| k.as_str().starts_with("mcp-param-"))
    {
        return false;
    }
    let expected = match msg["method"].as_str() {
        Some("tools/call" | "prompts/get") => params["name"].as_str(),
        Some("resources/read") => params["uri"].as_str(),
        _ => return !headers.contains_key("mcp-name"),
    };
    expected
        .zip(one(headers, "mcp-name"))
        .is_some_and(|(name, header)| check_name(header, name))
}
async fn post(endpoint: Arc<Endpoint>, req: Request<Incoming>) -> Reply {
    let headers = req.headers();
    if one(headers, "host") != Some(&endpoint.host)
        || one(headers, "origin") != Some(&endpoint.origin)
    {
        return response(Status::FORBIDDEN, None);
    }
    let token = one(headers, "authorization")
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or_default();
    if !bool::from(token.as_bytes().ct_eq(endpoint.token.as_bytes())) {
        return response(Status::UNAUTHORIZED, None);
    }
    if req.uri() != "/mcp" {
        return response(Status::NOT_FOUND, None);
    }
    if req.method() != Method::POST {
        return response(Status::METHOD_NOT_ALLOWED, None);
    }
    if !one(headers, "content-type")
        .and_then(|v| v.split(';').next())
        .is_some_and(|ty| ty.trim().eq_ignore_ascii_case("application/json"))
    {
        return response(Status::UNSUPPORTED_MEDIA_TYPE, None);
    }
    if !accepted(headers, "application/json") || !accepted(headers, "text/event-stream") {
        return response(Status::NOT_ACCEPTABLE, None);
    }
    let (parts, body) = req.into_parts();
    let bytes = match timeout(
        Duration::from_secs(5),
        Limited::new(body, MAX_FRAME).collect(),
    )
    .await
    {
        Ok(Ok(body)) => body.to_bytes(),
        Ok(Err(_)) => return response(Status::PAYLOAD_TOO_LARGE, None),
        Err(_) => return response(Status::REQUEST_TIMEOUT, None),
    };
    let Ok(msg) = serde_json::from_slice::<Value>(&bytes) else {
        return response(
            Status::BAD_REQUEST,
            Some(rpc::error(&Value::Null, -32700, "Parse error")),
        );
    };
    if !matches_metadata(&parts.headers, &msg) {
        return response(
            Status::BAD_REQUEST,
            Some(rpc::error(&msg["id"], -32020, "HeaderMismatch")),
        );
    }
    match rpc::dispatch(rpc::Transport::Http(&endpoint.token), msg).await {
        None => response(Status::ACCEPTED, None),
        Some(reply) => {
            let code = match reply["error"]["code"].as_i64() {
                Some(-32022 | -32020 | -32600 | -32700) => Status::BAD_REQUEST,
                _ => Status::OK,
            };
            response(code, Some(reply))
        }
    }
}

pub async fn listen(port: u16, token: String) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    let host = listener.local_addr()?.to_string();
    let origin = format!("http://{host}");
    eprintln!("sirius-mcp {origin}/mcp");
    let endpoint = Arc::new(Endpoint {
        token,
        host,
        origin,
    });
    let slots = Arc::new(Semaphore::new(16));
    loop {
        let permit = slots
            .clone()
            .acquire_owned()
            .await
            .map_err(io::Error::other)?;
        let (socket, peer) = listener.accept().await?;
        if !peer.ip().is_loopback() {
            continue;
        }
        let endpoint = endpoint.clone();
        tokio::spawn(async move {
            let _slot = permit;
            let service = service_fn(move |req| {
                let endpoint = endpoint.clone();
                async move { Ok::<_, Infallible>(post(endpoint, req).await) }
            });
            let mut builder = http1::Builder::new();
            builder
                .keep_alive(false)
                .max_headers(64)
                .max_buf_size(32768)
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(5));
            let io = TokioIo::new(socket);
            let _ = timeout(
                Duration::from_secs(145),
                builder.serve_connection(io, service),
            )
            .await;
        });
    }
}
