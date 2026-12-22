// One machine's skills: its library, and the skill being written. Lives as
// long as the connection, so closing Settings or a phone sheet doesn't lose a
// draft or an answer that is still on its way.
import type { Backend } from "./backend.ts";
import { loadDeckSkill, searchDeckSkills, type DeckSkill } from "./deckSkills.ts";
import type { PersonaWriter } from "./personaDraft.ts";
import { importSkill, instructionsOf, joinSections, SKILL_RESOURCES_MAX, splitSections, type PickedFile, type Section, type SkillInput, type SkillResource } from "./skillFiles.ts";

export interface SkillQuestion { question: string; assumed: string }
export interface StoredSkill extends DeckSkill { body: string; resources: SkillResource[] }
export interface Draft {
  /** Set when this changes a saved skill. */
  id?: string;
  title: string;
  description: string;
  sections: Section[];
  resources: SkillResource[];
  questions: SkillQuestion[];
  notes: string[];
  /** "Written by Claude Code from your brief", "Imported", … */
  origin: string;
  dirty: boolean;
  /** Written from the brief, so saving it finishes the brief too. */
  fromBrief?: boolean;
  /** What the person has typed for the writer: answers by question, and a change to make. */
  answers: Record<string, string>;
  ask: string;
}
export interface Brief { text: string; references: SkillResource[]; images: { name: string; data: string }[]; urls: string[] }
export type View = "library" | "create" | "draft" | "detail";
export type Busy = "" | "draft" | "test" | "save" | "delete" | "export" | "import" | "open" | "setting";
export interface StudioState {
  skills: DeckSkill[];
  skipped: { folder: string; why: string }[];
  agentsLoad: boolean | null;
  loadError: string;
  view: View;
  open: StoredSkill | null;
  brief: Brief;
  draft: Draft | null;
  reply: { by: string; text: string } | null;
  busy: Busy;
  problem: string;
  status: string;
}

const emptyBrief = (): Brief => ({ text: "", references: [], images: [], urls: [] });
const unasked = { questions: [], answers: {}, ask: "" };
const words = (error: unknown) => String(error instanceof Error ? error.message : error);

type Host = Pick<Backend, "call" | "supports" | "onSkillsChanged">;

export class SkillStudio {
  private state: StudioState = {
    skills: [], skipped: [], agentsLoad: null, loadError: "", view: "library", open: null, brief: emptyBrief(), draft: null, reply: null, busy: "", problem: "", status: "",
  };
  private listeners = new Set<() => void>();
  private run = 0;
  private read = 0;
  private reading: Promise<void> | null = null;
  private watching = false;
  private readonly host: Host;
  private readonly bundled: (id: string) => Promise<string>;

  constructor(host: Host, bundled: (id: string) => Promise<string> = loadDeckSkill) {
    this.host = host;
    this.bundled = bundled;
  }

