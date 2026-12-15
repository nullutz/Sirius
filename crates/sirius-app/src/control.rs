//! Local access. Tokens, local paths and approvals stay out of the
//! workspace, undo, snapshots, request receipts and logs.
use super::*;
use dispatch::{Command, read, resource};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sirius_automation::{Grant, Preview};
use sirius_i18n::{t as tr, tf};
use std::{path::Path, time::Duration};
mod access;
mod dispatch;
mod items;
mod local;
#[cfg(test)]
mod tests;
mod workflow;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct History {
    events: Vec<EventRecord>,
    receipts: Vec<Receipt>,
}
#[derive(Clone, Serialize, Deserialize)]
struct EventRecord {
    revision: u64,
    source: String,
    tool: String,
    at_ms: u64,
}
#[derive(Clone, Serialize, Deserialize)]
struct Receipt {
    key: String,
    digest: String,
    response: Value,
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(64), |mut s, b| {
        write!(&mut s, "{b:02x}").unwrap();
        s
    })
}
fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}
impl History {
    pub fn valid(&self) -> bool {
        self.events.len() <= 128
            && self.receipts.len() <= 128
            && self.receipts.iter().all(|r| {
                r.key.len() == 64 && r.digest.len() == 64 && r.response["revision"].is_u64()
            })
    }
    pub fn local(&mut self, revision: u64) {
        if self.events.last().is_none_or(|e| e.revision != revision) {
            self.event(revision, "desktop", "edit")
        }
    }
    pub(crate) fn event(&mut self, revision: u64, source: &str, tool: &str) {
        self.events.push(EventRecord {
            revision,
            source: source.into(),
            tool: tool.into(),
            at_ms: stamp() as u64,
        });
        if self.events.len() > 128 {
            self.events.remove(0);
        }
    }
    fn replay(&self, key: &str, digest: &str) -> Result<Option<Value>, String> {
        if let Some(receipt) = self.receipts.iter().find(|r| r.key == key) {
            if receipt.digest != digest {
                return Err(tr("operation_id 已用于其他请求").into());
            }
            return Ok(Some(receipt.response.clone()));
        }
        Ok(None)
    }
    fn record(&mut self, tool: &str, key: String, digest: String, response: Value) {
        self.event(response["revision"].as_u64().unwrap(), "ipc", tool);
        self.receipts.push(Receipt {
            key,
            digest,
            response,
        });
        if self.receipts.len() > 128 {
            self.receipts.remove(0);
        }
    }
}

pub struct Call {
    generation: u64,
    request: Value,
    start: Instant,
    channel: Sender<Value>,
}
#[derive(Default)]
pub struct Control {
    server: Option<sirius_ipc::Server>,
    token: String,
    generation: u64,
    // The index can change without any workspace revision being committed.
    item_epoch: u64,
    // A temporarily unavailable listener must not erase the user's opt-in.
    opted_in: bool,
    widgets: bool,
    layout: bool,
    file_moves: bool,
    actions: BTreeMap<String, local::Action>,
    grants: BTreeMap<Id, Grant>,
    next: Id,
    previews: BTreeMap<String, (Instant, Preview)>,
    pending: Option<(u64, Sender<Value>, Value)>,
    moving: bool,
    workflows: BTreeMap<(Id, bool), String>,
    workflow_queue: Vec<workflow::Pending>,
}
fn fail(reason: &str) -> Value {
    json!({"ok":false,"error":reason})
}
fn success(revision: u64, data: Value) -> Value {
    json!({"ok":true,"revision":revision,"data":data})
}

