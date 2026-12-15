//! Authenticated, local-only control channel. One request per connection.
//! No cleartext credentials on the pipe, retries of submitted requests or unbounded workers.
pub mod catalog;

/// Shared by both command-line front ends. Tool and field names stay literal.
pub fn connection_help() -> &'static str {
    sirius_i18n::t(
        "在 Sirius 设置中开启 CLI / MCP 接入后，同目录的客户端会自动连接。如已设置 SIRIUS_TOKEN，则只使用指定令牌。",
    )
}

pub fn icon_help() -> String {
    [
        "图标查询和整理需 L2。用 list_desktop_items 或 search_desktop_items 获取名称、item_id 和 position。assigned 表示手工归组，pinned 表示置顶。",
        "move_desktop_items 可跨分组移动，省略 position 时追加。reorder_desktop_items 在原面板内调序，每项须指定从 0 开始的 position。",
        "pin_desktop_items 置顶，unpin_desktop_items 取消置顶并保留归属。reset_desktop_items 恢复自动分类或移除外部引用。建议带上查询返回的 item_id，先用 preview=true 预览。",
    ].map(sirius_i18n::t).join("\n")
}
mod discovery;
mod local;
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
    io,
    path::Path,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{ClientOptions, NamedPipeServer},
    runtime::{Builder, Runtime},
    sync::{Semaphore, oneshot},
    time::{sleep, timeout},
};

pub const MAX_FRAME: usize = 1024 * 1024;
const IO: Duration = Duration::from_secs(3);
const COMMAND: Duration = Duration::from_secs(120);
const CLIENTS: usize = 8;
type Nonce = [u8; 32];
type Handler = Arc<dyn Fn(Value) -> Value + Send + Sync>;
type Signer = Hmac<Sha256>;

fn random() -> io::Result<Nonce> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)
        .map_err(|_| io::Error::other(sirius_i18n::t("系统随机数不可用")))?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut output = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(output, "{b:02x}");
    }
    output
}

pub fn generate_token() -> Result<String, String> {
    random().map(|v| hex(&v)).map_err(|e| e.to_string())
}

pub fn env_token() -> Result<String, String> {
    std::env::var("SIRIUS_TOKEN")
        .ok()
        .filter(|t| valid(t))
        .ok_or_else(|| sirius_i18n::t("请设置有效的 SIRIUS_TOKEN 环境变量").into())
}

/// Resolve at the point of use. A configured secret (including a malformed
/// one) pins the client to explicit authentication, never to another session.
pub fn local_token() -> Result<String, String> {
    if std::env::var_os("SIRIUS_TOKEN").is_some() {
        return env_token();
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    discovery::read(exe.parent().ok_or(sirius_i18n::t("无法定位程序目录"))?).map_err(|_| {
        sirius_i18n::t(
            "无法连接同目录的 Sirius。请启动主程序，在「设置 → 控制与自动化」开启 L0 本机接入。",
        )
        .into()
    })
}

fn valid(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Clone)]
struct Auth(Signer);
impl Auth {
    fn from(token: &str) -> Result<Self, String> {
        if !valid(token) {
            return Err(sirius_i18n::t("接入令牌应为 64 个十六进制字符").into());
        }
        Ok(Self(
            Signer::new_from_slice(token.as_bytes()).map_err(|_| sirius_i18n::t("无效令牌"))?,
        ))
    }
    fn address(&self) -> String {
        // Opaque namespace per key. The pipe name itself is NOT a credential.
        let tag = self.sign(b"pipe", b"", b"", b"").finalize().into_bytes();
        format!(r"\\.\pipe\SiriusWorkspace-v1-{}", hex(&tag[..16]))
    }
    fn sign(&self, label: &[u8], client: &[u8], server: &[u8], data: &[u8]) -> Signer {
        let mut mac = self.0.clone();
        for part in [b"Sirius-v1/".as_slice(), label, client, server, data] {
            mac.update(part)
        }
        mac
    }
}

