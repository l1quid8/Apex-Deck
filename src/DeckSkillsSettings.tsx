import { useState } from "react";
import { deckSkillCategory, loadDeckSkill, searchDeckSkills, type DeckSkillCategory } from "./deckSkills";
import "./extensions-tools.css";
import "./deck-skills.css";

const CATEGORIES: readonly ("All" | DeckSkillCategory)[] = ["All", "Design", "Engineering", "Quality"];

export function DeckSkillsSettings() {
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<"All" | DeckSkillCategory>("All");
  const [expanded, setExpanded] = useState<string | null>(null);
  const [bodies, setBodies] = useState<Record<string, string>>({});
  const [loading, setLoading] = useState<string | null>(null);
  const [errors, setErrors] = useState<Record<string, string>>({});

  const visible = searchDeckSkills(query).filter((skill) => category === "All" || deckSkillCategory(skill.id) === category);

  const toggle = async (id: string) => {
    if (expanded === id) {
      setExpanded(null);
      return;
    }
    setExpanded(id);
    if (bodies[id]) return;
    setLoading(id);
    setErrors((prev) => {
      if (!prev[id]) return prev;
      const next = { ...prev };
      delete next[id];
      return next;
    });
    try {
      const text = await loadDeckSkill(id);
      setBodies((prev) => ({ ...prev, [id]: text }));
    } catch (error) {
      setErrors((prev) => ({ ...prev, [id]: error instanceof Error ? error.message : String(error) }));
    } finally {
      setLoading((current) => (current === id ? null : current));
    }
  };

  return (
    <section className="xt-block dsk-library" aria-labelledby="xt-deck-skills">
      <h3 id="xt-deck-skills">Deck skills</h3>
      <p className="muted">
        Deck bundles {searchDeckSkills().length} curated skills for every model via <strong>Tools → Skills</strong> in any thread.
        Selected skills apply only to that message and clear on send. Existing CLI skill folders in <code>~/.claude/skills</code> and <code>~/.codex/skills</code> on disk are left untouched.
      </p>

      <div className="dsk-controls">
        <input
          className="dsk-search"
          type="search"
          aria-label="Search Deck skills"
          placeholder="Search skills by name, id, or topic…"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        <div className="dsk-filters" role="group" aria-label="Filter skills by category">
          {CATEGORIES.map((item) => (
            <button
              key={item}
              type="button"
              className={`dsk-filter${category === item ? " active" : ""}`}
              aria-pressed={category === item}
              onClick={() => setCategory(item)}
            >
              {item}
            </button>
          ))}
        </div>
      </div>

      {visible.length === 0 ? (
        <p className="muted" role="status">No skills match your filter.</p>
      ) : (
        <ul className="dsk-list">
          {visible.map((skill) => {
            const isOpen = expanded === skill.id;
            const cat = deckSkillCategory(skill.id);
            return (
              <li key={skill.id} className="dsk-card">
                <div className="dsk-card-head">
                  <div className="dsk-card-meta">
                    <span className="dsk-card-title">{skill.title}</span>
                    <code>{skill.id}</code>
                    <span className="skills-cat-pill">{cat}</span>
                  </div>
                  <button
                    type="button"
                    className="ghost small"
                    aria-expanded={isOpen}
                    onClick={() => void toggle(skill.id)}
                  >
                    {isOpen ? "Hide instructions" : "View instructions"}
                  </button>
                </div>
                <p className="dsk-card-desc">{skill.description}</p>
                {isOpen && (
                  loading === skill.id
                    ? <p className="muted" role="status">Loading instructions…</p>
                    : errors[skill.id]
                      ? <p className="error" role="alert">{errors[skill.id]}</p>
                      : <pre className="dsk-body">{bodies[skill.id] ?? ""}</pre>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
