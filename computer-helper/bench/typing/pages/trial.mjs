// The page's bookkeeping for one trial: what its fields were told, and what leaves
// the page about it. There is no DOM in here, so bench.test.mjs runs exactly this
// code. app.jsx feeds it the page's events, and hands it what the fields hold
// whenever a report is due.

export const FIELDS = ["native", "react", "search"];
/** The page keeps this many submitted values; the count itself is exact. */
export const SUBMITS_KEPT = 8;

/** A text's length in UTF-16 units and its SHA-256 hash. The text itself goes no further. */
export async function held(text) {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));
  return { len: text.length, hash: Array.from(digest, (byte) => byte.toString(16).padStart(2, "0")).join("") };
}

const each = (value) => Object.fromEntries(FIELDS.map((name) => [name, value]));
const blank = (id) => ({ id, seq: 0, inputs: each(0), lastInput: each(null), submits: [], submitCount: 0, probe: 0 });

export function createTrial() {
  let trial = blank(null);
  return {
    /** The trial in progress, or null before the first one. */
    get id() { return trial.id; },
    /** A new trial starts from nothing. The page empties its fields alongside. */
    arm(id) { trial = blank(id); },
    /**
     * A field fired an input event, and `value` is what it held at that moment. An app
     * learns a field's text from these events and nowhere else, so the last one is what the
     * app has. It has to be taken as the event fires: by the time a report is put together
     * the field can show something else, written with no event at all.
     */
    input(name, value) {
      trial.inputs[name] += 1;
      trial.lastInput[name] = value;
    },
    /**
     * The form was submitted, sending `query`. Kept with it is what the search field's last
     * input event had carried by then: an app that sends its own copy of the query sends
     * that, not what the field shows.
     */
    submit(query) {
      trial.submitCount += 1;
      if (trial.submits.length < SUBMITS_KEPT) trial.submits.push({ sent: query, heard: trial.lastInput.search });
    },
    /** The server asked what the page holds. False if it asked about some other trial. */
    probe(asked) {
      if (asked.trial !== trial.id) return false;
      trial.probe = Math.max(trial.probe, asked.probe);
      return true;
    },
    /**
     * Everything one report says, taken in one go so that its parts agree. `page` is what
     * the page holds at this moment: {values: {field: text}, state: React's copy, focus}.
     */
    snapshot(page) {
      return {
        trial: trial.id,
        seq: (trial.seq += 1),
        values: { ...page.values },
        inputs: { ...trial.inputs },
        lastInput: { ...trial.lastInput },
        state: page.state,
        submits: trial.submits.map((one) => ({ ...one })),
        submitCount: trial.submitCount,
        focus: FIELDS.includes(page.focus) ? page.focus : null,
        probe: trial.probe,
      };
    },
  };
}

/** The report that leaves the page for a snapshot: lengths, hashes and counts. */
export async function digest(snapshot) {
  const fields = {};
  for (const name of FIELDS) {
    // A field that fired no event has no last input, which is not the same as an empty one.
    const lastInput = snapshot.lastInput[name] === null ? null : await held(snapshot.lastInput[name]);
    fields[name] = { ...(await held(snapshot.values[name])), inputs: snapshot.inputs[name], lastInput };
  }
  fields.react.state = await held(snapshot.state);
  const submits = [];
  for (const one of snapshot.submits) submits.push({ sent: await held(one.sent), heard: one.heard === null ? null : await held(one.heard) });
  return { trial: snapshot.trial, seq: snapshot.seq, fields, submits, submitCount: snapshot.submitCount, focus: snapshot.focus, probe: snapshot.probe };
}