struct Session {
    key: Auth,
    client: Nonce,
    server: Nonce,
}
impl Session {
    fn sign(&self, role: &[u8], data: &[u8]) -> Signer {
        self.key.sign(role, &self.client, &self.server, data)
    }
    async fn send(
        &self,
        pipe: &mut (impl AsyncWriteExt + Unpin),
        role: &[u8],
        data: &[u8],
    ) -> io::Result<()> {
        check_size(data.len())?;
        pipe.write_u32_le(data.len() as u32).await?;
        pipe.write_all(&self.sign(role, data).finalize().into_bytes())
            .await?;
        pipe.write_all(data).await
    }
    async fn receive(
        &self,
        pipe: &mut (impl AsyncReadExt + Unpin),
        role: &[u8],
    ) -> io::Result<Value> {
        let len = pipe.read_u32_le().await? as usize;
        check_size(len)?;
        let mut tag = [0; 32];
        pipe.read_exact(&mut tag).await?;
        let mut bytes = vec![0; len];
        pipe.read_exact(&mut bytes).await?;
        self.sign(role, &bytes)
            .verify_slice(&tag)
            .map_err(|_| io::Error::other(sirius_i18n::t("消息认证失败")))?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}

fn check_size(n: usize) -> io::Result<()> {
    if !(1..=MAX_FRAME).contains(&n) {
        Err(io::Error::other(sirius_i18n::t(
            "消息为空或超过 1 MiB 限制",
        )))
    } else {
        Ok(())
    }
}

fn runtime() -> io::Result<Runtime> {
    Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .max_blocking_threads(CLIENTS)
        .build()
}

async fn exchange(key: Auth, data: Vec<u8>) -> io::Result<Value> {
    let (mut pipe, session) = timeout(IO, async {
        let name = key.address();
        let mut pipe = loop {
            // SECURITY_ANONYMOUS | SECURITY_SQOS_PRESENT. The latter is added
            // by Tokio. Even a squatting server cannot impersonate this client.
            match ClientOptions::new().security_qos_flags(0).open(&name) {
                Ok(pipe) => break pipe,
                Err(e) if e.raw_os_error() == Some(231) => sleep(Duration::from_millis(10)).await,
                Err(_) => {
                    return Err(io::Error::other(sirius_i18n::t(
                        "连接失败，请检查 Sirius、授权开关和令牌",
                    )));
                }
            }
        };
        let client = random()?;
        pipe.write_all(&client).await?;
        let mut server = [0; 32];
        let mut tag = [0; 32];
        pipe.read_exact(&mut server).await?;
        pipe.read_exact(&mut tag).await?;
        let session = Session {
            key,
            client,
            server,
        };
        session
            .sign(b"server", b"")
            .verify_slice(&tag)
            .map_err(|_| io::Error::other(sirius_i18n::t("服务端认证失败")))?;
        session.send(&mut pipe, b"request", &data).await?;
        Ok::<_, io::Error>((pipe, session))
    })
    .await??;
    let reply = timeout(COMMAND + IO, session.receive(&mut pipe, b"reply")).await??;
    // Keep the server pipe open until the client has drained the response.
    let _ = timeout(IO, pipe.write_u8(1)).await;
    Ok(reply)
}

/// Asynchronous API for callers already on a Tokio runtime.
pub async fn request_async(token: &str, request: &Value) -> Result<Value, String> {
    let key = Auth::from(token)?;
    let data = serde_json::to_vec(request).map_err(|e| e.to_string())?;
    check_size(data.len()).map_err(|e| e.to_string())?;
    exchange(key, data).await.map_err(|e| {
        sirius_i18n::tf!("IPC 错误 ({e})。若写入结果未知，请沿用原 operation_id 重试。")
    })
}

/// Blocking API. Call from a worker, never the desktop UI thread.
pub fn request(token: &str, request: &Value) -> Result<Value, String> {
    let run = || {
        runtime()
            .map_err(|e| e.to_string())?
            .block_on(request_async(token, request))
    };
    if tokio::runtime::Handle::try_current().is_ok() {
        thread::scope(|scope| {
            thread::Builder::new()
                .spawn_scoped(scope, run)
                .map_err(|e| e.to_string())?
                .join()
                .map_err(|_| sirius_i18n::t("IPC 线程异常"))?
        })
    } else {
        run()
    }
}

async fn handle(
    mut pipe: NamedPipeServer,
    key: Auth,
    callback: Handler,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> io::Result<()> {
    let (session, command) = timeout(IO, async {
        let mut client = [0; 32];
        pipe.read_exact(&mut client).await?;
        let session = Session {
            key,
            client,
            server: random()?,
        };
        pipe.write_all(&session.server).await?;
        pipe.write_all(&session.sign(b"server", b"").finalize().into_bytes())
            .await?;
        let command = session.receive(&mut pipe, b"request").await?;
        Ok::<_, io::Error>((session, command))
    })
    .await??;
    let job = tokio::task::spawn_blocking(move || (callback(command), permit));
    let (reply, _permit) = timeout(COMMAND, job).await??;
    let data = match serde_json::to_vec(&reply) {
        Ok(bytes) if bytes.len() <= MAX_FRAME => bytes,
        _ => json!({"ok":false,"error":sirius_i18n::t("响应超过 1 MiB 或序列化失败，请缩小查询范围")})
            .to_string()
            .into_bytes(),
    };
    timeout(IO, session.send(&mut pipe, b"reply", &data)).await??;
    let _ = timeout(IO, pipe.read_u8()).await;
    Ok(())
}

/// Dropping the guard stops accepting requests and cancels pending pipe I/O.
/// Already-dispatched application work must check authorization when it executes.
pub struct Server {
    stop: Option<oneshot::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Drop for Server {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl Server {
    pub fn is_running(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
    }
}

pub fn serve(
    token: &str,
    callback: impl Fn(Value) -> Value + Send + Sync + 'static,
) -> Result<Server, String> {
    start(token, None, callback)
}

/// Publish only for an explicitly enabled local session. Private servers
/// (including diagnostics) use serve and remain undiscoverable.
pub fn serve_local(
    token: &str,
    directory: &Path,
    callback: impl Fn(Value) -> Value + Send + Sync + 'static,
) -> Result<Server, String> {
    start(token, Some(directory), callback)
}

fn start(
    token: &str,
    directory: Option<&Path>,
    callback: impl Fn(Value) -> Value + Send + Sync + 'static,
) -> Result<Server, String> {
    let key = Auth::from(token)?;
    let publication = directory.map(|dir| (dir.to_owned(), token.to_owned()));
    let (ready, started) = mpsc::sync_channel(1);
    let (stop, shutdown) = oneshot::channel();
    let worker = thread::Builder::new()
        .name("sirius-ipc".into())
        .spawn(move || {
            let result = (|| -> io::Result<()> {
                let rt = runtime()?;
                let listener = local::Listener::new(key.address())?;
                let pool = Arc::new(Semaphore::new(CLIENTS));
                let callback: Handler = Arc::new(callback);
                let result = rt.block_on(async {
                    let mut pipe = listener.bind(true)?;
                    let _published = publication
                        .map(|(dir, token)| discovery::publish(&dir, &token))
                        .transpose()?;
                    let _ = ready.send(Ok(()));
                    let accept = async {
                        loop {
                            let permit = pool
                                .clone()
                                .acquire_owned()
                                .await
                                .map_err(io::Error::other)?;
                            if let Err(e) = pipe.connect().await {
                                // Client closed between CreateFile and ConnectNamedPipe.
                                if matches!(e.raw_os_error(), Some(109 | 232 | 233)) {
                                    pipe = listener.bind(false)?;
                                    continue;
                                }
                                return Err(e);
                            }
                            // Keep at least one instance open across handover.
                            let next = listener.bind(false)?;
                            tokio::spawn(handle(pipe, key.clone(), callback.clone(), permit));
                            pipe = next;
                        }
                    };
                    tokio::select! {
                        biased;
                        _=shutdown=>Ok(()),
                        failure=accept=>failure,
                    }
                });
                rt.shutdown_background();
                result
            })();
            if let Err(e) = result {
                let _ = ready.try_send(Err(e.to_string()));
            }
        })
        .map_err(|e| e.to_string())?;
    let server = Server {
        stop: Some(stop),
        worker: Some(worker),
    };
    started
        .recv_timeout(IO)
        .map_err(|_| sirius_i18n::t("IPC 启动超时"))??;
    Ok(server)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn current_logon_round_trip_and_teardown() {
        let token = generate_token().unwrap();
        let server = serve(&token, |v| json!({"ok":true,"data":v})).unwrap();
        let input = json!({"tool":"示例","arguments":{"title":"a".repeat(200000)}});
        assert!(serve(&token, |_| Value::Null).is_err());
        assert_eq!(request(&token, &input).unwrap()["data"], input);
        assert!(request(&generate_token().unwrap(), &input).is_err());
        assert!(request(&token, &json!("a".repeat(MAX_FRAME))).is_err());
        drop(server);
        assert!(request(&token, &input).is_err());
        assert!(serve(&token, |_| Value::Null).is_ok());
    }

    #[test]
    fn stalled_peer_and_invalid_signature_do_not_dispatch() {
        let token = generate_token().unwrap();
        let _server = serve(&token, |v| {
            assert_eq!(v, json!(7));
            v
        })
        .unwrap();
        let rt = runtime().unwrap();
        rt.block_on(async {
            let key = Auth::from(&token).unwrap();
            let mut pipe = ClientOptions::new().open(key.address()).unwrap();
            assert_eq!(request(&token, &json!(7)).unwrap(), json!(7));
            pipe.write_all(&[0; 32]).await.unwrap();
            pipe.read_exact(&mut [0; 64]).await.unwrap();
            pipe.write_u32_le(1).await.unwrap();
            pipe.write_all(&[0; 33]).await.unwrap();
            assert!(timeout(IO, pipe.read_u8()).await.unwrap().is_err());
        });
    }
}
