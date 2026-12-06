// A temporary agent copy ("Thadious 2") leaves the thread when its work is done,
// but its replies stay. Its id is `<original id>-copy<N>-<6 hex>` (see
// crates/apex-core/src/agent_copies.rs), so the label can be rebuilt from the
// original's name even after the copy is gone from the roster.
const COPY_ID = /^(.+)-copy([2-9]|[1-9]\d+)-[0-9a-f]{6}$/;

/** The label for `id`: the roster name, else "<original name> <N>" for a copy that left, else the id. */
export function agentLabel(id: string, people: ReadonlyArray<{ id: string; display_name: string }>): string {
  const known = people.find((p) => p.id === id);
  if (known) return known.display_name;
  const match = COPY_ID.exec(id);
  const original = match && people.find((p) => p.id === match[1]);
  return original ? `${original.display_name} ${match[2]}` : id;
}
