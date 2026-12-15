// Optional local Codex app-server test. No conversation turns or model requests.
// Requires a disposable Sirius session created by the app's test harness.
import assert from "node:assert/strict"
import { spawn } from "node:child_process"
import { once } from "node:events"
import { mkdtemp, mkdir, writeFile, rm } from "node:fs/promises"
import { tmpdir } from "node:os"
import path from "node:path"
import { createInterface } from "node:readline"
import { setTimeout as delay } from "node:timers/promises"

export async function verifyCodex({ client, bridge, token, revision }) {
  assert.ok(path.isAbsolute(client) && path.isAbsolute(bridge))
  assert.match(token, /^[a-f0-9]{64}$/)
  const root = await mkdtemp(path.join(tmpdir(), "sirius-codex-"))
  const work = path.join(root, "workspace")
  const home = path.join(root, "state")
  let child
  let closed
  try {
    await mkdir(work)
    await mkdir(home)
    const scratch = path.join(root, "temp")
    await mkdir(scratch)
    // The MCP harness knows only the bridge path. No token forwarding or
    // access to auth or project files from the user's regular profile.
    await writeFile(path.join(home, "config.toml"), [
      'check_for_update_on_startup = false',
      'model_provider = "local_test"',
      'model = "local-mcp-check"',
      'chatgpt_base_url = "http://127.0.0.1:1"',
      '[model_providers.local_test]',
      'name = "Local test"',
      'base_url = "http://127.0.0.1:1/v1"',
      'wire_api = "responses"',
      '[analytics]',
      'enabled = false',
      '[mcp_servers.sirius]',
      'command = ' + JSON.stringify(bridge.startsWith("\\\\?\\") ? bridge.slice(4) : bridge),
    ].join("\n"), { flag: "wx" })
    const env = {
      CODEX_HOME: home, HOME: root, USERPROFILE: root, TMP: scratch, TEMP: scratch,
      LOCALAPPDATA: root, APPDATA: root,
      HTTP_PROXY: "http://127.0.0.1:1", HTTPS_PROXY: "http://127.0.0.1:1",
      NO_PROXY: "localhost,127.0.0.1"
    }
    for (const key of ["PATH","SystemRoot","WINDIR","SystemDrive","ComSpec","PATHEXT"]) {
      if (process.env[key]) env[key] = process.env[key]
    }
    child = spawn(client, ["app-server", "--stdio"], {
      cwd: work, windowsHide: true, env, stdio: ["pipe","pipe","pipe"]
    })
    closed = new Promise(resolve => child.once("close", resolve))
    child.stderr.resume()
    await once(child, "spawn")
    const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]()
    let id = 0
    const send = m => child.stdin.write(JSON.stringify(m) + "\n")
    const request = async (method, params) => {
      send({ id: ++id, method, params })
      for (;;) {
        const { value, done } = await lines.next()
        if (done) throw Error("Codex disconnected during " + method)
        const msg = JSON.parse(value)
        if (msg.method && msg.id != null) throw Error("Unexpected server request: " + msg.method)
        if (msg.id !== id) continue
        if (msg.error) throw Error(method + ": " + msg.error.message.replaceAll(token,"[redacted]"))
        return msg.result
      }
    }
    const check = async () => {
      await request("initialize", {clientInfo:{ name:"sirius_test",version:"1.0.0" }})
      send({ method: "initialized" })
      const { thread } = await request("thread/start", {
        ephemeral: true, cwd: work, sandbox: "read-only", approvalPolicy: "on-request"
      })
      const threadId = thread.id
      let tools
      for (let n=0; n<40; n++) {
        const { data } = await request("mcpServerStatus/list", { threadId, serverName: "sirius" })
        const server = data.find(s => s.name === "sirius")
        if (server?.runtimeStatus === "failed") throw Error("Codex rejected Sirius MCP initialization")
        tools = server?.tools
        if (tools?.get_topology_and_layout) break
        await delay(150)
      }
      assert.ok(tools?.get_topology_and_layout && tools?.upsert_widget_content && tools?.undo_last_transaction)
      const call = async (tool, args={}, expected=revision) => {
        const reply = await request("mcpServer/tool/call", {threadId,server:"sirius",tool,arguments:args})
        assert.ok(!reply.isError && reply.structuredContent?.ok, "Codex tool failed: " + tool)
        assert.equal(reply.structuredContent.revision, expected)
        return reply.structuredContent.data
      }
      const initial = await call("get_topology_and_layout")
      assert.ok(initial.monitors.length && initial.panels.length)
      await call("organize_desktop_items", {preview:true})
      assert.deepEqual(await call("get_topology_and_layout"),initial)
      console.error("PASS Codex app-server: discovery, layout, dry run, unchanged revision")
      // Only test input is injected on the private desktop. The client reads
      // and writes application state through the advertised MCP interfaces.
      const readResource = async (uri, expected) => {
        const r = await request("mcpServer/resource/read", {threadId,server:"sirius",uri})
        assert.equal(r.contents[0].uri, uri)
        const result = JSON.parse(r.contents[0].text)
        assert.ok(result.ok)
        assert.equal(result.revision, expected)
        return result.data
      }
      const batch = {
        operation_id: "codex-workspace", expected_revision: revision,
        commands: [
          {tool:"create_workspace", arguments:{name:"Codex 研发",template:"coding"}},
          {tool:"create_panel", arguments:{title:"研发笔记"}},
          {tool:"organize_desktop_items", arguments:{
            preview:false, groups:[{panel_title:"研发笔记", extensions:["txt"]}]
          }},
          {tool:"upsert_widget_content", arguments:{
            title:"当天任务",
            components:[
              {type:"ProgressBar",value:0},
              {type:"Checklist",items:[{id:"review",text:"核对研发笔记",checked:false}]}
            ]
          }}
        ]
      }
      const result = await call("batch",batch,revision+1)
      assert.deepEqual(await call("batch",batch,revision+1),result)
      const workspace = await call("get_topology_and_layout",{},revision+1)
      assert.equal(workspace.workspace_id,result[0].workspace_id)
      assert.ok(workspace.panels.some(p=>p.panel_id===result[1].panel_id && p.title==="研发笔记"))
      const uri="sirius://panels/"+result[3].panel_id
      const todo = await readResource(uri,revision+1)
      assert.equal(todo.components[1].items[0].checked,false)
      const events=createInterface({input:process.stdin})
      const replies=events[Symbol.asyncIterator]()
      const desktop = async event => {
        process.stdout.write(event+"\n")
        const ack=await replies.next()
        assert.equal(ack.value,"ok","isolated desktop did not complete "+event)
      }
      try {
        await desktop("click")
        const changed=await readResource(uri,revision+2)
        assert.equal(changed.components[1].items[0].checked,true)
        assert.equal(changed.components[0].value,1)
        await desktop("undo")
        const restored=await call("get_topology_and_layout",{},revision+3)
        assert.deepEqual(restored,initial)
        assert.ok(!(await call("list_workspaces",{},revision+3)).some(w=>w.workspace_id===workspace.workspace_id))
        const history=await readResource("sirius://history",revision+3)
        assert.deepEqual(history.transactions.slice(-3).map(t=>t.tool),["batch","checklist","edit"])
        // A retry after local undo must not restore the deleted workspace.
        assert.deepEqual(await call("batch",batch,revision+1),result)
        assert.deepEqual(await call("get_topology_and_layout",{},revision+3),initial)
      } finally {
        events.close()
        process.stdin.pause()
      }
      console.error("PASS Codex app-server: workspace, 100 references, task click, progress, local undo and idempotent retry")
      for (const name of ["list_desktop_items","search_desktop_items","move_desktop_items","reorder_desktop_items",
        "pin_desktop_items","unpin_desktop_items","reset_desktop_items"]) {
        assert.ok(tools[name], "Codex did not discover " + name)
      }
      const base = revision + 3
      const workspace_id = initial.workspace_id
      // A save acknowledgement can precede the new index. Only retry reads
      // reporting a transient index change, never the modifying calls.
      const readIcons = async (args, expected) => {
        const tool = args.query == null ? "list_desktop_items" : "search_desktop_items"
        for (let attempt = 0; ; attempt++) {
          const r = await request("mcpServer/tool/call", {threadId,server:"sirius",tool,arguments:args})
          const result = r.structuredContent
          if (r.isError && result?.error?.includes("索引") && attempt < 30) {
            await delay(100)
            continue
          }
          assert.ok(!r.isError && result?.ok, "Codex icon query failed: " + tool)
          assert.equal(result.revision, expected)
          assert.equal(result.data.workspace_id, workspace_id)
          return result.data
        }
      }
      const exact = async (name, expected) => {
        const result = await readIcons({query:name, match:"exact"}, expected)
        assert.equal(result.total, 1)
        assert.equal(result.items[0].name, name)
        return result.items[0]
      }
      // Leave the first report in place so a move of the second does not
      // change the peer's position. Exclude the earlier rename fixture.
      const reports = await readIcons({query:".txt",match:"suffix",kind:"file",assigned:false,pinned:false,limit:200}, base)
      const candidates = reports.items.filter(i => /^报告-\d{3}\.txt$/.test(i.name) && i.desktop && !i.missing)
      const [peer,icon] = candidates
      assert.ok(icon)
      assert.equal(icon.assigned,false)
      assert.equal(icon.pinned,false)
      assert.match(icon.item_id, /^[a-f0-9]{64}$/)
      assert.equal(peer.panel_id,icon.panel_id)
      assert.ok(peer.position < icon.position)
      const source = await readIcons({panel_id:icon.panel_id,kind:"file",assigned:false,limit:200}, base)
      for (const item of [icon,peer]) {
        assert.deepEqual(source.items.find(i => i.item_id === item.item_id),item)
      }
      const target = await exact("报告-001.rs",base)
      assert.notEqual(target.panel_id,icon.panel_id)
      const firstTwo = async expected => (await readIcons({panel_id:target.panel_id,limit:2},expected)).items
      const original = await firstTwo(base)
      assert.equal(original.length,2)
      assert.ok(original.every(i=>!i.pinned))
      const selection = {name:icon.name, item_id:icon.item_id, source_panel_id:icon.panel_id, target_panel_id:target.panel_id, position:0}
      const plan = {workspace_id, preview:true, items:[selection]}
      const preview = await call("move_desktop_items", plan, base)
      assert.equal(preview.preview, true)
      assert.equal(preview.changes_files, false)
      assert.equal(preview.count, 1)
      for (const [key,value] of Object.entries({...selection, assigned:true, pinned:false})) {
        assert.equal(preview.items[0][key],value)
      }
      assert.deepEqual(await exact(icon.name,base),icon)

      const move = {...plan, preview:false, expected_revision:base, operation_id:"codex-icon-move"}
      const moved = await call("move_desktop_items",move,base+1)
      assert.deepEqual(moved,{...preview,preview:false})
      assert.deepEqual(await call("move_desktop_items",move,base+1),moved)
      const assigned = await exact(icon.name,base+1)
      assert.equal(assigned.item_id,icon.item_id)
      assert.equal(assigned.panel_id,target.panel_id)
      assert.equal(assigned.assigned,true)
      assert.equal(assigned.pinned,false)
      assert.equal(assigned.position,0)
      assert.deepEqual((await firstTwo(base+1))[0],assigned)
      assert.deepEqual(await exact(peer.name,base+1),peer)

      const change = async (op,step,fields={}) => {
        const tool = op + "_desktop_items"
        const args = { workspace_id, preview:true,
          items:[{name:icon.name, item_id:icon.item_id, source_panel_id:target.panel_id, ...fields}] }
        const expected = base + step
        const plan = await call(tool,args,expected-1)
        assert.equal(plan.preview,true)
        assert.equal(plan.changes_files,false)
        const result = await call(tool,{...args, preview:false,
          expected_revision:expected-1, operation_id:"codex-icon-"+op},expected)
        assert.deepEqual(result,{...plan,preview:false})
        const actual = await exact(icon.name,expected)
        const report = result.items[0]
        assert.equal(report.target_panel_id,actual.panel_id)
        assert.equal(report.item_id,actual.item_id)
        assert.equal(report.assigned,actual.assigned)
        assert.equal(report.pinned,actual.pinned)
        assert.equal(report.position,actual.position)
        return actual
      }
      const reordered = await change("reorder",2,{position:1})
      assert.deepEqual(reordered,{...assigned,position:1})
      assert.deepEqual(await firstTwo(base+2),[original[0],reordered])
      const pinned = await change("pin",3)
      assert.deepEqual(pinned,{...assigned,pinned:true})
      const top = await readIcons({panel_id:target.panel_id,assigned:true,pinned:true},base+3)
      assert.deepEqual(top.items,[pinned])
      const unpinned = await change("unpin",4)
      assert.deepEqual(unpinned,reordered)
      assert.deepEqual(await firstTwo(base+4),[original[0],reordered])
      const reset = await change("reset",5)
      assert.deepEqual(reset,icon)
      assert.deepEqual(await firstTwo(base+5),original)
      assert.deepEqual(await exact(peer.name,base+5),peer)
      // Group membership is restored. The target keeps its manual sort mode.
      const expectedPanels = initial.panels.map(p=>p.panel_id===target.panel_id ? {...p,sort:"Manual"} : p)
      assert.deepEqual(await call("get_topology_and_layout",{},base+5),{...initial,panels:expectedPanels})
      console.error("PASS Codex app-server: icon list, exact search, preview, positioned move, idempotent retry, reorder, pin, unpin in place and reset")
      await request("thread/unsubscribe", { threadId })
    }
    let timeout
    try {
      await Promise.race([check(), new Promise((_,reject) => {
        timeout = setTimeout(() => reject(Error("Codex MCP test timeout")), 32000)
      })])
    } finally {
      clearTimeout(timeout)
    }
  } finally {
    if (child) {
      child.stdin.end()
      const timer = setTimeout(() => child.kill(), 2000)
      await closed
      clearTimeout(timer)
    }
    await rm(root, {recursive:true,force:true,maxRetries:5})
  }
}
