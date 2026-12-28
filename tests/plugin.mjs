// The marketplace files for Claude and Codex: they parse, belong together, and have the version of Cargo.toml.
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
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
for (const a of server.args) must(!a.includes("/download/") || a.includes(`/v${version}/`), `.mcp.json asks for another version than ${version}`);
if (existsSync(join(root, "npm/package.json"))) must(JSON.parse(read("npm/package.json")).version === version, "npm/package.json has another version");
const skills = readdirSync(join(root, "skills"));
for (const skill of skills) {
  const text = read(`skills/${skill}/SKILL.md`).replaceAll("\r", "");
  must(text.startsWith(`---\nname: ${skill}\ndescription: `) && text.indexOf("\n---\n", 4) > 0, `skills/${skill}/SKILL.md has a wrong head`);
}
console.log(`Plugin ${name} ${version}: ${skills.length} skill${skills.length > 1 ? "s" : ""}, 1 server.`);
