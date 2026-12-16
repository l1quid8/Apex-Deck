import { useLayoutEffect, useState } from "react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { FIELDS, createTrial, digest } from "./trial.mjs";

// The trial in progress. Its bookkeeping is trial.mjs, which the tests run as it is.
// Text typed into this page stays in this page: a report carries only lengths,
// SHA-256 hashes and counts.
const trial = createTrial();
// React's own copy of the controlled field, as of its last commit.
let reactState = "";
let clearReact = () => {};

/** What the page holds at this moment. */
const holds = () => ({
  values: Object.fromEntries(FIELDS.map((name) => [name, document.getElementById(name).value])),
  state: reactState,
  focus: document.activeElement?.id,
});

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
      // Taken in one go, before anything is waited for, so that its parts agree.
      const snapshot = trial.snapshot(holds());
      await fetch("/report", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(await digest(snapshot)),
      }).catch(() => {});
    }
  } finally {
    sending = false;
  }
}

// A new trial starts from nothing: no text, no counts, no field holding focus.
function arm(id) {
  trial.arm(id);
  document.activeElement?.blur?.();
  // Every field is emptied here, the React one included. React only rewrites its field
  // when its own copy changes, so after a write it never heard about, resetting its
  // copy alone would leave that text showing, and the page could never clear itself.
  for (const name of FIELDS) document.getElementById(name).value = "";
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
    trial.submit(query);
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
    // The value is read here, as the event fires: this is the moment the app is told, and
    // this is what it is told. Reading it later, when a report is put together, would let
    // text written afterwards with no event pass for text the app had heard.
    document.getElementById(name).addEventListener("input", (event) => {
      trial.input(name, event.currentTarget.value);
      report();
    });
  }
  document.addEventListener("focusin", report);
  document.addEventListener("focusout", report);
  const events = new EventSource("/events");
  events.addEventListener("arm", (event) => arm(JSON.parse(event.data).trial));
  // The server asks what the page holds before it grades, since a change that
  // fired no event was never reported.
  events.addEventListener("probe", (event) => {
    if (trial.probe(JSON.parse(event.data))) report();
  });
}