  get = () => this.state;
  /** The person's own skills, for the pickers and message chips. */
  mine = () => this.state.skills;
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };
  private set(patch: Partial<StudioState>) {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  /** False on the browser preview and on machines with an older Deck. */
  available = () => this.host.supports?.("skills_v1") === true;

  /** Panes that ask together share one read; `again` is for news of a change. */
  refresh(again = false): Promise<void> {
    if (!this.available()) return Promise.resolve();
    if (this.reading && !again) return this.reading;
    const reading = this.readList().finally(() => { if (this.reading === reading) this.reading = null; });
    return this.reading = reading;
  }
  private async readList(): Promise<void> {
    if (!this.watching && this.host.onSkillsChanged) {
      this.watching = true;
      this.host.onSkillsChanged(() => { void this.refresh(true); }).catch(() => { this.watching = false; });
    }
    const turn = ++this.read;
    try {
      const list = await this.host.call<{ skills: DeckSkill[]; skipped: StudioState["skipped"]; agentsLoad: boolean }>("skills_list", {});
      if (turn !== this.read) return;
      const skills = list.skills.filter((skill) => skill.mine);
      const { draft } = this.state;
      const gone = !!draft?.id && !skills.some((skill) => skill.id === draft.id);
      this.set({
        skills, skipped: list.skipped, agentsLoad: list.agentsLoad, loadError: "",
        // Deleted from another window. Changes to it can still be kept, as a new skill.
        ...(gone ? { draft: draft.dirty ? { ...draft, id: undefined, origin: "The saved skill was deleted. Saving keeps this as a new one." } : null } : {}),
        ...(gone && !draft.dirty && this.state.view === "draft" ? { view: "library" as const } : {}),
      });
    } catch (error) {
      if (turn === this.read) this.set({ loadError: words(error) });
    }
  }

  /** One job at a time. A late answer to a job that was cancelled is dropped. */
  private async work<T>(busy: Busy, job: () => Promise<T>, done: (value: T) => void, failed?: () => void): Promise<void> {
    if (this.state.busy) return;
    const turn = ++this.run;
    this.set({ busy, problem: "", status: "" });
    try {
      const value = await job();
      if (turn !== this.run) return;
      this.set({ busy: "" });
      done(value);
    } catch (error) {
      if (turn !== this.run) return;
      this.set({ busy: "", problem: words(error) });
      failed?.();
    }
  }
  /** Stop waiting for a draft or test. */
  cancel() {
    if (this.state.busy !== "draft" && this.state.busy !== "test") return;
    this.run += 1;
    this.set({ busy: "" });
  }

  show(view: View) { this.set({ view, problem: "", status: "" }); }

  open(id: string): Promise<void> {
    return this.work("open", async () => {
      if (this.available()) return this.host.call<StoredSkill>("skill_read", { id });
      const skill = searchDeckSkills().find((item) => item.id === id);
      if (!skill) throw new Error("That skill no longer exists.");
      return { ...skill, body: await this.bundled(id), resources: [] };
    }, (open) => this.set({ open, view: "detail" }));
  }

  setBrief(patch: Partial<Brief>) { this.set({ brief: { ...this.state.brief, ...patch } }); }

  /** Begin a draft, unless another one would be lost. */
  private begin(draft: Draft) {
    if (this.state.draft?.dirty) {
      this.set({ view: "library", problem: `Save or discard your draft “${this.state.draft.title || "Untitled"}” first.` });
      return;
    }
    this.set({ draft, view: "draft", reply: null, problem: "", status: "" });
  }
  edit(skill: StoredSkill, copy: boolean) {
    const { title, instructions } = instructionsOf(skill.body);
    this.begin({
      ...(copy ? {} : { id: skill.id }),
      title: `${title || skill.title}${copy ? " copy" : ""}`,
      description: skill.description,
      sections: splitSections(instructions),
      resources: skill.resources,
      ...unasked, notes: [],
      origin: copy ? `A copy of ${skill.title}.` : "Changes apply to messages sent after you save.",
      dirty: copy,
    });
  }
  importFiles(files: PickedFile[]): Promise<void> {
    if (!files.length) return Promise.resolve();
    return this.work("import", () => importSkill(files), ({ skill, notes }) => this.begin({
      title: skill.title, description: skill.description, sections: splitSections(skill.instructions), resources: skill.resources,
      ...unasked, notes, origin: "Imported. Read it before you save: agents will follow it.", dirty: true,
    }));
  }
  blank() {
    this.begin({ title: "", description: "", sections: [{ heading: "", text: "" }], resources: [], ...unasked, notes: [], origin: "Written by you.", dirty: true });
  }
  change(patch: Partial<Draft>) {
    if (this.state.draft) this.set({ draft: { ...this.state.draft, ...patch, dirty: true }, status: "" });
  }
  /** Text for the writer. It isn't part of the skill, so it doesn't count as a change. */
  tell(patch: Partial<Pick<Draft, "answers" | "ask">>) {
    if (this.state.draft) this.set({ draft: { ...this.state.draft, ...patch } });
  }
  discard() {
    this.run += 1;
    this.set({ draft: null, reply: null, busy: "", problem: "", status: "", view: "library" });
  }

  private input(draft: Draft): SkillInput {
    return { title: draft.title.trim(), description: draft.description.trim(), instructions: joinSections(draft.sections), resources: draft.resources };
  }

  /** Have an AI write the draft, or with `note` change the one on screen. */
  write(writer: PersonaWriter, note = ""): Promise<void> {
    const { brief, draft: before } = this.state;
    const change = note.trim() ? before : null;
    const request = {
      // A skill that wasn't written from a brief can still be changed by one.
      brief: brief.text.trim() || (change ? `${change.title}. ${change.description}` : ""),
      ...(change ? { draft: this.input(change), note: note.trim() } : {}),
      references: brief.references, urls: brief.urls, images: brief.images.map((image) => image.data),
    };
    return this.work("draft", () => this.host.call<SkillInput & { questions: SkillQuestion[]; notes: string[] }>("skill_draft", { writer: writer.config, request }), (answer) => {
      // Files already in the skill are the person's. The writer can add some, never drop or rewrite one.
      const resources = [...(change?.resources ?? [])];
      const notes = [...answer.notes];
      for (const file of answer.resources) {
        const kept = resources.find((item) => item.name.toLowerCase() === file.name.toLowerCase());
        if (!kept && resources.length < SKILL_RESOURCES_MAX) resources.push(file);
        else if (kept?.text !== file.text) notes.push(kept ? `Kept your version of ${file.name}. To use a new one, remove it and ask again.` : `Left out ${file.name}: a skill keeps up to ${SKILL_RESOURCES_MAX} files.`);
      }
      this.set({
        view: "draft",
        reply: null,
        draft: {
          ...(change?.id ? { id: change.id } : {}),
          title: answer.title, description: answer.description, sections: splitSections(answer.instructions), resources,
          questions: answer.questions, answers: {}, ask: "", notes,
          fromBrief: change ? change.fromBrief : true,
          origin: change ? `Changed by ${writer.label}.` : `Written by ${writer.label} from your brief.`,
          dirty: true,
        },
      });
    });
  }

  test(tester: PersonaWriter, prompt: string): Promise<void> {
    const draft = this.state.draft;
    if (!draft) return Promise.resolve();
    this.set({ reply: null });
    return this.work("test", () => this.host.call<string>("skill_test", { tester: tester.config, skill: this.input(draft), prompt: prompt.trim() }),
      (text) => this.set({ reply: { by: tester.label, text } }));
  }

  save(): Promise<void> {
    const draft = this.state.draft;
    if (!draft) return Promise.resolve();
    return this.work("save", () => this.host.call<StoredSkill>("skill_save", { ...(draft.id ? { id: draft.id } : {}), skill: this.input(draft) }), (saved) => {
      this.set({ draft: null, reply: null, ...(draft.fromBrief ? { brief: emptyBrief() } : {}), open: { ...saved, mine: true }, view: "detail", status: "Saved. You can pick it from Tools → Skills." });
      void this.refresh(true);
    // It may have been deleted meanwhile; the list says so.
    }, () => { void this.refresh(true); });
  }
  remove(id: string): Promise<void> {
    return this.work("delete", () => this.host.call("skill_delete", { id }), () => {
      const { draft } = this.state;
      this.set({
        open: null, view: "library", status: "Skill deleted.",
        // Changes to it are still worth keeping, as a new skill.
        draft: draft?.id === id ? (draft.dirty ? { ...draft, id: undefined } : null) : draft,
      });
      void this.refresh(true);
    });
  }
  exportSkill(id: string): Promise<void> {
    return this.work("export", () => this.host.call<string>("skill_export", { id }), (path) => this.set({ status: `Exported to ${path}` }));
  }
  setAgentsLoad(on: boolean): Promise<void> {
    return this.work("setting", () => this.host.call<{ agentsLoad: boolean }>("settings_skills_set", { agentsLoad: on }), (saved) => {
      this.read += 1;
      this.set({ agentsLoad: saved.agentsLoad });
    });
  }
}

const studios = new WeakMap<object, SkillStudio>();
export function skillStudio(backend: Backend): SkillStudio {
  // Every pane may wrap its machine's backend its own way; the connection is the one they share.
  const key = backend.host?.connection ?? backend;
  let studio = studios.get(key);
  if (!studio) studios.set(key, studio = new SkillStudio(backend));
  return studio;
}
