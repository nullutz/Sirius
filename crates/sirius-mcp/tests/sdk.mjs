// Executed by the opt-in Rust integration test with a random, mock-only key.
import assert from "node:assert/strict"
import path from "node:path"
import { pathToFileURL } from "node:url"

const { SIRIUS_TOKEN: token, SIRIUS_MCP_EXE: exe, SIRIUS_MCP_URL: url, SIRIUS_MCP_SDK_DIR: sdk } = process.env
const moduleFor = (file) => import(pathToFileURL(path.join(sdk, "dist", "esm", "client", file)).href)
const { Client } = await moduleFor("index.js")
const { StdioClientTransport } = await moduleFor("stdio.js")
const { StreamableHTTPClientTransport } = await moduleFor("streamableHttp.js")

const deadline = setTimeout(() => process.exit(3), 30000)
const endpoint = new URL(url)
assert.equal(endpoint.hostname, "127.0.0.1")
for (const transport of [
  new StdioClientTransport({ command: exe, args: ["--stdio"], env: { SIRIUS_TOKEN: token } }),
  new StreamableHTTPClientTransport(endpoint, {
    requestInit: {
      headers: { Authorization: "Bearer " + token, Origin: endpoint.origin },
      redirect: "error"
    }
  })
]) {
  const client = new Client({ name: "sirius-integration", version: "1.0.0" }, { capabilities: {} })
  try {
    await client.connect(transport)
    assert.equal(client.getServerVersion().name, "sirius-mcp")
    const { tools } = await client.listTools()
    assert.ok(tools.some(({ name }) => name === "create_panel"))
    const { resources } = await client.listResources()
    assert.ok(resources.some(({ uri }) => uri === "sirius://monitors"))
    const { resourceTemplates } = await client.listResourceTemplates()
    assert.equal(resourceTemplates[0].uriTemplate, "sirius://panels/{id}")
    const resource = await client.readResource({ uri: "sirius://panels/4" })
    assert.equal(JSON.parse(resource.contents[0].text).revision, 21)
    const query = await client.callTool({ name: "get_topology_and_layout", arguments: {} })
    assert.equal(query.structuredContent.revision, 21)
    for (const [name, fields] of [
      ["move_desktop_items", {target_panel_id:4, position:0}],
      ["reorder_desktop_items", {position:1}],
      ["pin_desktop_items", {}],
      ["unpin_desktop_items", {}],
      ["reset_desktop_items", {}]
    ]) {
      const schema = tools.find(t => t.name === name)
      assert.equal(schema.annotations.readOnlyHint, false)
      const args = {workspace_id:2, preview:true, items:[{name:"编辑器.lnk", source_panel_id:3, ...fields}]}
      const result = await client.callTool({name, arguments:args})
      assert.equal(result.isError, false)
      assert.deepEqual(result.structuredContent.data,{tool:name, arguments:args})
    }
    const write = await client.callTool({
      name: "create_panel",
      arguments: { title: "测试", operation_id: "sdk-1", expected_revision: 21 }
    })
    assert.equal(write.isError, false)
    assert.equal(write.structuredContent.data.arguments.title, "测试")
    const denied = await client.callTool({
      name: "run_action",
      arguments: { action_id: "test", operation_id: "sdk-2", expected_revision: 21 }
    })
    assert.equal(denied.isError, true)
  } finally {
    await client.close()
  }
}
clearTimeout(deadline)
