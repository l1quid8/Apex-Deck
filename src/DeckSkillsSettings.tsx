import { useEffect, useId, useState, useSyncExternalStore, type ChangeEvent, type ReactNode } from "react";
import type { Backend } from "./backend";
import { deckSkillCategory, searchDeckSkills, type DeckSkillCategory } from "./deckSkills";
import type { PersonaWriter } from "./personaDraft";
import { bytes, readPicture, readTextFile, resourceName, SKILL_BODY_MAX, SKILL_RESOURCES_MAX, joinSections, type PickedFile } from "./skillFiles";
import { skillStudio, type Draft, type SkillStudio, type StudioState } from "./skillStudio";
import { skillWriters } from "./skillWriters";
import type { ParticipantConfig } from "./types";
import "./deck-skills.css";

const CATEGORIES: readonly ("All" | DeckSkillCategory)[] = ["All", "Mine", "Design", "Engineering", "Quality"];
const PICTURES_MAX = 4;
const REFERENCES_MAX = 8;
const LINKS_MAX = 4;

const picked = (event: ChangeEvent<HTMLInputElement>): File[] => {
  const files = [...(event.target.files ?? [])];
  // Picking the same file again must still count as a change.
  event.target.value = "";
  return files;
};
const asPicked = (file: File): PickedFile => ({ path: file.webkitRelativePath || file.name, size: file.size, text: () => file.text() });

/** A button that opens the file picker. */
function Pick({ children, onFiles, disabled, folder, accept, multiple = true }: { children: ReactNode; onFiles(files: File[]): void; disabled?: boolean; folder?: boolean; accept?: string; multiple?: boolean }) {
  return <label className={`dsk-btn${disabled ? " disabled" : ""}`}>
    <input type="file" className="dsk-file" disabled={disabled} accept={accept} multiple={multiple} {...(folder ? { webkitdirectory: "" } : {})} onChange={(event) => onFiles(picked(event))} />
    {children}
  </label>;
}

function WriterSelect({ label, writers, value, onChange, disabled }: { label: string; writers: PersonaWriter[]; value: string; onChange(key: string): void; disabled?: boolean }) {
  return <label className="dsk-field">{label}
    <select value={value} disabled={disabled} onChange={(event) => onChange(event.target.value)}>
      {writers.map((writer) => <option key={writer.key} value={writer.key}>{writer.label}</option>)}
    </select>
  </label>;
}

/**
 * Deck skills on one machine: the library, writing a skill with an AI, and
 * editing one. Settings and the phone both show it. `links` is off where the
 * machine won't fetch web pages for this window.
 */
export function DeckSkillsSettings({ backend, profiles, disabledProviders, machine = "this machine", links = false, phone = false }: {
  backend: Backend;
  profiles: ParticipantConfig[];
  disabledProviders: readonly string[];
  machine?: string;
  links?: boolean;
  phone?: boolean;
}) {
  const studio = skillStudio(backend);
  const state = useSyncExternalStore(studio.subscribe, studio.get);
  const available = studio.available();
  const [writers, setWriters] = useState<PersonaWriter[] | null>(null);
  const [writerKey, setWriterKey] = useState("");
  useEffect(() => { if (available) void studio.refresh(); }, [studio, available]);
  const disabled = disabledProviders.join(",");
  useEffect(() => {
    if (!available) return;
    let current = true;
    void skillWriters(backend, profiles, disabledProviders).then((list) => { if (current) setWriters(list); });
    return () => { current = false; };
  }, [backend, available, profiles, disabled]);
  const writer = writers?.find((item) => item.key === writerKey) ?? writers?.[0];

  const messages = <>
    {state.problem && <p className="dsk-problem" role="alert">{state.problem}</p>}
    <p className="dsk-status" role="status">{state.status}</p>
  </>;
  const shared = { studio, state, messages, writers: writers ?? [], writer, onWriter: setWriterKey, machine };
  return (
    <section className={`dsk-library${phone ? " dsk-phone" : ""}`} aria-label="Deck skills">
      {state.view === "create" ? <Creator {...shared} loading={writers === null} links={links} />
        : state.view === "draft" && state.draft ? <Editor {...shared} draft={state.draft} />
          : state.view === "detail" && state.open ? <Detail studio={studio} state={state} messages={messages} available={available} machine={machine} />
            : <Library studio={studio} state={state} messages={messages} available={available} machine={machine} phone={phone} />}
    </section>
  );
}

