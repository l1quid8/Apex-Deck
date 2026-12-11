import { useCallback, useEffect, useState } from "react";

import type { Backend } from "./backend";
import { ConfirmDialog, type Question } from "./ConfirmDialog";
import { CLAUDE_CONFIG, CLAUDE_SKILLS, CODEX_CONFIG, CODEX_SKILLS, EMPTY_DRAFT, claudeServers, codexServers, skillNameFromPath, withClaudeServer, withCodexServer, withoutClaudeServer, withoutCodexServer, type ListedServer, type ServerDraft } from "./extensionsConfig";
import "./extensions-tools.css";

// Settings → Extensions, by hand: the MCP servers and skills the agent CLIs on
// this machine read from their own config files. Deck shows what is there and
// edits those files, so the same servers work in every app that reads them.

type Preview = { kind: string; text?: string; truncated?: boolean; version?: string; editable?: boolean; size?: number };

interface ReadFile { exists: boolean; text: string; version: string; editable: boolean; problem: string }

interface SkillFolders { claude: string[]; codex: string[] }

const EMPTY: ReadFile = { exists: false, text: "", version: "", editable: true, problem: "" };

export function ExtensionsToolsSettings({ backend }: { backend: Backend }) {
  if (backend.demo || backend.host?.id !== "local") {
    return <p role="status">Only the local host owner can add MCP servers and skills.</p>;
  }
  return <LocalExtensions key={backend.host?.id} backend={backend} />;
}

