// The files the agent CLIs on this machine load MCP servers and skills from,
// read and changed by hand from Settings → Skills & extensions. Text in, text out, so
// what the panel writes is exactly what the person could type themselves.

export type ServerKind = "url" | "command" | "sse" | "other";

/**
 * How `~/.codex/config.toml` spells a server. TOML has several ways to say the
 * same thing and this panel only rewrites the first one; the others are listed
 * and pointed at, never edited.
 */
export type ServerForm = "table" | "inline" | "dotted";

export interface ListedServer {
  name: string;
  kind: ServerKind;
  /** The address, or the program and its arguments. */
  target: string;
  /** Codex only: which spelling defines it. */
  form?: ServerForm;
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
  if (/[\u0000-\u001f\u007f]/.test(trimmed)) return "The address has an invisible control character in it. Paste it again.";
  if (!/^https?:\/\/[^\s]+$/i.test(trimmed)) return "Use the server's full http:// or https:// address.";
  return "";
}

export function programProblem(program: string): string {
  const trimmed = program.trim();
  if (!trimmed) return "Give the program to run.";
  if (/[\u0000-\u001f\u007f]/.test(trimmed)) return "The program's path has an invisible control character in it.";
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

type Multiline = '"""' | "'''" | null;

interface TomlScan {
  /** Each line's header, or null for plain text and for lines inside a string. */
  headers: (TomlHeader | null)[];
  /** Whether the line begins inside a `"""` or `'''` string. */
  inside: boolean[];
}

/**
 * Every line's header plus where strings start, because a header-like line is
 * only a header when it isn't typed inside a value: `developer_instructions`
 * can hold `[mcp_servers.x]` as text, and reading that as a table both eats
 * the instruction and closes its string early.
 */
function scanToml(lines: string[]): TomlScan {
  const headers: (TomlHeader | null)[] = [];
  const inside: boolean[] = [];
  let open: Multiline = null;
  for (const line of lines) {
    inside.push(open !== null);
    headers.push(open ? null : tomlHeader(line));
    open = stringState(line, open);
  }
  return { headers, inside };
}

/** A table header, however it's spelled: quoted keys, dots and brackets in quotes, array-of-tables. */
function tomlHeader(line: string): TomlHeader | null {
  const text = line.trimStart();
  const array = text.startsWith("[[");
  if (!array && !text.startsWith("[")) return null;
  let index = array ? 2 : 1;
  let body = "";
  let quote: string | null = null;
  while (index < text.length) {
    const char = text[index];
    if (quote) {
      body += char;
      if (quote === '"' && char === "\\") { body += text[index + 1] ?? ""; index += 2; continue; }
      if (char === quote) quote = null;
      index += 1;
      continue;
    }
    if (char === '"' || char === "'") { quote = char; body += char; index += 1; continue; }
    if (char === "]") {
      if (array) {
        if (text[index + 1] !== "]") return null;
        index += 2;
      } else index += 1;
      const rest = text.slice(index).trim();
      if (rest && !rest.startsWith("#")) return null;
      const keys = tomlKeys(body);
      return keys.length ? { array, keys } : null;
    }
    body += char;
    index += 1;
  }
  return null;
}

/** Where a line leaves the string it started or entered. */
function stringState(line: string, open: Multiline): Multiline {
  let quote = open;
  for (let index = 0; index < line.length; index += 1) {
    const char = line[index];
    if (quote) {
      if (quote === '"""' && char === "\\") { index += 1; continue; }
      if (line.startsWith(quote, index)) { index += 2; quote = null; }
      continue;
    }
    if (char === "#") break;
    if (char === '"' || char === "'") {
      const triple = char.repeat(3);
      if (line.startsWith(triple, index)) { index += 2; quote = triple as Multiline; continue; }
      index = closingQuote(line, index + 1, char);
    }
  }
  return quote;
}

function closingQuote(line: string, start: number, quote: string): number {
  for (let index = start; index < line.length; index += 1) {
    if (quote === '"' && line[index] === "\\") { index += 1; continue; }
    if (line[index] === quote) return index;
  }
  return line.length;
}

function tomlKeys(body: string): string[] {
  const keys: string[] = [];
  let current = "";
  let quoted = false;
  let index = 0;
  const push = () => {
    // A segment from quotes is a key even when it's empty: `[mcp_servers."".probe]`
    // is a different path from `[mcp_servers.probe]`, and collapsing them would
    // let a removal delete the wrong table. An empty bare segment is junk.
    if (current.length > 0 || quoted) keys.push(current);
    current = "";
    quoted = false;
  };
  while (index < body.length) {
    const char = body[index];
    if (char === '"') {
      const read = readBasicKey(body, index + 1);
      current += read.value;
      quoted = true;
      index = read.next;
      continue;
    }
    if (char === "'") {
      const end = body.indexOf("'", index + 1);
      current += body.slice(index + 1, end === -1 ? body.length : end);
      quoted = true;
      index = end === -1 ? body.length : end + 1;
      continue;
    }
    if (char === ".") {
      push();
      index += 1;
      continue;
    }
    // Whitespace around a dotted key is punctuation. Bare keys can't hold it,
    // and quoted text went in above, so dropping it here keeps `"probe" ` as
    // `probe` without touching a space that's inside the quotes.
    if (!/\s/.test(char)) current += char;
    index += 1;
  }
  push();
  return keys;
}

function readBasicKey(body: string, start: number): { value: string; next: number } {
  let value = "";
  let index = start;
  while (index < body.length) {
    const char = body[index];
    if (char === '"') return { value, next: index + 1 };
    if (char === "\\") {
      const escape = readEscape(body, index);
      value += escape.value;
      index += escape.length;
      continue;
    }
    value += char;
    index += 1;
  }
  return { value, next: index };
}

const SIMPLE_ESCAPES: Record<string, string> = { b: "\b", t: "\t", n: "\n", f: "\f", r: "\r", '"': '"', "\\": "\\" };

/** `"\u0070robe"` is the key `probe`, so duplicate checks have to see through escapes. */
function readEscape(text: string, index: number): { value: string; length: number } {
  const next = text[index + 1] ?? "";
  const simple = SIMPLE_ESCAPES[next];
  if (simple !== undefined) return { value: simple, length: 2 };
  if (next === "u" || next === "U") {
    const size = next === "u" ? 4 : 8;
    const hex = text.slice(index + 2, index + 2 + size);
    if (hex.length === size && /^[0-9A-Fa-f]+$/.test(hex)) {
      const code = Number.parseInt(hex, 16);
      if (code <= 0x10ffff) return { value: String.fromCodePoint(code), length: 2 + size };
    }
  }
  return { value: next, length: 2 };
}

function unescapeString(text: string): string {
  return text.replace(/\\(.)/g, "$1");
}

function tomlValue(line: string, key: string): string | null {
  const match = new RegExp(`^\\s*${key}\\s*=\\s*"((?:[^"\\\\]|\\\\.)*)"`).exec(line);
  return match ? unescapeString(match[1]) : null;
}

/** `probe = { url = "…" }`: the value inside an inline table, not at line start. */
function inlineValue(text: string, key: string): string | null {
  const match = new RegExp(`[{,]\\s*${key}\\s*=\\s*"((?:[^"\\\\]|\\\\.)*)"`).exec(text);
  return match ? unescapeString(match[1]) : null;
}

/** The key and value of one `a.b = value` line, or null for headers, blanks and comments. */
function tomlAssignment(line: string): { keys: string[]; value: string } | null {
  const text = line.trim();
  if (!text || text.startsWith("#")) return null;
  let quote: string | null = null;
  for (let index = 0; index < text.length; index += 1) {
    const char = text[index];
    if (quote) {
      if (quote === '"' && char === "\\") { index += 1; continue; }
      if (char === quote) quote = null;
      continue;
    }
    if (char === '"' || char === "'") { quote = char; continue; }
    if (char === "=") {
      const keys = tomlKeys(text.slice(0, index));
      return keys.length ? { keys, value: text.slice(index + 1).trim() } : null;
    }
    if (char === "#") return null;
  }
  return null;
}

/** The text a TOML value holds, with quotes off when it has them. */
function unquote(value: string): string {
  const text = value.trim();
  if (text.length >= 2 && text.startsWith('"') && text.endsWith('"')) {
    let out = "";
    for (let index = 1; index < text.length - 1; index += 1) {
      const char = text[index];
      if (char === "\\") {
        const escape = readEscape(text, index);
        out += escape.value;
        index += escape.length - 1;
        continue;
      }
      out += char;
    }
    return out;
  }
  if (text.length >= 2 && text.startsWith("'") && text.endsWith("'")) return text.slice(1, -1);
  return text;
}

function serverShape(url: string, command: string, args: string[] = []): { kind: ServerKind; target: string } {
  if (url) return { kind: "url", target: url };
  if (command) return { kind: "command", target: [command, ...args].join(" ") };
  return { kind: "other", target: "" };
}

/** A `[mcp_servers.<name>]` table's address or program, read from its own keys. */
function tableServer(lines: string[], scan: TomlScan, index: number, name: string): ListedServer {
  let url = "";
  let command = "";
  let args: string[] = [];
  for (let inner = index + 1; inner < lines.length; inner += 1) {
    if (scan.headers[inner]) break;
    if (scan.inside[inner]) continue;
    const foundUrl = tomlValue(lines[inner], "url");
    const foundCommand = tomlValue(lines[inner], "command");
    const foundArgs = /^\s*args\s*=\s*\[(.*)\]\s*(?:#.*)?$/.exec(lines[inner]);
    if (foundUrl !== null) url = foundUrl;
    else if (foundCommand !== null) command = foundCommand;
    else if (foundArgs) args = [...foundArgs[1].matchAll(/"((?:[^"\\]|\\.)*)"/g)].map((match) => match[1]);
  }
  return { name, form: "table", ...serverShape(url, command, args) };
}

interface CodexScan {
  servers: ListedServer[];
  /** Names already used by something that isn't a server table, so a table here would clash. */
  reserved: string[];
  /** A definition this panel can't read, so no write to the file is safe. */
  unknown: string;
}

/**
 * Every way the file can name a server: a `[mcp_servers.<name>]` table, `name =
 * { … }` under `[mcp_servers]`, or dotted `mcp_servers.<name>.url` keys. Missing
 * one means Add appends a table TOML then refuses to parse, so a definition the
 * scanner can't read stops all edits instead of being guessed at.
 */
function scanCodex(text: string): CodexScan {
  const lines = text.split(/\r?\n/);
  const scan = scanToml(lines);
  const servers: ListedServer[] = [];
  const reserved: string[] = [];
  const seen = new Set<string>();
  let unknown = "";
  let table: string[] = [];
  const add = (server: ListedServer) => {
    // An empty name (`[mcp_servers.""]`) can't be managed here: the panel only
    // creates validated names, so skipping it keeps the list honest without
    // hiding a collision.
    if (!server.name || seen.has(server.name)) return;
    seen.add(server.name);
    servers.push(server);
  };
  for (let index = 0; index < lines.length; index += 1) {
    if (scan.inside[index]) continue;
    const header = scan.headers[index];
    if (header) {
      table = header.array ? [] : header.keys;
      if (header.array) {
        // `[[mcp_servers.x]]` isn't a server Codex runs, but TOML gives it the
        // name, so a table of the same name would collide. Only an array of the
        // whole map is unreadable.
        if (header.keys[0] === "mcp_servers" && header.keys.length >= 2) reserved.push(header.keys[1]);
        else if (header.keys[0] === "mcp_servers" && !unknown) unknown = "an array of tables";
        continue;
      }
      if (table[0] === "mcp_servers" && table.length === 2) add(tableServer(lines, scan, index, table[1]));
      continue;
    }
    // Inside one server's own table its keys belong to that server, not to a new one.
    if (table[0] === "mcp_servers" && table.length >= 2) continue;
    const statement = tomlAssignment(lines[index]);
    if (!statement) continue;
    const path = [...table, ...statement.keys];
    if (path[0] !== "mcp_servers") continue;
    if (path.length < 2) {
      if (!unknown) unknown = "an inline mcp_servers table";
      continue;
    }
    const name = path[1];
    if (path.length === 2) {
      // `probe = { url = "…" }`, whether under `[mcp_servers]` or spelled `mcp_servers.probe = { … }`.
      if (!statement.value.startsWith("{")) {
        if (!unknown) unknown = `a plain value for ${name}`;
        continue;
      }
      add({ name, form: "inline", ...serverShape(inlineValue(lines[index], "url") ?? "", inlineValue(lines[index], "command") ?? "") });
      continue;
    }
    // `mcp_servers.probe.url = "…"`: one dotted key per line, so later lines fill in the same server.
    const key = path[2];
    if (key !== "url" && key !== "command") { add({ name, form: "dotted", kind: "other", target: "" }); continue; }
    const value = unquote(statement.value);
    const listed = servers.find((server) => server.name === name);
    if (listed) {
      listed.kind = key === "url" ? "url" : "command";
      listed.target = value;
    } else {
      add({ name, form: "dotted", kind: key === "url" ? "url" : "command", target: value });
    }
  }
  return { servers, reserved, unknown };
}

/** The names Codex's file gives its servers, however it spells them. */
export function codexServers(text: string): ListedServer[] {
  return scanCodex(text).servers;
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

/** A TOML basic string: quotes, backslashes and every control character escaped. */
function tomlString(value: string): string {
  const escaped = value.replace(/[\u0000-\u001f\u007f"\\]/g, (char) => {
    if (char === '"') return '\\"';
    if (char === "\\") return "\\\\";
    if (char === "\b") return "\\b";
    if (char === "\t") return "\\t";
    if (char === "\n") return "\\n";
    if (char === "\f") return "\\f";
    if (char === "\r") return "\\r";
    return `\\u${char.charCodeAt(0).toString(16).padStart(4, "0").toUpperCase()}`;
  });
  return `"${escaped}"`;
}

/** One Codex server as TOML, exactly as `codex mcp add` would write it. */
export function codexBlock(draft: ServerDraft): string {
  const name = draft.name.trim();
  if (draft.transport === "url") return `[mcp_servers.${name}]\nurl = ${tomlString(draft.url.trim())}\n`;
  const args = splitArgs(draft.args);
  const argsLine = args.length ? `args = [${args.map(tomlString).join(", ")}]\n` : "";
  return `[mcp_servers.${name}]\ncommand = ${tomlString(draft.program.trim())}\n${argsLine}`;
}

/** Why the file can't be changed at all, or "" when it can. */
function codexProblem(scan: CodexScan): string {
  if (!scan.unknown) return "";
  return `~/.codex/config.toml defines MCP servers with ${scan.unknown}, which this panel can't rewrite safely. Use \`codex mcp add\` or edit the file by hand.`;
}

function describeForm(form: ServerForm | undefined): string {
  return form === "inline" ? "an inline table" : "dotted keys";
}

/** Refuse a server whose own definition is a spelling this panel doesn't rewrite. */
function formProblem(scan: CodexScan, name: string): string {
  if (scan.reserved.includes(name)) {
    return `${name} is an array of tables in ~/.codex/config.toml, not a server, so another definition would clash. Change it in the file itself.`;
  }
  const existing = scan.servers.find((server) => server.name === name);
  if (!existing || existing.form === "table") return "";
  return `${name} is defined with ${describeForm(existing.form)} in ~/.codex/config.toml, so the panel won't touch it there. Change it in the file itself.`;
}

/** The whole of `~/.codex/config.toml` with one server added, or why it wasn't. */
export function withCodexServer(text: string, draft: ServerDraft, options: { overwrite?: boolean } = {}): { text: string } | { problem: string } {
  const problem = draftProblem(draft);
  if (problem) return { problem };
  const name = draft.name.trim();
  const scan = scanCodex(text);
  const blocked = codexProblem(scan) || formProblem(scan, name);
  if (blocked) return { problem: blocked };
  const existing = scan.servers.some((server) => server.name === name);
  if (existing && !options.overwrite) return { problem: `${name} is already configured in ~/.codex/config.toml. Turn on Replace to change it.` };
  // Only a table this Add is replacing gets cut. A name that merely owns child
  // tables, like `[mcp_servers.probe.http_headers]`, keeps them: TOML allows a
  // super-table after its sub-tables, so the new address lands beside the headers
  // instead of deleting them on the way in.
  const base = (existing ? stripServerBlock(text, name, { subTables: false }) : text).replace(/\s*$/, "");
  return { text: `${base ? `${base}\n\n` : ""}${codexBlock(draft)}` };
}

/** The whole of `~/.codex/config.toml` without one server, sub-tables and all. */
export function withoutCodexServer(text: string, name: string): { text: string } | { problem: string } {
  const scan = scanCodex(text);
  const blocked = codexProblem(scan) || formProblem(scan, name);
  if (blocked) return { problem: blocked };
  const listed = scan.servers.some((server) => server.name === name);
  const stripped = stripServerBlock(text, name);
  if (stripped === text && !listed) return { problem: `${name} isn't in ~/.codex/config.toml.` };
  return { text: stripped };
}

/** The file's text with a `[mcp_servers.<name>]` table cut out.
 *  `subTables: false` takes only the table itself, so a Replace keeps the
 *  `env` and `http_headers` tables written under the same name; the default
 *  takes the sub-tables too, which is what a Remove means. */
function stripServerBlock(text: string, name: string, options: { subTables?: boolean } = {}): string {
  const lines = text.split(/\r?\n/);
  const scan = scanToml(lines);
  const whole = options.subTables !== false;
  const kept: string[] = [];
  let removed = false;
  let skipping = false;
  for (let index = 0; index < lines.length; index += 1) {
    // Every header ends the block, including `[[array.tables]]`. A header-like
    // line inside a `"""` or `'''` string is text, not a header: treating it as
    // one would either eat the table after it or cut the string short.
    const header = scan.headers[index];
    if (header) {
      const owns = header.keys[0] === "mcp_servers" && header.keys[1] === name;
      skipping = owns && (whole || header.keys.length === 2);
      if (skipping) { removed = true; continue; }
    }
    if (skipping) continue;
    kept.push(lines[index]);
  }
  if (!removed) return text;
  // Only the edges are tidied: a blank line left at the top goes, and the file
  // still ends with one newline. Blank lines inside typed text are left alone.
  const trimmed = kept.join("\n").replace(/^\n+/, "");
  return trimmed ? `${trimmed.replace(/\s*$/, "")}\n` : "";
}

/** A skill's folder name: what the CLIs look for under their skills folder. */
export function skillNameFromPath(path: string): string {
  const parts = path.trim().split(/[\\/]/).filter(Boolean);
  const name = parts[parts.length - 1] ?? "";
  if (!name || name === "." || name === "..") return "";
  return /^[A-Za-z0-9._-]{1,64}$/.test(name) ? name : "";
}