function Library({ studio, state, messages, available, machine, phone }: { studio: SkillStudio; state: StudioState; messages: ReactNode; available: boolean; machine: string; phone: boolean }) {
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<"All" | DeckSkillCategory>("All");
  const builtIn = searchDeckSkills().length;
  const visible = searchDeckSkills(query, state.skills).filter((skill) => category === "All" || deckSkillCategory(skill.id) === category);
  const busy = state.busy !== "";
  return <>
    <p className="muted dsk-lead">
      Guides an agent reads before it works. Pick them from <strong>Tools → Skills</strong>; each pick applies to that message only.
      Skill folders in <code>~/.claude/skills</code> and <code>~/.codex/skills</code> are left untouched.
    </p>
    {state.draft && <div className="dsk-resume">
      <span><strong>{state.draft.title || "Untitled skill"}</strong> <span className="dsk-pill warn">Draft · not saved</span></span>
      <button type="button" className="dsk-btn" onClick={() => studio.show("draft")}>Continue</button>
    </div>}
    {messages}
    {state.loadError && <p className="dsk-problem" role="alert">Couldn't read your skills on {machine}. {state.loadError} <button type="button" className="dsk-btn" onClick={() => void studio.refresh()}>Try again</button></p>}
    <div className="dsk-panel">
      <div className="dsk-panel-head">
        <h3>Library</h3>
        <span className="muted">{builtIn} built in, {state.skills.length} yours</span>
        <span className="dsk-actions">
          <button type="button" className="dsk-btn primary" disabled={!available} onClick={() => studio.show("create")}>Create a skill</button>
          <Pick disabled={!available || busy} accept=".md,.markdown,.txt" multiple={false} onFiles={(files) => void studio.importFiles(files.map(asPicked))}>Import file</Pick>
          {!phone && <Pick folder disabled={!available || busy} onFiles={(files) => void studio.importFiles(files.map(asPicked))}>Import folder</Pick>}
        </span>
      </div>
      {!available && <p className="muted dsk-pad">Update Deck on {machine} to create your own skills.</p>}
      <div className="dsk-controls">
        <input className="dsk-search" type="search" aria-label="Search Deck skills" placeholder="Search skills…" value={query} onChange={(event) => setQuery(event.target.value)} />
        <div className="dsk-filters" role="group" aria-label="Filter skills by category">
          {CATEGORIES.map((item) => <button key={item} type="button" className={`dsk-filter${category === item ? " active" : ""}`} aria-pressed={category === item} onClick={() => setCategory(item)}>{item}</button>)}
        </div>
      </div>
      {visible.length === 0
        ? <p className="muted dsk-pad" role="status">{category === "Mine" && !query.trim() ? "You haven't made a skill yet." : "No skills match your filter."}</p>
        : <ul className="dsk-list">
          {visible.map((skill) => <li key={skill.id} className="dsk-row">
            <div className="dsk-row-copy"><strong>{skill.title}</strong><small>{skill.description}</small></div>
            <span className={`dsk-pill${skill.mine ? " mine" : ""}`}>{skill.mine ? "Mine" : "Built in"}</span>
            <button type="button" className="dsk-btn" aria-label={`Open ${skill.title}`} disabled={busy} onClick={() => void studio.open(skill.id)}>Open</button>
          </li>)}
        </ul>}
    </div>
    {state.skipped.length > 0 && <details className="dsk-skipped">
      <summary>{state.skipped.length === 1 ? "1 folder isn't a skill Deck can use" : `${state.skipped.length} folders aren't skills Deck can use`}</summary>
      <ul>{state.skipped.map((item) => <li key={item.folder}><code>{item.folder}</code> {item.why}</li>)}</ul>
    </details>}
    {available && <div className="dsk-panel">
      <div className="dsk-panel-head"><h3>Preferences</h3></div>
      <label className="dsk-row">
        <span className="dsk-row-copy"><strong>Let agents load skills themselves</strong><small>An agent can look up and read a skill that fits its work. Each one shows in its steps. A skill never gives an agent more access.</small></span>
        <input type="checkbox" role="switch" checked={state.agentsLoad ?? false} disabled={state.agentsLoad === null || busy} onChange={(event) => void studio.setAgentsLoad(event.target.checked)} />
      </label>
    </div>}
  </>;
}

type WriterProps = { studio: SkillStudio; state: StudioState; messages: ReactNode; writers: PersonaWriter[]; writer: PersonaWriter | undefined; onWriter(key: string): void; machine: string };

function Creator({ studio, state, messages, writers, writer, onWriter, loading, links }: WriterProps & { loading: boolean; links: boolean }) {
  const { brief } = state;
  const [adding, setAdding] = useState<"" | "link" | "code">("");
  const [text, setText] = useState("");
  const [problem, setProblem] = useState("");
  const briefId = useId();
  const busy = state.busy !== "";
  const names = brief.references.map((item) => item.name);
  /** Add each file that can be read, and say why the others can't. */
  const each = async (files: File[], add: (file: File) => Promise<void>) => {
    const failed: string[] = [];
    for (const file of files) await add(file).catch((error: unknown) => failed.push(String(error instanceof Error ? error.message : error)));
    setProblem([...new Set(failed)].join(" "));
  };
  const addFiles = (files: File[]) => each(files, async (file) => {
    const content = await readTextFile(asPicked(file));
    const { references } = studio.get().brief;
    if (references.length >= REFERENCES_MAX) throw new Error(`Add up to ${REFERENCES_MAX} files.`);
    studio.setBrief({ references: [...references, { name: resourceName(file.name, references.map((item) => item.name)), text: content }] });
  });
  const addPictures = (files: File[]) => each(files, async (file) => {
    if (studio.get().brief.images.length >= PICTURES_MAX) throw new Error(`Add up to ${PICTURES_MAX} pictures.`);
    const data = await readPicture(file);
    const { images } = studio.get().brief;
    if (images.length < PICTURES_MAX) studio.setBrief({ images: [...images, { name: file.name, data }] });
  });
  const addText = () => {
    const value = text.trim();
    if (!value) return;
    if (adding === "link") {
      if (!/^https?:\/\/\S+$/i.test(value)) { setProblem("Enter a full address that starts with https://"); return; }
      studio.setBrief({ urls: [...new Set([...brief.urls, value])] });
    } else studio.setBrief({ references: [...brief.references, { name: resourceName("pasted-code.txt", names), text: value }] });
    setText(""); setAdding(""); setProblem("");
  };
  return <>
    <button type="button" className="dsk-back" onClick={() => studio.show("library")}>‹ Skills</button>
    <h3 className="dsk-title">Create a skill</h3>
    <p className="muted dsk-lead">Say what it should teach and add examples of what good looks like. An AI writes a draft you can edit. Nothing is saved until you keep it.</p>
    {messages}
    <div className="dsk-panel dsk-form">
      <label className="dsk-field" htmlFor={briefId}>What should this skill teach?</label>
      <textarea id={briefId} rows={5} maxLength={4000} disabled={busy} value={brief.text} placeholder="e.g. iOS screens that feel like Apple's: spacing, type steps, one accent, 44 px targets, and what to check before calling a screen done." onChange={(event) => studio.setBrief({ text: event.target.value })} />
      <div className="dsk-field">References</div>
      <div className="dsk-chips">
        <Pick disabled={busy || brief.images.length >= PICTURES_MAX} accept="image/*" onFiles={(files) => void addPictures(files)}>Images</Pick>
        <Pick disabled={busy || names.length >= REFERENCES_MAX} onFiles={(files) => void addFiles(files)}>Files</Pick>
        {links && <button type="button" className="dsk-btn" aria-expanded={adding === "link"} disabled={busy || brief.urls.length >= LINKS_MAX} onClick={() => { setAdding(adding === "link" ? "" : "link"); setText(""); }}>Links</button>}
        <button type="button" className="dsk-btn" aria-expanded={adding === "code"} disabled={busy || names.length >= REFERENCES_MAX} onClick={() => { setAdding(adding === "code" ? "" : "code"); setText(""); }}>Code</button>
      </div>
      {adding && <div className="dsk-add">
        {adding === "link"
          ? <input type="url" aria-label="Web address" placeholder="https://…" value={text} onChange={(event) => setText(event.target.value)} onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); addText(); } }} />
          : <textarea aria-label="Code sample" rows={5} spellCheck={false} value={text} onChange={(event) => setText(event.target.value)} />}
        <button type="button" className="dsk-btn" disabled={!text.trim()} onClick={addText}>Add</button>
      </div>}
      {problem && <p className="dsk-problem" role="alert">{problem}</p>}
      {(names.length > 0 || brief.images.length > 0 || brief.urls.length > 0) && <ul className="dsk-refs" aria-label="Added references">
        {[
          ...brief.images.map((image, at) => ({ key: `i${at}`, name: image.name, drop: () => studio.setBrief({ images: brief.images.filter((_, i) => i !== at) }) })),
          ...brief.references.map((item, at) => ({ key: `f${at}`, name: item.name, drop: () => studio.setBrief({ references: brief.references.filter((_, i) => i !== at) }) })),
          ...brief.urls.map((url, at) => ({ key: `u${at}`, name: url, drop: () => studio.setBrief({ urls: brief.urls.filter((_, i) => i !== at) }) })),
        ].map((item) => <li key={item.key}><span>{item.name}</span><button type="button" className="dsk-x" aria-label={`Remove ${item.name}`} disabled={busy} onClick={item.drop}>×</button></li>)}
      </ul>}
      {writers.length > 0
        ? <WriterSelect label="Written by" writers={writers} value={writer?.key ?? ""} onChange={onWriter} disabled={busy} />
        : <p className="muted">{loading ? "Looking for your AIs…" : "Install or turn on an AI in Models & providers to have a draft written. You can still write one yourself."}</p>}
      {state.draft?.dirty && <p className="muted">This replaces your current draft, “{state.draft.title || "Untitled"}”.</p>}
      <div className="dsk-foot">
        {state.busy === "draft"
          ? <><span role="status">Writing… this can take a few minutes. You can leave this page.</span><button type="button" className="dsk-btn" onClick={() => studio.cancel()}>Cancel</button></>
          : <><button type="button" className="dsk-btn primary" disabled={busy || !writer || !brief.text.trim()} onClick={() => writer && void studio.write(writer)}>Generate draft</button>
            <button type="button" className="dsk-btn" disabled={busy} onClick={() => studio.blank()}>Write it myself</button></>}
      </div>
    </div>
  </>;
}

