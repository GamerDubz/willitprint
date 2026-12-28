// The marketplace files for Claude and Codex: they parse, belong together, have the version of Cargo.toml, and start the server.
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { delimiter, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path) => readFileSync(join(root, path), "utf8");
const must = (ok, text) => {
  if (!ok) throw new Error(text);
};
const version = /^version = "(.+)"/m.exec(read("Cargo.toml"))[1];
const [claude, codex] = [".claude-plugin", ".codex-plugin"].map((d) => JSON.parse(read(`${d}/plugin.json`)));
const name = claude.name;
for (const p of [claude, codex]) must(p.name === name && p.version === version, `plugin.json: ${p.name} ${p.version}, Cargo.toml: ${version}`);
for (const file of [".claude-plugin/marketplace.json", ".agents/plugins/marketplace.json"]) must(JSON.parse(read(file)).plugins.some((p) => p.name === name), `${file} does not have ${name}`);
const server = JSON.parse(read(".mcp.json")).mcpServers[name];
must(server.args.includes("mcp"), ".mcp.json does not start the server");
// Starts the server as the plugin does, with the program that was built here.
const hello = { jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "test", version: "1" } } };
const PATH = join(root, "target/release") + delimiter + (process.env.PATH ?? process.env.Path);
const run = spawnSync(server.command, server.args, { input: JSON.stringify(hello) + "\n", env: { ...process.env, PATH, Path: PATH }, encoding: "utf8", timeout: 20000 });
const answer = (run.stdout ?? "").split("\n").find((l) => l.startsWith("{"));
must(answer, `${server.command} ${server.args.join(" ")} does not answer: ${run.error ?? run.stderr}`);
const info = JSON.parse(answer).result.serverInfo;
must(info.name === name && info.version === version, `the server is ${info.name} ${info.version}`);
if (existsSync(join(root, "npm/package.json"))) must(JSON.parse(read("npm/package.json")).version === version, "npm/package.json has another version");
const skills = readdirSync(join(root, "skills"));
for (const skill of skills) {
  const text = read(`skills/${skill}/SKILL.md`).replaceAll("\r", "");
  must(text.startsWith(`---\nname: ${skill}\ndescription: `) && text.indexOf("\n---\n", 4) > 0, `skills/${skill}/SKILL.md has a wrong head`);
}
console.log(`Plugin ${name} ${version}: ${skills.length} skill${skills.length > 1 ? "s" : ""}, 1 server.`);
