import test from "node:test";
import assert from "node:assert/strict";
import {
  claudeServers, codexBlock, codexServers, draftProblem, serverNameProblem, skillNameFromPath,
  splitArgs, urlProblem, withClaudeServer, withCodexServer, withoutClaudeServer, withoutCodexServer,
} from "../src/extensionsConfig.ts";

const draft = { name: "probe", transport: "url", url: "https://example.com/mcp", program: "", args: "" };
const local = { name: "probe", transport: "command", url: "", program: "/opt/homebrew/bin/npx", args: "-y some-mcp --fast" };

test("arguments keep quoted runs together", () => {
  assert.deepEqual(splitArgs("-y some-mcp"), ["-y", "some-mcp"]);
  assert.deepEqual(splitArgs('--name "two words"  --flag'), ["--name", "two words", "--flag"]);
  assert.deepEqual(splitArgs(""), []);
  assert.deepEqual(splitArgs("   "), []);
});

test("a name is one the CLIs will accept, and an address is a whole one", () => {
  assert.equal(serverNameProblem(""), "Give the server a name.");
  assert.equal(serverNameProblem("my server"), "Name it with letters, digits, - and _, up to 64 characters, starting with a letter or digit.");
  assert.equal(serverNameProblem("-leading"), "Name it with letters, digits, - and _, up to 64 characters, starting with a letter or digit.");
  assert.equal(serverNameProblem("hyperliquid"), "");
  assert.equal(urlProblem("example.com/mcp"), "Use the server's full http:// or https:// address.");
  assert.equal(urlProblem("https://apex-terminal.xyz/mcp"), "");
  assert.match(draftProblem({ ...local, program: "/usr/bin/env node" }), /arguments box/);
  assert.equal(draftProblem(local), "");
});

