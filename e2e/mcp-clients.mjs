// Proves that the MCP server of LibreConta works with the official client libraries of MCP,
// version 1 (@modelcontextprotocol/sdk) and version 2 (@modelcontextprotocol/client), over HTTP and
// over the local program (`libreconta-server --mcp`). On each way a client connects, lists the
// tools, reads who has not paid (the same answer on every way) and is told of a mistake.
//
// It needs Node 22.15 or newer, a running LibreConta with a company (use a test copy: the script
// makes a key, and deletes it at the end), and the two libraries in a folder outside the repository:
//
//   npm install --prefix /a/folder @modelcontextprotocol/client@2.6.0 @modelcontextprotocol/sdk@1.32.3
//
// Run it with the folder of the libraries, the program and its folder of data:
//
//   MCP_CLIENTS=/a/folder LIBRECONTA_PROGRAM=/path/to/libreconta-server LIBRECONTA_DATA=/path/to/data \
//   LIBRECONTA_URL=http://127.0.0.1:7340 node e2e/mcp-clients.mjs
//
// LIBRECONTA_PASSWORD is the password of ADMIN; without it, the one of the test books.
// The exit code is 1 when something fails.
import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const need = (name) => {
  if (process.env[name]) return process.env[name];
  console.error(`Set ${name}. The comment at the top of this file says how to run it.`);
  process.exit(1);
};
const folder = resolve(need("MCP_CLIENTS"));
const program = need("LIBRECONTA_PROGRAM");
const data = need("LIBRECONTA_DATA");
const url = (process.env.LIBRECONTA_URL ?? "http://127.0.0.1:7340").replace(/\/$/, "");

// The libraries are looked for from their folder, as if this file stood there.
const beside = pathToFileURL(join(folder, "here.mjs")).href;
registerHooks({
  resolve: (name, context, next) => next(name, context.parentURL === import.meta.url && name.startsWith("@modelcontextprotocol/") ? { ...context, parentURL: beside } : context),
});
const two = await import("@modelcontextprotocol/client");
const twoLocal = await import("@modelcontextprotocol/client/stdio");
const one = await import("@modelcontextprotocol/sdk/client/index.js");
const oneHttp = await import("@modelcontextprotocol/sdk/client/streamableHttp.js");
const oneLocal = await import("@modelcontextprotocol/sdk/client/stdio.js");

const ask = async (path, options) => {
  const response = await fetch(url + path, { ...options, signal: AbortSignal.timeout(30000) });
  const text = await response.text();
  if (!response.ok) throw new Error(`${options.method ?? "GET"} ${path}: ${response.status} ${text}`);
  return { response, body: JSON.parse(text) };
};
const json = { "Content-Type": "application/json", Origin: url };
const signed = await ask("/api/login", { method: "POST", headers: json, body: JSON.stringify({ name: "ADMIN", password: process.env.LIBRECONTA_PASSWORD ?? "parola-de-test" }) });
const session = { ...json, cookie: signed.response.headers.get("set-cookie").split(";")[0], "X-Session": signed.body.proof };
const admin = async (method, path, body) => (await ask(path, { method, headers: session, body: body && JSON.stringify(body) })).body;

// The key of an assistant that only reads.
const { users } = await admin("GET", "/api/automation/keys");
const { key, secret } = await admin("POST", "/api/automation/keys", { name: `mcp-clients ${new Date().toISOString()}`, kind: "assistant", user: users.find((u) => u.name === "ADMIN").id, rights: {}, per_minute: 6000 });
const headers = { Authorization: `Bearer ${secret}` };

let failed = 0;
let first;
let company;
const way = async (label, client, transport, version) => {
  try {
    await client.connect(transport);
    const tools = (await client.listTools()).tools.map((tool) => tool.name);
    for (const name of ["unpaid", "list_entries"]) assert.ok(tools.includes(name), `the tool ${name} is missing`);
    const answer = await client.callTool({ name: "unpaid", arguments: { company, direction: "out" } });
    assert.ok(!answer.isError, answer.content.at(-1).text);
    const owed = JSON.parse(answer.content.at(-1).text);
    assert.ok(Array.isArray(owed.partners), `no list of partners: ${answer.content.at(-1).text}`);
    assert.deepEqual(owed, (first ??= owed), "not the answer of the first way");
    const mistake = await client.callTool({ name: "list_entries", arguments: { company } });
    assert.equal(mistake.isError, true, "the mistake was not told");
    const spoken = client.getNegotiatedProtocolVersion?.();
    if (version) assert.equal(spoken, version);
    console.log(`passed  ${label}: ${tools.length} tools, ${owed.partners.length} partners owe ${owed.unpaid}${spoken ? `, protocol ${spoken}` : ""}`);
  } catch (error) {
    failed += 1;
    console.log(`FAILED  ${label}: ${error.message}`);
  } finally {
    await client.close().catch((error) => console.log(`        ${label} did not close: ${error.message}`));
  }
};

try {
  const [firm] = (await ask("/api/v1/companies", { headers })).body.data;
  assert.ok(firm, "there is no company to read");
  company = firm.code;
  const overHttp = () => [new URL(`${url}/mcp`), { requestInit: { headers } }];
  const local = () => ({ command: program, args: ["--mcp", "--data", data], env: { LIBRECONTA_KEY: secret } });

  for (const [label, mode, version] of [["negotiated", "auto"], ["pinned", { pin: "2026-07-28" }, "2026-07-28"]]) {
    const client = () => new two.Client({ name: "mcp-clients", version: "2" }, { versionNegotiation: { mode } });
    await way(`version 2, HTTP, ${label}`, client(), new two.StreamableHTTPClientTransport(...overHttp()), version);
    await way(`version 2, local program, ${label}`, client(), new twoLocal.StdioClientTransport(local()), version);
  }
  const client = () => new one.Client({ name: "mcp-clients", version: "1" });
  await way("version 1, HTTP", client(), new oneHttp.StreamableHTTPClientTransport(...overHttp()));
  await way("version 1, local program", client(), new oneLocal.StdioClientTransport(local()));
} finally {
  await admin("DELETE", `/api/automation/keys/${key.id}`);
}
console.log(failed ? `${failed} of 6 ways failed` : "all 6 ways passed");
process.exitCode = failed ? 1 : 0;
