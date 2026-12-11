// The files the agent CLIs on this machine load MCP servers and skills from,
// read and changed by hand from Settings → Extensions. Text in, text out, so
// what the panel writes is exactly what the person could type themselves.

export type ServerKind = "url" | "command" | "sse" | "other";

export interface ListedServer {
  name: string;
  kind: ServerKind;
  /** The address, or the program and its arguments. */
  target: string;
}

export interface ServerDraft {
  name: string;
  transport: "url" | "command";
  url: string;
  program: string;
  args: string;
}

export const EMPTY_DRAFT: ServerDraft = { name: "", transport: "url", url: "", program: "", args: "" };

/** Where each CLI keeps the servers and skills Apex Deck can show here. */
export const CLAUDE_CONFIG = ".claude.json";
export const CODEX_CONFIG = ".codex/config.toml";
export const CLAUDE_SKILLS = ".claude/skills";
export const CODEX_SKILLS = ".codex/skills";

export function serverNameProblem(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) return "Give the server a name.";
  if (!/^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/.test(trimmed)) {
    return "Name it with letters, digits, - and _, up to 64 characters, starting with a letter or digit.";
  }
  return "";
}

export function urlProblem(url: string): string {
  const trimmed = url.trim();
  if (!/^https?:\/\/[^\s]+$/i.test(trimmed)) return "Use the server's full http:// or https:// address.";
  return "";
}

export function programProblem(program: string): string {
  const trimmed = program.trim();
  if (!trimmed) return "Give the program to run.";
  if (/\s/.test(trimmed)) return "Put the program's path in the program box and everything after it in the arguments box.";
  return "";
}

export function draftProblem(draft: ServerDraft): string {
  return serverNameProblem(draft.name) || (draft.transport === "url" ? urlProblem(draft.url) : programProblem(draft.program));
}

/** Arguments as the person typed them: spaces separate, single or double quotes hold one together. */
export function splitArgs(text: string): string[] {
  const out: string[] = [];
  let current = "";
  let quoted: string | null = null;
  let started = false;
  for (const char of text) {
    if (quoted) {
      if (char === quoted) quoted = null;
      else current += char;
      continue;
    }
    if (char === '"' || char === "'") { quoted = char; started = true; continue; }
    if (/\s/.test(char)) {
      if (started) { out.push(current); current = ""; started = false; }
      continue;
    }
    current += char;
    started = true;
  }
  if (started) out.push(current);
  return out;
}

function describe(entry: unknown): { kind: ServerKind; target: string } {
  const at = entry as Record<string, unknown> | null;
  if (!at || typeof at !== "object") return { kind: "other", target: "" };
  const type = typeof at.type === "string" ? at.type.toLowerCase() : "";
  if (typeof at.url === "string" && at.url.trim()) return { kind: type === "sse" ? "sse" : "url", target: at.url.trim() };
  if (typeof at.command === "string" && at.command.trim()) {
    const args = Array.isArray(at.args) ? at.args.filter((arg): arg is string => typeof arg === "string") : [];
    return { kind: "command", target: [at.command.trim(), ...args].join(" ") };
  }
  return { kind: "other", target: "" };
}

/** The servers `~/.claude.json` configures for every Claude Code folder. */
export function claudeServers(text: string): { servers: ListedServer[]; problem: string } {
  if (!text.trim()) return { servers: [], problem: "" };
  let doc: unknown;
  try { doc = JSON.parse(text); } catch { return { servers: [], problem: "~/.claude.json isn't valid JSON, so it can't be read or changed here. Fix it, or edit it by hand." }; }
  const map = (doc as { mcpServers?: unknown } | null)?.mcpServers;
  if (map === undefined || map === null) return { servers: [], problem: "" };
  if (typeof map !== "object" || Array.isArray(map)) return { servers: [], problem: '~/.claude.json\'s "mcpServers" isn\'t a list of servers.' };
  const servers = Object.entries(map as Record<string, unknown>)
    .map(([name, entry]) => ({ name, ...describe(entry) }))
    .sort((a, b) => a.name.localeCompare(b.name));
  return { servers, problem: "" };
}