test("Claude's servers are read as name and target, and bad JSON is named as the problem", () => {
  const text = JSON.stringify({
    mcpServers: {
      remote: { type: "http", url: "https://apex-terminal.xyz/mcp" },
      local: { command: "npx", args: ["-y", "mcp-remote"] },
    },
    projects: { "/work/app": { allowedTools: [] } },
  });
  assert.deepEqual(claudeServers(text).servers, [
    { name: "local", kind: "command", target: "npx -y mcp-remote" },
    { name: "remote", kind: "url", target: "https://apex-terminal.xyz/mcp" },
  ]);
  assert.equal(claudeServers("").servers.length, 0);
  assert.match(claudeServers("{ not json").problem, /isn't valid JSON/);
});

test("adding a server to ~/.claude.json keeps everything else in the file", () => {
  const before = `${JSON.stringify({ projects: { "/work/app": { allowedTools: ["Bash"] } } }, null, 2)}\n`;
  const added = withClaudeServer(before, draft);
  assert.ok("text" in added);
  const doc = JSON.parse(added.text);
  assert.deepEqual(doc.mcpServers, { probe: { type: "http", url: "https://example.com/mcp" } });
  assert.deepEqual(doc.projects, { "/work/app": { allowedTools: ["Bash"] } });
  assert.ok(added.text.endsWith("}\n"));

  const localAdded = withClaudeServer(before, local);
  assert.deepEqual(JSON.parse(localAdded.text).mcpServers.probe, { command: "/opt/homebrew/bin/npx", args: ["-y", "some-mcp", "--fast"] });
});

test("an existing name needs Replace, and a new server can be added to an empty file", () => {
  const one = withClaudeServer("", draft).text;
  assert.match(withClaudeServer(one, draft).problem, /already configured/);
  const replaced = withClaudeServer(one, { ...draft, url: "https://other.example/mcp" }, { overwrite: true });
  assert.equal(JSON.parse(replaced.text).mcpServers.probe.url, "https://other.example/mcp");
  assert.match(withClaudeServer("{ broken", draft).problem, /isn't valid JSON/);
});

test("removing a server leaves the rest of the file alone", () => {
  const text = withClaudeServer(JSON.stringify({ projects: { "/work": {} } }), draft).text;
  const removed = withoutClaudeServer(text, "probe");
  assert.deepEqual(JSON.parse(removed.text), { projects: { "/work": {} }, mcpServers: {} });
  assert.match(withoutClaudeServer(removed.text, "probe").problem, /isn't in ~\/.claude.json/);
});

test("Codex's servers come from [mcp_servers.<name>] tables, sub-tables included", () => {
  const text = [
    'model = "gpt-5"',
    "",
    "[mcp_servers.web]",
    'url = "https://mcp.example/mcp"',
    "",
    "[mcp_servers.web.env]",
    'TOKEN = "secret"',
    "",
    "[mcp_servers.local]",
    'command = "/opt/mcp/run"',
    'args = ["--fast", "--quiet"]',
    "",
    "[projects.\"/work\"]",
    'trust_level = "trusted"',
    "",
  ].join("\n");
  assert.deepEqual(codexServers(text), [
    { name: "web", form: "table", kind: "url", target: "https://mcp.example/mcp" },
    { name: "local", form: "table", kind: "command", target: "/opt/mcp/run --fast --quiet" },
  ]);
});

test("adding to config.toml writes the block codex mcp add would write", () => {
  assert.equal(codexBlock(draft), '[mcp_servers.probe]\nurl = "https://example.com/mcp"\n');
  assert.equal(codexBlock(local), '[mcp_servers.probe]\ncommand = "/opt/homebrew/bin/npx"\nargs = ["-y", "some-mcp", "--fast"]\n');

  const before = 'model = "gpt-5"\n\n[projects."/work"]\ntrust_level = "trusted"\n';
  const added = withCodexServer(before, draft);
  assert.equal(added.text, `${before}\n[mcp_servers.probe]\nurl = "https://example.com/mcp"\n`);
  assert.match(withCodexServer(added.text, draft).problem, /already configured in ~\/.codex\/config.toml/);

  const replaced = withCodexServer(added.text, { ...draft, url: "https://other.example/mcp" }, { overwrite: true });
  assert.equal(codexServers(replaced.text).length, 1);
  assert.equal(codexServers(replaced.text)[0].target, "https://other.example/mcp");
});

test("removing a Codex server takes its env sub-table and nothing else", () => {
  const text = [
    'model = "gpt-5"',
    "",
    "[mcp_servers.web]",
    'url = "https://mcp.example/mcp"',
    "",
    "[mcp_servers.web.env]",
    'TOKEN = "secret"',
    "",
    "[mcp_servers.keep]",
    'url = "https://keep.example/mcp"',
    "",
    "[projects.\"/work\"]",
    'trust_level = "trusted"',
    "",
  ].join("\n");
  const removed = withoutCodexServer(text, "web");
  assert.equal(removed.text.includes("secret"), false);
  assert.equal(removed.text.includes("mcp_servers.web"), false);
  assert.equal(removed.text.includes("[mcp_servers.keep]"), true);
  assert.equal(removed.text.includes('[projects."/work"]'), true);
  assert.equal(removed.text.endsWith('trust_level = "trusted"\n'), true);
  assert.match(withoutCodexServer(removed.text, "web").problem, /isn't in ~\/.codex\/config.toml/);
});

test("removing a Codex server keeps the array tables that come after it", () => {
  const text = [
    'model = "gpt-5"',
    "",
    "[mcp_servers.web]",
    'url = "https://mcp.example/mcp"',
    "",
    "[[skills.config]]",
    'path = "/keep/me"',
    'enabled = true',
    "",
    "[[skills.config]]",
    'path = "/keep/me/too"',
    "",
  ].join("\n");
  const removed = withoutCodexServer(text, "web");
  assert.equal(removed.text.includes("mcp_servers.web"), false);
  assert.equal(removed.text.match(/\[\[skills\.config\]\]/g).length, 2, "both array tables stay");
  assert.equal(removed.text.includes('path = "/keep/me"'), true);
  assert.equal(removed.text.endsWith('path = "/keep/me/too"\n'), true);
});

test("a quoted server name is the same server, so Replace edits it instead of duplicating the table", () => {
  const text = '[mcp_servers."probe"]\nurl = "https://mcp.example/mcp"\n';
  assert.deepEqual(codexServers(text), [{ name: "probe", form: "table", kind: "url", target: "https://mcp.example/mcp" }]);
  const draft = { name: "probe", transport: "url", url: "https://other.example/mcp", program: "", args: "" };
  assert.match(withCodexServer(text, draft).problem, /already configured/);
  const replaced = withCodexServer(text, draft, { overwrite: true });
  assert.equal(replaced.text.match(/\[mcp_servers\./g).length, 1, "one table, not two");
  assert.equal(replaced.text.includes("https://other.example/mcp"), true);
  assert.equal(replaced.text.includes("mcp.example/mcp"), false);
});

test("headers are read however they're spelled: quotes, dots inside quotes, array tables", () => {
  const text = [
    '[mcp_servers.\'single\']',
    'url = "https://one.example/mcp"',
    'args = ["a", "b"]',
    '',
    '[[mcp_servers.notaserver]]',
    'url = "https://two.example/mcp"',
    '',
    '[mcp_servers.plain.env]',
    'TOKEN = "t"',
    '',
    '[mcp_servers.last]',
    'command = "/usr/local/bin/tool"',
    'args = ["--flag", "value"]',
    '',
  ].join("\n");
  assert.deepEqual(codexServers(text), [
    { name: "single", form: "table", kind: "url", target: "https://one.example/mcp" },
    { name: "last", form: "table", kind: "command", target: "/usr/local/bin/tool --flag value" },
  ]);
  assert.equal(withoutCodexServer(text, "single").text.includes("single"), false, "a single-quoted name is the same server");
});

test("a skill folder's name is what the CLIs list it as", () => {
  assert.equal(skillNameFromPath("/Users/tylercaldwell/code/superpowers/skills/brainstorming"), "brainstorming");
  assert.equal(skillNameFromPath("/Users/x/my skill/"), "");
  assert.equal(skillNameFromPath(""), "");
});

test("a header-like line inside a multiline string is text, not a table", () => {
  const text = [
    'model = "gpt-5"',
    'developer_instructions = """',
    "Read the deck notes:",
    "[mcp_servers.plain]",
    'url = "https://example.test/not-a-server"',
    '"""',
    "",
    "[mcp_servers.plain]",
    'url = "https://example.test/plain"',
    "",
    "[[skills.config]]",
    'path = "/tmp/skills"',
    "",
  ].join("\n");
  const out = withoutCodexServer(text, "plain").text;
  assert.match(out, /developer_instructions = """\nRead the deck notes:\n\[mcp_servers\.plain\]\nurl = "https:\/\/example\.test\/not-a-server"\n"""\n/, "the instructions keep their text and their closing quotes");
  assert.equal(out.includes("example.test/plain"), false, "the real server is the one removed");
  assert.match(out, /\[\[skills\.config\]\]\npath = "\/tmp\/skills"/, "the table after the server survives");
  assert.deepEqual(codexServers(out), [], "nothing is left listed as a server");
});

test("a literal multiline string is text too, and a single-line one can't hide a header", () => {
  const literal = [
    "developer_instructions = '''",
    "[mcp_servers.gone]",
    "url = 'https://example.test/inside'",
    "'''",
    "",
    "[mcp_servers.gone]",
    'url = "https://example.test/gone"',
    "",
  ].join("\n");
  assert.match(withoutCodexServer(literal, "gone").text, /\[mcp_servers\.gone\]\nurl = 'https:\/\/example\.test\/inside'/, "the literal string keeps its header-like text");
  const escaped = ['note = "a \\"quoted\\" [mcp_servers.kept] value"', "", "[mcp_servers.kept]", 'url = "https://example.test/kept"', ""].join("\n");
  assert.equal(codexServers(escaped).length, 1, "a bracket inside a single-line string is not a header");
  assert.equal(withoutCodexServer(escaped, "kept").text.includes('note = "a \\"quoted\\"'), true);
});

test("an escaped key name is the same server: Replace, not a second table", () => {
  const text = '[mcp_servers."\\u0070robe"]\nurl = "https://one.example/mcp"\n';
  assert.deepEqual(codexServers(text), [{ name: "probe", form: "table", kind: "url", target: "https://one.example/mcp" }], "\\u0070 decodes to p");
  const draft = { name: "probe", transport: "url", url: "https://two.example/mcp", program: "", args: "" };
  const refused = withCodexServer(text, draft, {});
  assert.match(refused.problem, /already configured/, "the duplicate is refused rather than appended");
  const replaced = withCodexServer(text, draft, { overwrite: true }).text;
  assert.equal((replaced.match(/\[mcp_servers/g) || []).length, 1, "exactly one probe table remains");
  assert.equal((replaced.match(/two\.example/g) || []).length, 1, "and it carries the new address");
  assert.equal(withoutCodexServer(text, "probe").text.trim(), "", "an escaped name can be removed too");
});

test("space around a quoted header key is punctuation, not part of the name", () => {
  const text = '[mcp_servers."probe" ]\nurl = "https://one.example/mcp"\n\n[projects."/Users/x"]\ntrust_level = "trusted"\n';
  assert.deepEqual(codexServers(text), [{ name: "probe", form: "table", kind: "url", target: "https://one.example/mcp" }], "the space after the quotes isn't part of the name");
  const draft = { name: "probe", transport: "url", url: "https://two.example/mcp", program: "", args: "" };
  assert.match(withCodexServer(text, draft, {}).problem, /already configured/, "Add is refused instead of appending a second table");
  const replaced = withCodexServer(text, draft, { overwrite: true }).text;
  assert.equal((replaced.match(/\[mcp_servers/g) || []).length, 1, "exactly one probe table remains");
  assert.equal(replaced.includes('[projects."/Users/x"]'), true, "the neighbouring table is untouched");
  assert.equal(withoutCodexServer(text, "probe").text.includes("mcp_servers"), false, "removal matches the same name");
});

test("quoted parent keys read the same, and spaces inside quotes stay", () => {
  const parent = '[ "mcp_servers" . "probe" ]\nurl = "https://one.example/mcp"\n';
  assert.deepEqual(codexServers(parent), [{ name: "probe", form: "table", kind: "url", target: "https://one.example/mcp" }], "spaces around the dots are ignored");
  const draft = { name: "probe", transport: "url", url: "https://two.example/mcp", program: "", args: "" };
  assert.match(withCodexServer(parent, draft, {}).problem, /already configured/, "quoting the parent doesn't hide the duplicate");
  assert.equal(withoutCodexServer(parent, "probe").text.trim(), "", "the quoted parent form can be removed");
  const inner = '[mcp_servers." pro be "]\nurl = "https://one.example/mcp"\n';
  assert.deepEqual(codexServers(inner).map((server) => server.name), [" pro be "], "spaces inside the quotes are the name");
  assert.equal(withoutCodexServer(inner, " pro be ").text.trim(), "", "and removal uses that exact name");
});

test("inline and dotted server definitions are read, and never duplicated", () => {
  const draft = { name: "probe", transport: "url", url: "https://two.example/mcp", program: "", args: "" };
  const cases = [
    ["inline", '[mcp_servers]\nprobe = { url = "https://one.example/mcp" }\n\n[projects."/Users/x"]\ntrust_level = "trusted"\n', "inline"],
    ["dotted", 'mcp_servers.probe.url = "https://one.example/mcp"\n\n[desktop]\nconversationDetailMode = "STEPS_COMMANDS"\n', "dotted"],
  ];
  for (const [label, text, form] of cases) {
    assert.deepEqual(
      codexServers(text).map((server) => [server.name, server.form, server.kind, server.target]),
      [["probe", form, "url", "https://one.example/mcp"]],
      `the ${label} spelling is listed`,
    );
    assert.match(withCodexServer(text, draft, {}).problem, /won't touch it there/, `${label}: Add is refused instead of appended`);
    assert.match(withCodexServer(text, draft, { overwrite: true }).problem, /won't touch it there/, `${label}: Replace won't mix spellings`);
    assert.match(withoutCodexServer(text, "probe").problem, /won't touch it there/, `${label}: Remove points at the file`);
    const added = withCodexServer(text, { ...draft, name: "spare", url: "https://three.example/mcp" }, {});
    assert.equal(
      codexServers(added.text).map((server) => server.name).sort().join(","),
      "probe,spare",
      `${label}: a different server is still added beside it`,
    );
  }
});

test("a whole inline mcp_servers table stops edits instead of being guessed at", () => {
  const whole = 'mcp_servers = { probe = { url = "https://one.example/mcp" } }\n';
  const draft = { name: "probe", transport: "url", url: "https://two.example/mcp", program: "", args: "" };
  assert.match(withCodexServer(whole, draft, {}).problem, /can't rewrite safely/, "Add is refused");
  assert.match(withCodexServer(whole, draft, { overwrite: true }).problem, /can't rewrite safely/, "Replace is refused");
  assert.match(withoutCodexServer(whole, "probe").problem, /can't rewrite safely/, "Remove is refused too, so the file is never half-changed");
});

test("an array of tables holds its name, so Add won't collide with it", () => {
  const text = '[[mcp_servers.notaserver]]\nurl = "https://one.example/mcp"\n\n[model]\nname = "gpt-5"\n';
  const draft = { name: "notaserver", transport: "url", url: "https://two.example/mcp", program: "", args: "" };
  assert.deepEqual(codexServers(text), [], "an array of tables isn't listed as a server");
  assert.match(withCodexServer(text, draft, {}).problem, /array of tables/, "but the name is taken, so Add is refused");
  const added = withCodexServer(text, { ...draft, name: "spare" }, {});
  assert.equal(codexServers(added.text).map((server) => server.name).join(","), "spare", "a different name is still added");
});

test("adding a server keeps the settings already written under its name", () => {
  const text = '[mcp_servers.probe.http_headers]\nAuthorization = "Bearer secret"\n\n[model]\nname = "gpt-5"\n';
  const draft = { name: "probe", transport: "url", url: "https://two.example/mcp", program: "", args: "" };
  const added = withCodexServer(text, draft, {});
  assert.equal("text" in added, true, "Add goes through instead of refusing");
  assert.equal(added.text.includes('Authorization = "Bearer secret"'), true, "the child table and its header survive");
  assert.deepEqual(
    codexServers(added.text).map((server) => [server.name, server.kind, server.target]),
    [["probe", "url", "https://two.example/mcp"]],
    "and probe now has its address",
  );
});

test("replacing a server keeps the child tables under its name", () => {
  const text = '[mcp_servers.probe]\nurl = "https://one.example/mcp"\n\n[mcp_servers.probe.http_headers]\nAuthorization = "Bearer secret"\n';
  const draft = { name: "probe", transport: "url", url: "https://two.example/mcp", program: "", args: "" };
  const replaced = withCodexServer(text, draft, { overwrite: true });
  assert.equal("text" in replaced, true, "Replace goes through");
  assert.equal(replaced.text.includes('Authorization = "Bearer secret"'), true, "the headers survive the rewrite");
  assert.equal(replaced.text.includes("https://one.example/mcp"), false, "the old address is gone");
  assert.deepEqual(
    codexServers(replaced.text).map((server) => [server.name, server.target]),
    [["probe", "https://two.example/mcp"]],
    "one probe, with the new address",
  );
  assert.equal(withoutCodexServer(text, "probe").text.includes("Authorization"), false, "Remove still takes the child tables");
});

test("an empty quoted key is a different key, not a shorter path", () => {
  const empty = '[mcp_servers."".probe]\nurl = "https://empty.example/mcp"\n';
  const real = '[mcp_servers.probe]\nurl = "https://one.example/mcp"\n';
  for (const text of [empty + "\n" + real, real + "\n" + empty]) {
    assert.deepEqual(
      codexServers(text).map((server) => [server.name, server.target]),
      [["probe", "https://one.example/mcp"]],
      "the empty-keyed table is not a server called probe",
    );
    const removed = withoutCodexServer(text, "probe");
    assert.equal(removed.text.includes("https://one.example/mcp"), false, "the real server goes");
    assert.equal(removed.text.includes('[mcp_servers."".probe]'), true, "the empty-keyed table stays");
    assert.equal(removed.text.includes("https://empty.example/mcp"), true, "and so does its url");
  }
  assert.deepEqual(codexServers('[mcp_servers.""]\nurl = "https://nameless.example/mcp"\n'), [], "a server with no name isn't listed");
});

test("control characters in an argument are escaped, never written raw", () => {
  const unsafe = {
    name: "probe",
    transport: "command",
    url: "",
    program: "/opt/mcp/run",
    args: '"--note" "line one\nline two" "--bell\b"',
  };
  const block = codexBlock(unsafe);
  const argsLine = block.split("\n").find((line) => line.startsWith("args = "));
  assert.ok(argsLine, "the arguments were written");
  assert.equal(/[\u0000-\u001f\u007f]/.test(argsLine), false, "no raw control character reaches that line");
  assert.match(argsLine, /"line one\\nline two"/, "the newline is written as \\n");
  assert.match(argsLine, /"--bell\\b"/, "and the backspace as \\b");
  assert.deepEqual(splitArgs(unsafe.args), ["--note", "line one\nline two", "--bell\b"], "the arguments themselves stay as typed");
});

test("an address or program with an invisible control character is refused before anything is written", () => {
  const hiddenAddress = { name: "probe", transport: "url", url: "https://one.example/mcp\u0008", program: "", args: "" };
  assert.match(urlProblem(hiddenAddress.url), /invisible control character/, "the address is refused");
  assert.match(draftProblem(hiddenAddress), /invisible control character/, "so the form won't submit it");
  const written = withCodexServer("", hiddenAddress, {});
  assert.equal("text" in written, false, "and no file text comes back to write");
  assert.match(written.problem, /invisible control character/);
  assert.match(draftProblem({ name: "probe", transport: "command", url: "", program: "/opt/mcp/run\u0008", args: "" }), /invisible control character/, "the program path is refused too");
});
