import { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";

const FIELDS = ["native", "react", "search"];

// One batched report per burst of activity. Values leave the page as raw text and
// are hashed by the server, so the page holds no bookkeeping of its own.
function useReporter() {
  const counts = useRef({ inputEvents: 0, submitCount: 0 });
  const submits = useRef([]);
  const timer = useRef(0);
  const controlled = useRef("");

  const report = () => {
    clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      const values = Object.fromEntries(FIELDS.map((f) => [f, document.getElementById(f)?.value ?? ""]));
      fetch("/state", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          values,
          reactState: controlled.current,
          inputEvents: counts.current.inputEvents,
          submitCount: counts.current.submitCount,
          submits: submits.current.slice(-5),
          focus: document.activeElement?.id || null,
        }),
      }).catch(() => {});
    }, 25);
  };

  return { counts, submits, controlled, report };
}

function App() {
  const { counts, submits, controlled, report } = useReporter();
  const [value, setValue] = useState("");
  const [lastSubmit, setLastSubmit] = useState("");
  controlled.current = value;

  useEffect(() => {
    const onInput = () => { counts.current.inputEvents += 1; report(); };
    const onFocus = () => report();
    const bound = [];
    for (const field of FIELDS) {
      const el = document.getElementById(field);
      if (!el) continue;
      el.addEventListener("input", onInput);
      el.addEventListener("change", report);
      el.addEventListener("focus", onFocus);
      el.addEventListener("blur", onFocus);
      bound.push([el, onInput, onFocus]);
    }
    window.addEventListener("pageshow", report);
    report();
    return () => {
      for (const [el, onInput, onFocus] of bound) {
        el.removeEventListener("input", onInput);
        el.removeEventListener("change", report);
        el.removeEventListener("focus", onFocus);
        el.removeEventListener("blur", onFocus);
      }
      window.removeEventListener("pageshow", report);
    };
  }, []);

  const onSubmit = (event) => {
    event.preventDefault();
    const query = document.getElementById("search").value;
    counts.current.submitCount += 1;
    submits.current.push(query);
    setLastSubmit(query);
    report();
  };

  return (
    <>
      <section>
        <label htmlFor="react">React controlled field</label>
        {/* React owns this value. A write that skips the event system leaves it stale. */}
        <input id="react" value={value} onChange={(e) => setValue(e.target.value)} autoComplete="off" spellCheck={false} placeholder="type here" />
        <p className="note">The app keeps its own copy of this text. A silent write leaves that copy stale.</p>
        <p className="mirror" aria-live="polite">react state: <span>{value === "" ? "—" : `${value.length} chars`}</span></p>
      </section>

      <section>
        <form id="searchform" autoComplete="off" onSubmit={onSubmit}>
          <label htmlFor="search">Search field (submits on Return)</label>
          <input id="search" name="q" autoComplete="off" spellCheck={false} placeholder="query" />
          <button type="submit">Search</button>
        </form>
        <p className="note">Return must submit exactly once, with the right query.</p>
        <p className="last" aria-live="polite">last submit: <span>{lastSubmit === "" ? "—" : `${lastSubmit.length} chars`}</span></p>
      </section>
    </>
  );
}

createRoot(document.getElementById("app")).render(<App />);
