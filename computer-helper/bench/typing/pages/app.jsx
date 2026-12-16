import { useLayoutEffect, useState } from "react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";

const FIELDS = ["native", "react", "search"];
const SUBMITS_KEPT = 8;

// The trial in progress. Text typed into this page stays in this page: a report
// carries only each value's length and SHA-256 hash, plus counts.
const zeroes = () => Object.fromEntries(FIELDS.map((name) => [name, 0]));
const trial = { id: null, seq: 0, inputs: zeroes(), submits: [], submitCount: 0, probe: 0 };
// React's own copy of the controlled field, as of its last commit.
let reactState = "";
let clearReact = () => {};

async function held(text) {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));
  return { len: text.length, hash: Array.from(digest, (byte) => byte.toString(16).padStart(2, "0")).join("") };
}

// One report at a time, and always one more after the last change. No timers:
// a window behind other windows has its timers slowed, and must still report.
let sending = false;
let dirty = false;
async function report() {
  dirty = true;
  if (sending || !trial.id) return;
  sending = true;
  try {
    while (dirty) {
      dirty = false;
      const id = trial.id;
      const seq = (trial.seq += 1);
      const now = {
        values: FIELDS.map((name) => document.getElementById(name).value),
        inputs: { ...trial.inputs },
        state: reactState,
        submits: trial.submits.slice(),
        submitCount: trial.submitCount,
        focus: FIELDS.includes(document.activeElement?.id) ? document.activeElement.id : null,
        probe: trial.probe,
      };
      const fields = {};
      for (const [index, name] of FIELDS.entries()) fields[name] = { ...(await held(now.values[index])), inputs: now.inputs[name] };
      fields.react.state = await held(now.state);
      const submits = await Promise.all(now.submits.map(held));
      await fetch("/report", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ trial: id, seq, fields, submits, submitCount: now.submitCount, focus: now.focus, probe: now.probe }),
      }).catch(() => {});
    }
  } finally {
    sending = false;
  }
}

// A new trial starts from nothing: no text, no counts, no field holding focus.
function arm(id) {
  trial.id = id;
  trial.seq = 0;
  trial.inputs = zeroes();
  trial.submits = [];
  trial.submitCount = 0;
  trial.probe = 0;
  document.activeElement?.blur?.();
  document.getElementById("native").value = "";
  document.getElementById("search").value = "";
  clearReact();
  report();
}

function App() {
  const [value, setValue] = useState("");
  const [lastSubmit, setLastSubmit] = useState("");
  clearReact = () => flushSync(() => { setValue(""); setLastSubmit(""); });
  useLayoutEffect(() => { reactState = value; report(); }, [value]);

  const onSubmit = (event) => {
    event.preventDefault();
    const query = document.getElementById("search").value;
    trial.submitCount += 1;
    if (trial.submits.length < SUBMITS_KEPT) trial.submits.push(query);
    setLastSubmit(query);
    report();
  };

  return (
    <>
      <section>
        <label htmlFor="react">React controlled field</label>
        {/* React owns this value. A write that skips its events leaves its copy stale. */}
        <input id="react" value={value} onChange={(event) => setValue(event.target.value)} autoComplete="off" spellCheck={false} />
        <p className="mirror">react state: <span>{value.length} units</span></p>
      </section>

      <section>
        <form autoComplete="off" onSubmit={onSubmit}>
          <label htmlFor="search">Search field</label>
          <input id="search" name="q" autoComplete="off" spellCheck={false} />
          <button type="submit">Search</button>
        </form>
        <p className="mirror">last submit: <span>{lastSubmit.length} units</span></p>
      </section>
    </>
  );
}

if (!globalThis.crypto?.subtle) {
  // Hashing is the only way out of this page, so without it nothing is sent.
  document.getElementById("app").textContent = "This page cannot hash here, so it reports nothing.";
} else {
  flushSync(() => createRoot(document.getElementById("app")).render(<App />));
  for (const name of FIELDS) {
    document.getElementById(name).addEventListener("input", () => { trial.inputs[name] += 1; report(); });
  }
  document.addEventListener("focusin", report);
  document.addEventListener("focusout", report);
  const events = new EventSource("/events");
  events.addEventListener("arm", (event) => arm(JSON.parse(event.data).trial));
  // The server asks what the page holds before it grades, since a change that
  // fired no event was never reported.
  events.addEventListener("probe", (event) => {
    const asked = JSON.parse(event.data);
    if (asked.trial !== trial.id) return;
    trial.probe = Math.max(trial.probe, asked.probe);
    report();
  });
}