impl Control {
    pub fn diagnostic_session(&mut self, sink: Sink) -> Result<String, String> {
        self.start(sink, None)?;
        Ok(self.diagnostic_grants())
    }
    fn diagnostic_grants(&mut self) -> String {
        self.widgets = true;
        self.layout = true;
        self.token.clone()
    }
    pub fn connected(&self) -> bool {
        self.server.as_ref().is_some_and(|s| s.is_running())
    }
    pub fn invalidate_items(&mut self) {
        self.item_epoch = self.item_epoch.wrapping_add(1);
    }
    fn disconnect(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.server = None;
        self.token.clear();
    }
    pub fn stop(&mut self) {
        self.disconnect();
        self.opted_in = false;
        self.widgets = false;
        self.layout = false;
        self.file_moves = false;
        self.previews.clear();
        self.grants.clear();
        self.actions.clear();
        self.clear_workflows();
    }
    fn start(&mut self, sink: Sink, directory: Option<&Path>) -> Result<(), String> {
        if self.server.is_some() {
            return Err(tr("请先关闭已有连接").into());
        }
        let token = sirius_ipc::generate_token()?;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let dispatch = move |request| {
            let (channel, rx) = std::sync::mpsc::channel();
            sink.send(Reply::Control(Call {
                generation,
                request,
                start: Instant::now(),
                channel,
            }));
            rx.recv_timeout(Duration::from_secs(115))
                .unwrap_or_else(|_| fail(tr("未能及时收到回复，请查询修订和历史")))
        };
        let server = match directory {
            Some(dir) => sirius_ipc::serve_local(&token, dir, dispatch),
            None => sirius_ipc::serve(&token, dispatch),
        }?;
        self.token = token;
        self.server = Some(server);
        Ok(())
    }
    pub fn ack(&mut self, revision: u64, ok: bool) {
        if self.pending.as_ref().is_some_and(|v| v.0 <= revision)
            && let Some((_, tx, response)) = self.pending.take()
        {
            let _ = tx.send(if ok {
                response
            } else {
                fail(tr("保存失败，未确认提交。请检查本地配置状态"))
            });
        }
    }
    fn authorize(&self, tool: &str) -> Result<(), String> {
        let granted = match tool {
            "read_resource" | "get_topology_and_layout" | "list_workspaces" | "list_actions" => {
                true
            }
            "upsert_widget_content" => self.widgets,
            "preview_move" | "confirm_move" => self.file_moves,
            "run_action" => !self.actions.is_empty(),
            "create_workspace"
            | "switch_workspace"
            | "create_panel"
            | "update_panel"
            | "delete_panel"
            | "list_desktop_items"
            | "search_desktop_items"
            | "move_desktop_items"
            | "reorder_desktop_items"
            | "pin_desktop_items"
            | "reset_desktop_items"
            | "unpin_desktop_items"
            | "organize_desktop_items"
            | "snapshot_layout"
            | "restore_layout"
            | "delete_layout_snapshot"
            | "undo_last_transaction"
            | "batch" => self.layout,
            _ => false,
        };
        granted
            .then_some(())
            .ok_or_else(|| tr("未授权此操作，请检查本机权限").into())
    }
}
impl App {
    pub fn handle_call(&mut self, call: Call) {
        let tx = call.channel.clone();
        match self.dispatch(call) {
            Err(e) => {
                let _ = tx.send(fail(&e));
            }
            Ok(Some(v)) => {
                let _ = tx.send(v);
            }
            Ok(None) => {}
        }
    }
    fn check_call(&self, call: &Call) -> Result<(), String> {
        if self.control.generation != call.generation
            || !self.control.connected()
            || call.start.elapsed() > Duration::from_secs(10)
            || !self.running
        {
            return Err(tr("连接未授权或请求已过期").into());
        }
        Ok(())
    }
    fn check_editable(&self) -> Result<(), String> {
        if self.guard.frozen()
            || self.drag.is_some()
            || self.panels.values().any(|p| p.editor.is_some())
            || self.settings.as_ref().is_some_and(|s| s.previewing())
        {
            return Err(tr("正在交互或变更显示器，暂时不能写入").into());
        }
        Ok(())
    }
    fn record_write(
        &mut self,
        tool: &str,
        base: Arc<Workspace>,
        receipt: (String, String),
        channel: Sender<Value>,
        data: Value,
    ) {
        let revision = self.revision + 1;
        let response = success(revision, data);
        self.session
            .history
            .record(tool, receipt.0, receipt.1, response.clone());
        self.control.pending = Some((revision, channel, response));
        if tool == "undo_last_transaction" {
            self.sink.invalidate_pins();
        }
        self.changed(Some(&base));
        if tool == "organize_desktop_items" {
            let _ = self.index.send(Request::Refresh);
        }
    }
    fn dispatch(&mut self, call: Call) -> Result<Option<Value>, String> {
        self.check_call(&call)?;
        let cmd: Command = read(&call.request)?;
        let a = &cmd.arguments;
        let name = cmd.tool.as_str();
        sirius_ipc::catalog::command(name, a.clone())?;
        let preview = name == "organize_desktop_items" && a["preview"] == true;
        if !preview || a.get("groups").is_some() {
            self.control.authorize(name)?;
        }
        let query = |uri| resource(&self.session, &self.topo, uri);
        let result = match name {
            "list_desktop_items" | "search_desktop_items" => {
                return self.start_items(cmd, call, None);
            }
            name if items::is_change(name) && a["preview"] == true => {
                return self.start_items(cmd, call, None);
            }
            "read_resource" => query(a["uri"].as_str().ok_or(tr("缺少资源标识"))?)?,
            "list_workspaces" => query("sirius://workspaces")?,
            "list_actions" => {
                json!({"actions":self.control.actions.keys().collect::<Vec<_>>(),"root_ids":self.control.grants.keys().filter(|_|self.control.file_moves).collect::<Vec<_>>()})
            }
            "get_topology_and_layout" => {
                json!({"workspace_id":self.state().spaces.id,"locked":self.state().locked,
                "frozen":self.guard.frozen(),"monitors":query("sirius://monitors")?,"panels":query("sirius://panels")?,
                "snapshots":self.state().spaces.snapshots.keys().collect::<Vec<_>>()})
            }
            "organize_desktop_items" if preview => {
                let mut next = self.state().clone();
                let mut report = dispatch::organize(&mut next, a)?;
                if !self.ready {
                    return Err(tr("请等文件索引完成后预览").into());
                }
                // Index rows outside folder mirrors already represent the full
                // desktop plus pins. Compute aggregate counts off the UI thread.
                let rows = self
                    .panels
                    .iter()
                    .filter(|(id, _)| self.state().group(**id))
                    .flat_map(|(&id, p)| p.rows.iter().cloned().map(move |r| (id, r)))
                    .collect::<Vec<_>>();
                let revision = self.revision;
                std::thread::spawn(move || {
                    let rules = sirius_index::Rules::compile(&next.rules).unwrap_or_default();
                    let mut counts = BTreeMap::<Id, usize>::new();
                    let mut moved = 0;
                    for (old, row) in rows {
                        let id = if row.assigned {
                            old
                        } else {
                            rules
                                .classify(&row.entry)
                                .or_else(|| {
                                    let kind = Kind::Builtin(sirius_index::builtin(&row.entry));
                                    next.panels.iter().find(|p| p.kind == kind).map(|p| p.id)
                                })
                                .unwrap_or(old)
                        };
                        *counts.entry(id).or_default() += 1;
                        moved += usize::from(old != id);
                    }
                    report["reassigned"] = moved.into();
                    report["groups"]=json!(next.panels.iter().filter(|p|next.group(p.id)).map(|p|json!({"panel_id":p.id,"count":counts.get(&p.id).copied().unwrap_or(0)})).collect::<Vec<_>>());
                    let _ = call.channel.send(success(revision, report));
                });
                return Ok(None);
            }
            "preview_move" => {
                self.preview_move(a, call.channel)?;
                return Ok(None);
            }
            _ => {
                if self.save_error || self.control.pending.is_some() || self.control.moving {
                    return Err(tr("有操作尚未保存，请稍后重试").into());
                }
                let id = a["operation_id"].as_str().ok_or(tr("缺少操作标识"))?;
                if id.len() > 128 || id.trim().is_empty() {
                    return Err(tr("操作标识无效").into());
                }
                let key = digest(id.as_bytes());
                let hash = digest(&serde_json::to_vec(&call.request).map_err(|_| tr("无效请求"))?);
                if let Some(v) = self.session.history.replay(&key, &hash)? {
                    return Ok(Some(v));
                }
                if a["expected_revision"].as_u64() != Some(self.revision) {
                    return Err(tr("修订已过期，请重新读取布局").into());
                }
                self.check_editable()?;
                if items::is_change(name) {
                    return self.start_items(cmd, call, Some((key, hash)));
                }
                if matches!(name, "run_action" | "confirm_move") {
                    return self.external_effect(&cmd, key, hash, call);
                }
                let tool = cmd.tool.clone();
                let base = self.session.live.clone();
                let data = dispatch::transact(&self.control, &mut self.session, &self.topo, cmd)?;
                self.record_write(&tool, base, (key, hash), call.channel, data);
                return Ok(None);
            }
        };
        Ok(Some(success(self.revision, result)))
    }
}
