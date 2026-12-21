import { useCallback, useEffect, useState } from "react";

import type { Backend } from "./backend";
import { ConfirmDialog, type Question } from "./ConfirmDialog";
import { CLAUDE_CONFIG, CODEX_CONFIG, EMPTY_DRAFT, claudeServers, codexServers, withClaudeServer, withCodexServer, withoutClaudeServer, withoutCodexServer, type ListedServer, type ServerDraft } from "./extensionsConfig";
import "./extensions-tools.css";

// Settings → Extensions, by hand: the MCP servers the agent CLIs on this
// machine read from their own config files. Deck shows what is there and
// edits those files, so the same servers work in every app that reads them.

type Preview = { kind: string; text?: string; truncated?: boolean; version?: string; editable?: boolean; size?: number };

interface ReadFile { exists: boolean; text: string; version: string; editable: boolean; problem: string }

const EMPTY: ReadFile = { exists: false, text: "", version: "", editable: true, problem: "" };

export function ExtensionsToolsSettings({ backend }: { backend: Backend }) {
  if (backend.demo || backend.host?.id !== "local") {
    return <p role="status">Only the local host owner can add or remove MCP servers.</p>;
  }
  return <LocalExtensions key={backend.host?.id} backend={backend} />;
}

function LocalExtensions({ backend }: { backend: Backend }) {
  const [home, setHome] = useState("");
  const [servers, setServers] = useState<{ claude: ListedServer[]; codex: ListedServer[] }>({ claude: [], codex: [] });
  const [draft, setDraft] = useState<ServerDraft>(EMPTY_DRAFT);
  const [alsoCodex, setAlsoCodex] = useState(false);
  const [replace, setReplace] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  const [note, setNote] = useState("");
  const [question, setQuestion] = useState<Question | null>(null);

  const claudePath = `${home}/${CLAUDE_CONFIG}`;
  const codexPath = `${home}/${CODEX_CONFIG}`;

  const readText = useCallback(async (path: string): Promise<ReadFile> => {
    try {
      const preview = await backend.call<Preview>("file_read", { root: home, path });
      if (preview.kind !== "text") return { ...EMPTY, exists: true, problem: `${path} isn't text, so it can't be changed here.` };
      if (preview.truncated) return { ...EMPTY, exists: true, problem: `${path} is too big to change here (over 512 KB); edit it by hand.` };
      return { exists: true, text: preview.text ?? "", version: preview.version ?? "", editable: preview.editable !== false, problem: "" };
    } catch {
      return { ...EMPTY };
    }
  }, [backend, home]);

  const refresh = useCallback(async () => {
    if (!home) return;
    const [claudeFile, codexFile] = await Promise.all([
      readText(claudePath), readText(codexPath),
    ]);
    const listed = claudeServers(claudeFile.text);
    setServers({ claude: listed.servers, codex: codexServers(codexFile.text) });
    if (listed.problem) setProblem(listed.problem);
    else if (claudeFile.problem) setProblem(claudeFile.problem);
  }, [home, claudePath, codexPath, readText]);

  useEffect(() => {
    let live = true;
    void backend.call<string | null>("mod_env_get", { name: "HOME" }).then((found) => { if (live && found) setHome(found); }, () => undefined);
    return () => { live = false; };
  }, [backend]);

  useEffect(() => { if (home) void refresh(); }, [home, refresh]);

  /** A copy of the file as it is now, next to it. No copy, no change. */
  const backup = async (path: string, text: string) => {
    if (!text) return;
    const stamp = new Date().toISOString().replace(/[:.]/g, "-");
    const parent = path.split("/").slice(0, -1).join("/");
    const name = `${path.split("/").pop()}.apex-${stamp}.bak`;
    try {
      await backend.call("file_create", { root: home, parent, name, folder: false });
      await backend.call("file_write", { root: home, path: `${parent}/${name}`, text });
    } catch {
      throw new Error(`Deck couldn't keep a copy of ${path}, so it wasn't changed.`);
    }
  };

  const save = async (path: string, current: ReadFile, text: string) => {
    if (!current.exists) {
      const parts = path.split("/");
      await backend.call("file_create", { root: home, parent: parts.slice(0, -1).join("/"), name: parts[parts.length - 1], folder: false });
    }
    await backend.call<string>("file_write", { root: home, path, text, expected: current.exists ? current.version : undefined });
  };

  const guard = (file: ReadFile, path: string) => {
    if (file.problem) return file.problem;
    if (file.exists && !file.editable) return `${path} is a link; change the file it points to instead.`;
    return "";
  };

  const addServer = async () => {
    setProblem(""); setNote(""); setBusy(true);
    try {
      const name = draft.name.trim();
      const claudeFile = await readText(claudePath);
      const blocked = guard(claudeFile, claudePath);
      if (blocked) { setProblem(blocked); return; }
      const next = withClaudeServer(claudeFile.text, draft, { overwrite: replace });
      if ("problem" in next) { setProblem(next.problem); return; }
      await backup(claudePath, claudeFile.text);
      await save(claudePath, claudeFile, next.text);
      let target = "Claude Code";
      let aside = "";
      if (alsoCodex) {
        const codexFile = await readText(codexPath);
        const codexNext = withCodexServer(codexFile.text, draft, { overwrite: replace });
        const codexBlocked = guard(codexFile, codexPath);
        if ("problem" in codexNext || codexBlocked) {
          aside = ` Codex was left alone: ${"problem" in codexNext ? codexNext.problem : codexBlocked}`;
        } else {
          try {
            await backup(codexPath, codexFile.text);
            await save(codexPath, codexFile, codexNext.text);
            target = "Claude Code and Codex";
          } catch (error) {
            aside = ` Codex was left alone: ${text(error)}`;
          }
        }
      }
      setDraft(EMPTY_DRAFT); setReplace(false);
      setNote(`Added ${name} to ${target}. Start a new turn to use it.${aside}`);
      await refresh();
    } catch (error) {
      setProblem(text(error));
    } finally {
      setBusy(false);
    }
  };

  const removeServer = async (where: "claude" | "codex", name: string) => {
    setProblem(""); setNote(""); setBusy(true);
    try {
      const path = where === "claude" ? claudePath : codexPath;
      const file = await readText(path);
      const blocked = guard(file, path);
      if (blocked) { setProblem(blocked); return; }
      const next = where === "claude" ? withoutClaudeServer(file.text, name) : withoutCodexServer(file.text, name);
      if ("problem" in next) { setProblem(next.problem); return; }
      await backup(path, file.text);
      await save(path, file, next.text);
      setNote(`Removed ${name} from ${where === "claude" ? "Claude Code" : "Codex"}.`);
      await refresh();
    } catch (error) {
      setProblem(text(error));
    } finally {
      setBusy(false);
    }
  };

  const askRemoveServer = (where: "claude" | "codex", name: string) => setQuestion({
    title: `Remove ${name}?`,
    body: `It comes out of ${where === "claude" ? "~/.claude.json" : "~/.codex/config.toml"}. Deck keeps a copy of the file beside it first.`,
    action: "Remove it",
    onConfirm: () => { setQuestion(null); void removeServer(where, name); },
  });

  return (
    <div className="xt-tools">
      <section className="xt-block" aria-labelledby="xt-servers">
        <h3 id="xt-servers">MCP servers</h3>
        <p className="muted">These are the agent CLIs&rsquo; own files, not a copy: what you add here works in every folder, in Deck and in the terminal. Claude Code reads <code>~/.claude.json</code>; Codex reads <code>~/.codex/config.toml</code>. A server that needs an OAuth sign-in still asks the first time an agent uses it.</p>
        {problem && <p className="error" role="alert">{problem}</p>}
        {note && <p className="muted" role="status">{note}</p>}
        <div className="xt-columns">
          <div>
            <h4>Claude Code</h4>
            {servers.claude.length === 0 ? <p className="muted">None configured.</p> : (
              <ul className="xt-list">
                {servers.claude.map((server) => (
                  <li key={server.name}>
                    <span className="xt-name">{server.name}</span>
                    <span className="xt-target" title={server.target}>{server.target || "no address"}</span>
                    <button type="button" className="ghost small" onClick={() => askRemoveServer("claude", server.name)}>Remove</button>
                  </li>
                ))}
              </ul>
            )}
          </div>
          <div>
            <h4>Codex</h4>
            {servers.codex.length === 0 ? <p className="muted">None configured.</p> : (
              <ul className="xt-list">
                {servers.codex.map((server) => (
                  <li key={server.name}>
                    <span className="xt-name">{server.name}</span>
                    <span className="xt-target" title={server.target}>{server.target || "no address"}</span>
                    {server.form === "table"
                      ? <button type="button" className="ghost small" onClick={() => askRemoveServer("codex", server.name)}>Remove</button>
                      : <span className="xt-tag">edit in the file</span>}
                  </li>
                ))}
              </ul>
            )}
          </div>
        </div>
        <div className="xt-form">
          <label>Name<input value={draft.name} onChange={(event) => setDraft({ ...draft, name: event.target.value })} placeholder="my-server" autoComplete="off" spellCheck={false} /></label>
          <label>Connect with
            <select value={draft.transport} onChange={(event) => setDraft({ ...draft, transport: event.target.value === "command" ? "command" : "url" })}>
              <option value="url">An address (http or https)</option>
              <option value="command">A program on this Mac</option>
            </select>
          </label>
          {draft.transport === "url"
            ? <label className="xt-wide">Address<input value={draft.url} onChange={(event) => setDraft({ ...draft, url: event.target.value })} placeholder="https://example.com/mcp" autoComplete="off" spellCheck={false} /></label>
            : <>
                <label className="xt-wide">Program<input value={draft.program} onChange={(event) => setDraft({ ...draft, program: event.target.value })} placeholder="/opt/homebrew/bin/npx" autoComplete="off" spellCheck={false} /></label>
                <label className="xt-wide">Arguments<input value={draft.args} onChange={(event) => setDraft({ ...draft, args: event.target.value })} placeholder="-y some-mcp-server" autoComplete="off" spellCheck={false} /></label>
              </>}
          <div className="xt-actions">
            <label className="xt-check"><input type="checkbox" checked={alsoCodex} onChange={(event) => setAlsoCodex(event.target.checked)} />Also add it to Codex</label>
            <label className="xt-check"><input type="checkbox" checked={replace} onChange={(event) => setReplace(event.target.checked)} />Replace it if it&rsquo;s already there</label>
            <button type="button" className="primary" disabled={busy} onClick={() => void addServer()}>Add server</button>
          </div>
          <p className="muted">Arguments are split on spaces; put quotes around one that has spaces. Addresses are written as typed, and nothing is sent anywhere until an agent uses the server. Passwords and headers aren&rsquo;t handled here: add those in the file itself.</p>
        </div>
      </section>

      {question && <ConfirmDialog question={question} onCancel={() => setQuestion(null)} />}
    </div>
  );
}

function text(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