interface TomlHeader {
  /** `[[table]]` rather than `[table]`. */
  array: boolean;
  /** The dotted key, unquoted: `[mcp_servers."pro.be"]` is `["mcp_servers", "pro.be"]`. */
  keys: string[];
}

/** A table header, however it's spelled: quoted keys, dots in quotes, array-of-tables. */
function tomlHeader(line: string): TomlHeader | null {
  const match = /^\s*(\[\[?)(.*?)(\]\]?)\s*(?:#.*)?$/.exec(line);
  if (!match || (match[1] === "[[") !== (match[3] === "]]")) return null;
  const keys = tomlKeys(match[2]);
  return keys.length ? { array: match[1] === "[[", keys } : null;
}

function tomlKeys(body: string): string[] {
  const keys: string[] = [];
  let current = "";
  let quote: string | null = null;
  for (let index = 0; index < body.length; index += 1) {
    const char = body[index];
    if (quote) {
      if (char === "\\" && quote === '"' && index + 1 < body.length) { current += body[index + 1]; index += 1; continue; }
      if (char === quote) { quote = null; continue; }
      current += char;
      continue;
    }
    if (char === '"' || char === "'") { quote = char; continue; }
    if (char === ".") { keys.push(current.trim()); current = ""; continue; }
    current += char;
  }
  keys.push(current.trim());
  return keys.filter((key) => key.length > 0);
}

function tomlValue(line: string, key: string): string | null {
  const match = new RegExp(`^\\s*${key}\\s*=\\s*"((?:[^"\\\\]|\\\\.)*)"`).exec(line);
  return match ? match[1].replace(/\\(.)/g, "$1") : null;
}

/** The names `[mcp_servers.<name>]` gives Codex, in the order the file lists them. */
export function codexServers(text: string): ListedServer[] {
  const lines = text.split(/\r?\n/);
  const servers: ListedServer[] = [];
  for (let index = 0; index < lines.length; index += 1) {
    const header = tomlHeader(lines[index]);
    if (!header || header.array || header.keys.length !== 2 || header.keys[0] !== "mcp_servers") continue;
    let url = "";
    let command = "";
    let args: string[] = [];
    for (let inner = index + 1; inner < lines.length; inner += 1) {
      if (tomlHeader(lines[inner])) break;
      const foundUrl = tomlValue(lines[inner], "url");
      const foundCommand = tomlValue(lines[inner], "command");
      const foundArgs = /^\s*args\s*=\s*\[(.*)\]\s*(?:#.*)?$/.exec(lines[inner]);
      if (foundUrl !== null) url = foundUrl;
      else if (foundCommand !== null) command = foundCommand;
      else if (foundArgs) args = [...foundArgs[1].matchAll(/"((?:[^"\\]|\\.)*)"/g)].map((match) => match[1]);
    }
    if (url) servers.push({ name: header.keys[1], kind: "url", target: url });
    else if (command) servers.push({ name: header.keys[1], kind: "command", target: [command, ...args].join(" ") });
    else servers.push({ name: header.keys[1], kind: "other", target: "" });
  }
  return servers;
}

function claudeEntry(draft: ServerDraft): Record<string, unknown> {
  if (draft.transport === "url") return { type: "http", url: draft.url.trim() };
  const args = splitArgs(draft.args);
  return args.length ? { command: draft.program.trim(), args } : { command: draft.program.trim() };
}

/** The whole of `~/.claude.json` with one server added, or why it wasn't. */
export function withClaudeServer(text: string, draft: ServerDraft, options: { overwrite?: boolean } = {}): { text: string } | { problem: string } {
  const problem = draftProblem(draft);
  if (problem) return { problem };
  const name = draft.name.trim();
  let doc: unknown = {};
  if (text.trim()) {
    try { doc = JSON.parse(text); } catch { return { problem: "~/.claude.json isn't valid JSON, so it wasn't changed." }; }
  }
  if (!doc || typeof doc !== "object" || Array.isArray(doc)) return { problem: "~/.claude.json doesn't hold an object, so it wasn't changed." };
  const settings = doc as Record<string, unknown>;
  const existing = settings.mcpServers;
  if (existing !== undefined && existing !== null && (typeof existing !== "object" || Array.isArray(existing))) {
    return { problem: '~/.claude.json\'s "mcpServers" isn\'t a list of servers, so it wasn\'t changed.' };
  }
  const servers = { ...((existing ?? {}) as Record<string, unknown>) };
  if (servers[name] !== undefined && !options.overwrite) return { problem: `${name} is already configured. Turn on Replace to change it.` };
  servers[name] = claudeEntry(draft);
  return { text: `${JSON.stringify({ ...settings, mcpServers: servers }, null, 2)}\n` };
}

/** The whole of `~/.claude.json` without one server. */
export function withoutClaudeServer(text: string, name: string): { text: string } | { problem: string } {
  let doc: unknown;
  try { doc = JSON.parse(text); } catch { return { problem: "~/.claude.json isn't valid JSON, so it wasn't changed." }; }
  const settings = (doc ?? {}) as Record<string, unknown>;
  const existing = settings.mcpServers;
  if (!existing || typeof existing !== "object" || Array.isArray(existing)) return { problem: `${name} isn't in ~/.claude.json.` };
  const servers = { ...(existing as Record<string, unknown>) };
  if (servers[name] === undefined) return { problem: `${name} isn't in ~/.claude.json.` };
  delete servers[name];
  return { text: `${JSON.stringify({ ...settings, mcpServers: servers }, null, 2)}\n` };
}

function tomlString(value: string): string {
  return `"${value.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"`;
}

/** One Codex server as TOML, exactly as `codex mcp add` would write it. */
export function codexBlock(draft: ServerDraft): string {
  const name = draft.name.trim();
  if (draft.transport === "url") return `[mcp_servers.${name}]\nurl = ${tomlString(draft.url.trim())}\n`;
  const args = splitArgs(draft.args);
  const argsLine = args.length ? `args = [${args.map(tomlString).join(", ")}]\n` : "";
  return `[mcp_servers.${name}]\ncommand = ${tomlString(draft.program.trim())}\n${argsLine}`;
}

/** The whole of `~/.codex/config.toml` with one server added, or why it wasn't. */
export function withCodexServer(text: string, draft: ServerDraft, options: { overwrite?: boolean } = {}): { text: string } | { problem: string } {
  const problem = draftProblem(draft);
  if (problem) return { problem };
  const name = draft.name.trim();
  const current = withoutCodexServer(text, name, { missingIsFine: true });
  if ("problem" in current) return current;
  if (!options.overwrite && codexServers(text).some((server) => server.name === name)) {
    return { problem: `${name} is already configured in ~/.codex/config.toml. Turn on Replace to change it.` };
  }
  const base = current.text.replace(/\s*$/, "");
  return { text: `${base ? `${base}\n\n` : ""}${codexBlock(draft)}` };
}

/** The whole of `~/.codex/config.toml` without one server, sub-tables and all. */
export function withoutCodexServer(text: string, name: string, options: { missingIsFine?: boolean } = {}): { text: string } | { problem: string } {
  const lines = text.split(/\r?\n/);
  const kept: string[] = [];
  let removed = false;
  let skipping = false;
  for (const line of lines) {
    // Every header ends the block, including `[[array.tables]]`, which a
    // `[mcp_servers.x]` scan that only looks for a single bracket misses — and
    // then eats the table that follows the server.
    const header = tomlHeader(line);
    if (header) {
      skipping = header.keys[0] === "mcp_servers" && header.keys[1] === name;
      if (skipping) { removed = true; continue; }
    }
    if (skipping) continue;
    kept.push(line);
  }
  if (!removed) {
    return options.missingIsFine ? { text } : { problem: `${name} isn't in ~/.codex/config.toml.` };
  }
  // Only the edges are tidied: a blank line left at the top goes, and the file
  // still ends with one newline. Blank lines inside typed text are left alone.
  const trimmed = kept.join("\n").replace(/^\n+/, "");
  return { text: trimmed ? `${trimmed.replace(/\s*$/, "")}\n` : "" };
}

/** A skill's folder name: what the CLIs look for under their skills folder. */
export function skillNameFromPath(path: string): string {
  const parts = path.trim().split(/[\\/]/).filter(Boolean);
  const name = parts[parts.length - 1] ?? "";
  if (!name || name === "." || name === "..") return "";
  return /^[A-Za-z0-9._-]{1,64}$/.test(name) ? name : "";
}
