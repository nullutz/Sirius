// Only invoked by the opt-in, isolated Windows app diagnostic. Uses the real
// application, real control protocol and a disposable workspace and credential.
import assert from "node:assert/strict"
import { spawn } from "node:child_process"
import { once } from "node:events"
import path from "node:path"
import { createInterface } from "node:readline"
import { pathToFileURL } from "node:url"

const { SIRIUS_MCP_SDK_DIR: sdk, SIRIUS_TOKEN: token, SIRIUS_MCP_EXE: exe } = process.env
const env = { SIRIUS_TOKEN: token }
const load = file => import(pathToFileURL(path.join(sdk, "dist", "esm", "client", file)).href)
const { Client } = await load("index.js")
const { StdioClientTransport } = await load("stdio.js")
const { StreamableHTTPClientTransport } = await load("streamableHttp.js")

async function verify(transport, key) {
  const client = new Client({ name: "sirius-application-test", version: "1.0.0" }, { capabilities: {} })
  const tool = async (name, args = {}) => {
    const output = await client.callTool({ name, arguments: args })
    assert.equal(output.isError, !output.structuredContent.ok)
    return output.structuredContent
  }
  const read = async uri => JSON.parse((await client.readResource({ uri })).contents[0].text)
  try {
    await client.connect(transport)
    assert.equal(client.getServerVersion().name, "sirius-mcp")
    const { tools } = await client.listTools()
    for (const name of ["upsert_widget_content", "reorder_desktop_items", "pin_desktop_items",
      "unpin_desktop_items", "reset_desktop_items"]) assert.ok(tools.some(t => t.name === name))
    const { revision, data } = await tool("get_topology_and_layout")
    assert.ok(data.monitors.length > 0)
    assert.equal(data.frozen, false)
    const before = (await read("sirius://panels")).data
    assert.deepEqual(before, data.panels)
    const write = {
      expected_revision: revision, operation_id: key + "-create",
      title: "SDK 互操作测试", components: [{ type: "ProgressBar", value: 0.75 }]
    }
    const result = await tool("upsert_widget_content", write)
    assert.equal(result.revision, revision + 1)
    assert.deepEqual(await tool("upsert_widget_content", write), result)
    const card = await read("sirius://panels/" + result.data.panel_id)
    assert.equal(card.data.title, write.title)
    assert.deepEqual(card.data.components, write.components)
    const stale = await tool("upsert_widget_content", { ...write, operation_id: key + "-stale" })
    assert.equal(stale.ok, false)
    const denied = await tool("run_action", {
      expected_revision: result.revision, operation_id: key + "-denied", action_id: "unregistered"
    })
    assert.equal(denied.ok, false)
    const undo = await tool("undo_last_transaction", {
      expected_revision: result.revision, operation_id: key + "-undo"
    })
    assert.equal(undo.revision, revision + 2)
    assert.deepEqual((await read("sirius://panels")).data, before)
    if (key === "sdk-stdio" && process.env.SIRIUS_CODEX_TEST_EXE) {
      const { verifyCodex } = await import("./codex.mjs")
      await verifyCodex({client:process.env.SIRIUS_CODEX_TEST_EXE, bridge:exe, token, revision:undo.revision})
    }
  } finally {
    await client.close()
  }
}

let http
const deadline = setTimeout(() => {
  http?.kill()
  process.exit(3)
}, 45000)

try {
  await verify(new StdioClientTransport({ command: exe, args: ["--stdio"] }), "sdk-stdio")
  http = spawn(exe, ["--http", "0"], { env: { ...process.env, ...env }, windowsHide: true, stdio: ["ignore", "ignore", "pipe"] })
  const lines = createInterface({ input: http.stderr })
  const [endpoint] = await once(lines, "line")
  const match = /^sirius-mcp (http:\/\/127\.0\.0\.1:\d+\/mcp)$/.exec(endpoint)
  assert.ok(match)
  const url = new URL(match[1])
  await verify(new StreamableHTTPClientTransport(url, {
    requestInit: { headers: { Authorization: "Bearer " + token, Origin: url.origin }, redirect: "error" }
  }), "sdk-http")
} finally {
  http?.kill()
  clearTimeout(deadline)
}