function LocalExtensions({ backend }: { backend: Backend }) {
  const [home, setHome] = useState("");
  const [servers, setServers] = useState<{ claude: ListedServer[]; codex: ListedServer[] }>({ claude: [], codex: [] });
  const [skills, setSkills] = useState<SkillFolders>({ claude: [], codex: [] });
  const [draft, setDraft] = useState<ServerDraft>(EMPTY_DRAFT);
  const [alsoCodex, setAlsoCodex] = useState(false);
  const [replace, setReplace] = useState(false);
  const [intoClaude, setIntoClaude] = useState(true);
  const [intoCodex, setIntoCodex] = useState(true);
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

  const listFolder = useCallback(async (path: string): Promise<string[]> => {
    try {
      const folder = await backend.call<{ folders: string[] }>("folder_list", { path });
      return folder.folders ?? [];
    } catch {
      return [];
    }
  }, [backend]);

  const refresh = useCallback(async () => {
    if (!home) return;
    const [claudeFile, codexFile, claudeSkills, codexSkills] = await Promise.all([
      readText(claudePath), readText(codexPath), listFolder(`${home}/${CLAUDE_SKILLS}`), listFolder(`${home}/${CODEX_SKILLS}`),
    ]);
    const listed = claudeServers(claudeFile.text);
    setServers({ claude: listed.servers, codex: codexServers(codexFile.text) });
    setSkills({ claude: claudeSkills, codex: codexSkills });
    if (listed.problem) setProblem(listed.problem);
    else if (claudeFile.problem) setProblem(claudeFile.problem);
  }, [home, claudePath, codexPath, readText, listFolder]);

  useEffect(() => {
    let live = true;
    void backend.call<string | null>("mod_env_get", { name: "HOME" }).then((found) => { if (live && found) setHome(found); }, () => undefined);
    return () => { live = false; };
  }, [backend]);

  useEffect(() => { if (home) void refresh(); }, [home, refresh]);

  /** Keep the file as it was, next to itself, before Deck changes it. */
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

  const exists = async (path: string) => {
    try { return (await backend.call<boolean[]>("paths_exist", { targets: [path] }))[0] === true; } catch { return false; }
  };

  const ensureFolder = async (path: string) => {
    const name = path.split("/").filter(Boolean).pop() ?? "";
    if (!name || (await exists(path))) return;
    const parent = path.split("/").slice(0, -1).join("/") || "/";
    if (parent !== path && parent !== "/") await ensureFolder(parent);
    await backend.call("file_create", { root: home, parent, name, folder: true }).catch(() => undefined);
  };

  const addSkill = async () => {
    setProblem(""); setNote("");
    if (!intoClaude && !intoCodex) { setProblem("Choose where the skill goes: Claude Code, Codex, or both."); return; }
    let source: string | null = null;
    try { source = await backend.pickFolder(); } catch (error) { setProblem(text(error)); return; }
    if (!source) return;
    const name = skillNameFromPath(source);
    if (!name) { setProblem("That folder's name can't be a skill name. Use letters, digits, dots, - and _."); return; }
    setBusy(true);
    const done: string[] = [];
    try {
      for (const where of [{ on: intoClaude, dir: CLAUDE_SKILLS, label: "Claude Code" }, { on: intoCodex, dir: CODEX_SKILLS, label: "Codex" }]) {
        if (!where.on) continue;
        const parent = `${home}/${where.dir}`;
        const target = `${parent}/${name}`;
        if (!(await exists(target))) {
          await ensureFolder(parent);
          const copy = await backend.call<{ exit_code: number; stderr: string }>("mod_process_run", { argv: ["cp", "-R", source, target], timeoutMs: 60_000 });
          if (copy.exit_code !== 0) throw new Error(copy.stderr.trim() || `Couldn't copy ${name} into ${where.dir}.`);
        } else {
          throw new Error(`${name} is already in ${where.dir}. Remove it first if you want this copy instead.`);
        }
        done.push(where.label);
      }
      setNote(`Added the ${name} skill to ${done.join(" and ")}. Start a new turn to use it.`);
      await refresh();
    } catch (error) {
      setProblem(`${text(error)}${done.length ? ` It was still added to ${done.join(" and ")}.` : ""}`);
      await refresh();
    } finally {
      setBusy(false);
    }
  };

  const removeSkill = async (where: "claude" | "codex", name: string) => {
    setProblem(""); setNote(""); setBusy(true);
    try {
      await backend.call("file_trash", { root: home, path: `${home}/${where === "claude" ? CLAUDE_SKILLS : CODEX_SKILLS}/${name}` });
      setNote(`Moved ${name} to the Trash.`);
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

  const askRemoveSkill = (where: "claude" | "codex", name: string) => setQuestion({
    title: `Remove the ${name} skill?`,
    body: `The folder goes to the Trash, so it can be put back from there.`,
    action: "Move to Trash",
    onConfirm: () => { setQuestion(null); void removeSkill(where, name); },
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

      <section className="xt-block" aria-labelledby="xt-skills">
        <h3 id="xt-skills">Skills</h3>
        <p className="muted">A skill is a folder with a <code>SKILL.md</code> in it. Deck copies the folder you pick into the CLIs&rsquo; own skills folders, so it works in Deck and in the terminal.</p>
        <div className="xt-columns">
          <div>
            <h4>Claude Code</h4>
            {skills.claude.length === 0 ? <p className="muted">None.</p> : (
              <ul className="xt-list">
                {skills.claude.map((name) => (
                  <li key={name}><span className="xt-name">{name}</span><button type="button" className="ghost small" onClick={() => askRemoveSkill("claude", name)}>Remove</button></li>
                ))}
              </ul>
            )}
          </div>
          <div>
            <h4>Codex</h4>
            {skills.codex.length === 0 ? <p className="muted">None.</p> : (
              <ul className="xt-list">
                {skills.codex.map((name) => (
                  <li key={name}><span className="xt-name">{name}</span><button type="button" className="ghost small" onClick={() => askRemoveSkill("codex", name)}>Remove</button></li>
                ))}
              </ul>
            )}
          </div>
        </div>
        <div className="xt-actions">
          <label className="xt-check"><input type="checkbox" checked={intoClaude} onChange={(event) => setIntoClaude(event.target.checked)} />Claude Code</label>
          <label className="xt-check"><input type="checkbox" checked={intoCodex} onChange={(event) => setIntoCodex(event.target.checked)} />Codex</label>
          <button type="button" disabled={busy} onClick={() => void addSkill()}>Add a skill folder…</button>
        </div>
      </section>

      {question && <ConfirmDialog question={question} onCancel={() => setQuestion(null)} />}
    </div>
  );
}

function text(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