function Editor({ studio, state, messages, writers, writer, onWriter, draft, machine }: WriterProps & { draft: Draft }) {
  const { answers, ask } = draft;
  const [testing, setTesting] = useState(false);
  const [prompt, setPrompt] = useState("");
  const [problem, setProblem] = useState("");
  const [discarding, setDiscarding] = useState(false);
  const busy = state.busy !== "";
  const size = bytes(joinSections(draft.sections));
  const note = [
    ...draft.questions.flatMap((q) => (answers[q.question]?.trim() ? [`${q.question}\n${answers[q.question].trim()}`] : [])),
    ...(ask.trim() ? [ask.trim()] : []),
  ].join("\n\n");
  const section = (at: number, patch: Partial<Draft["sections"][number]>) => studio.change({ sections: draft.sections.map((item, i) => (i === at ? { ...item, ...patch } : item)) });
  const missing = !draft.title.trim() ? "Add a title to save." : !draft.description.trim() ? "Say when to use it to save." : size === 0 ? "Add instructions to save." : size > SKILL_BODY_MAX ? `Shorten the instructions to ${SKILL_BODY_MAX / 1024} KB to save. They are ${Math.ceil(size / 1024)} KB.` : "";
  const addFiles = async (files: File[]) => {
    const failed: string[] = [];
    for (const file of files) {
      try {
        const text = await readTextFile(asPicked(file));
        const now = studio.get().draft?.resources ?? [];
        if (now.length >= SKILL_RESOURCES_MAX) throw new Error(`A skill keeps up to ${SKILL_RESOURCES_MAX} files.`);
        studio.change({ resources: [...now, { name: resourceName(file.name, now.map((item) => item.name)), text }] });
      } catch (error) { failed.push(String(error instanceof Error ? error.message : error)); }
    }
    setProblem([...new Set(failed)].join(" "));
  };
  return <>
    <button type="button" className="dsk-back" onClick={() => studio.show("library")}>‹ Skills</button>
    <div className="dsk-head">
      <h3 className="dsk-title">{draft.title || "Untitled skill"}</h3>
      {(draft.dirty || !draft.id) && <span className="dsk-pill warn">{draft.id ? "Changes not saved" : "Draft · not saved"}</span>}
    </div>
    <p className="muted dsk-lead">{draft.origin} Every section is editable.</p>
    {draft.notes.map((item) => <p key={item} className="dsk-note">{item}</p>)}
    {draft.questions.length > 0 && <div className="dsk-questions">
      <strong>{draft.questions.length === 1 ? "One question" : `${draft.questions.length} questions`} before this is good</strong>
      {draft.questions.map((q) => <label key={q.question} className="dsk-field">{q.question}
        <input value={answers[q.question] ?? ""} disabled={busy} maxLength={1000} placeholder={q.assumed ? `Assumed: ${q.assumed}` : "Your answer"} onChange={(event) => studio.tell({ answers: { ...answers, [q.question]: event.target.value } })} />
      </label>)}
    </div>}
    <fieldset className="dsk-edit" disabled={busy}>
      <label className="dsk-field">Title<input value={draft.title} maxLength={80} onChange={(event) => studio.change({ title: event.target.value })} /></label>
      <label className="dsk-field">When to use it<textarea rows={2} maxLength={1024} value={draft.description} onChange={(event) => studio.change({ description: event.target.value })} /></label>
      {draft.sections.map((item, at) => <div key={at} className="dsk-panel dsk-section">
        <div className="dsk-panel-head">
          <input className="dsk-heading" aria-label={`Heading of section ${at + 1}`} placeholder={at === 0 ? "Instructions" : "Heading"} value={item.heading} onChange={(event) => section(at, { heading: event.target.value })} />
          {draft.sections.length > 1 && <button type="button" className="dsk-x" aria-label={`Remove ${item.heading || "this section"}`} onClick={() => studio.change({ sections: draft.sections.filter((_, i) => i !== at) })}>×</button>}
        </div>
        <textarea aria-label={item.heading || "Instructions"} rows={Math.min(16, Math.max(3, item.text.split("\n").length + 1))} value={item.text} onChange={(event) => section(at, { text: event.target.value })} />
      </div>)}
      <div><button type="button" className="dsk-btn" onClick={() => studio.change({ sections: [...draft.sections, { heading: "New section", text: "" }] })}>Add a section</button></div>
      <div className="dsk-panel">
        <div className="dsk-panel-head"><h4>Reference files</h4><span className="muted">Text an agent can open when it needs it</span>
          <span className="dsk-actions"><Pick disabled={busy || draft.resources.length >= SKILL_RESOURCES_MAX} onFiles={(files) => void addFiles(files)}>Add files</Pick></span></div>
        {draft.resources.map((item) => <details key={item.name} className="dsk-resource">
          <summary>{item.name}</summary>
          <pre className="dsk-body">{item.text}</pre>
          <button type="button" className="dsk-btn" onClick={() => studio.change({ resources: draft.resources.filter((other) => other.name !== item.name) })}>Remove {item.name}</button>
        </details>)}
      </div>
      {problem && <p className="dsk-problem" role="alert">{problem}</p>}
    </fieldset>
    {writers.length > 0 && <div className="dsk-panel dsk-form">
      <label className="dsk-field">Ask for a change<textarea rows={2} maxLength={3000} disabled={busy} value={ask} placeholder="e.g. Shorter, and SwiftUI only" onChange={(event) => studio.tell({ ask: event.target.value })} /></label>
      <WriterSelect label="AI" writers={writers} value={writer?.key ?? ""} onChange={onWriter} disabled={busy} />
      <div className="dsk-foot">
        {state.busy === "draft"
          ? <><span role="status">Rewriting…</span><button type="button" className="dsk-btn" onClick={() => studio.cancel()}>Cancel</button></>
          : <button type="button" className="dsk-btn" disabled={busy || !note} onClick={() => writer && void studio.write(writer, note)}>Update draft</button>}
      </div>
      {testing && <>
        <label className="dsk-field">Test prompt<textarea rows={2} maxLength={4000} disabled={busy} value={prompt} placeholder="Something you'd ask an agent to do with this skill" onChange={(event) => setPrompt(event.target.value)} /></label>
        <div className="dsk-foot">
          {state.busy === "test"
            ? <><span role="status">Trying it…</span><button type="button" className="dsk-btn" onClick={() => studio.cancel()}>Cancel</button></>
            : <button type="button" className="dsk-btn" disabled={busy || !writer || !prompt.trim() || !!missing} onClick={() => writer && void studio.test(writer, prompt)}>Run test</button>}
          <span className="muted">One reply, with no tools or files.</span>
        </div>
        {state.reply && <div role="status"><strong>{state.reply.by} answered</strong><pre className="dsk-body">{state.reply.text}</pre></div>}
      </>}
    </div>}
    {messages}
    <div className="dsk-foot">
      <button type="button" className="dsk-btn primary" disabled={busy || !!missing || (!!draft.id && !draft.dirty)} onClick={() => void studio.save()}>{state.busy === "save" ? "Saving…" : draft.id ? "Save changes" : "Save to library"}</button>
      {writers.length > 0 && !testing && <button type="button" className="dsk-btn" disabled={busy} onClick={() => setTesting(true)}>Test on a prompt</button>}
      {!draft.id && <button type="button" className="dsk-btn" disabled={busy} onClick={() => studio.show("create")}>Back to brief</button>}
      <span className="dsk-actions">{discarding
        ? <><span>Discard this {draft.id ? "change" : "draft"}?</span><button type="button" className="dsk-btn danger" onClick={() => studio.discard()}>Discard</button><button type="button" className="dsk-btn" onClick={() => setDiscarding(false)}>Keep</button></>
        : <button type="button" className="dsk-btn" disabled={state.busy === "save"} onClick={() => (draft.dirty ? setDiscarding(true) : studio.discard())}>{draft.dirty ? "Discard" : "Close"}</button>}</span>
    </div>
    <p className="muted">{missing || `Saves on ${machine}. Agents can use it as soon as you do.`}</p>
  </>;
}

function Detail({ studio, state, messages, available, machine }: { studio: SkillStudio; state: StudioState; messages: ReactNode; available: boolean; machine: string }) {
  const skill = state.open!;
  const mine = state.skills.some((item) => item.id === skill.id) || skill.mine === true;
  const [deleting, setDeleting] = useState(false);
  const busy = state.busy !== "";
  return <>
    <button type="button" className="dsk-back" onClick={() => studio.show("library")}>‹ Skills</button>
    <div className="dsk-head">
      <h3 className="dsk-title">{skill.title}</h3>
      <span className={`dsk-pill${mine ? " mine" : ""}`}>{mine ? "Mine" : "Built in"}</span>
    </div>
    <p className="muted dsk-lead">{skill.description}</p>
    {messages}
    {available && <div className="dsk-foot">
      {mine && <button type="button" className="dsk-btn primary" disabled={busy} onClick={() => studio.edit(skill, false)}>Edit</button>}
      <button type="button" className="dsk-btn" disabled={busy} onClick={() => studio.edit(skill, true)}>Duplicate and edit</button>
      <button type="button" className="dsk-btn" disabled={busy} title={`Copies it to Downloads on ${machine}`} onClick={() => void studio.exportSkill(skill.id)}>Export</button>
      {mine && <span className="dsk-actions">{deleting
        ? <><span>Delete it from {machine}?</span><button type="button" className="dsk-btn danger" disabled={busy} onClick={() => void studio.remove(skill.id)}>Delete</button><button type="button" className="dsk-btn" onClick={() => setDeleting(false)}>Keep</button></>
        : <button type="button" className="dsk-btn danger" disabled={busy} onClick={() => setDeleting(true)}>Delete…</button>}</span>}
    </div>}
    <pre className="dsk-body dsk-full">{skill.body}</pre>
    {skill.resources.map((item) => <details key={item.name} className="dsk-resource"><summary>{item.name}</summary><pre className="dsk-body">{item.text}</pre></details>)}
  </>;
}
