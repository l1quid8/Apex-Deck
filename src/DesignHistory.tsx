import { useMemo, useState } from "react";
import { compact, lineDiff } from "./lineDiff";
import type { Revision } from "./designRevisions";

export function DesignHistory({
  revisions,
  files,
  selected,
  choose,
  restore,
}: {
  revisions: Revision[];
  files: Record<string, string>;
  selected: number | null;
  choose: (version: number | null) => void;
  restore: () => void;
}) {
  const [file, setFile] = useState("");
  const index = revisions.findIndex((row) => row.id === selected);
  const before =
    (index >= 0 ? revisions[index - 1] : revisions.at(-1))?.files ?? {};
  const changed = Object.keys({ ...files, ...before }).filter(
    (name) => files[name] !== before[name],
  );
  const name = changed.includes(file) ? file : changed[0];
  const diff = useMemo(
    () =>
      name ? compact(lineDiff(before[name] ?? "", files[name] ?? "")) : [],
    [before, files, name],
  );
  return (
    <div className="de-history">
      <label>
        Device history{" "}
        <select
          value={selected ?? ""}
          onChange={(e) =>
            choose(e.target.value ? Number(e.target.value) : null)
          }
        >
          <option value="">Working copy</option>
          {[...revisions].reverse().map((r) => (
            <option value={r.id} key={r.id}>
              v{r.id} · {new Date(r.at).toLocaleString()}
            </option>
          ))}
        </select>
      </label>
      {selected !== null && (
        <button onClick={restore}>Restore this version</button>
      )}
      {name ? (
        <>
          <select
            aria-label="Changed file"
            value={name}
            onChange={(e) => setFile(e.target.value)}
          >
            {changed.map((n) => (
              <option key={n}>{n}</option>
            ))}
          </select>
          <pre>
            {diff
              .map((line) =>
                "skipped" in line
                  ? "… " + line.skipped + " unchanged lines"
                  : line.sign + " " + line.text,
              )
              .join("\n")}
          </pre>
        </>
      ) : (
        <small>No file changes.</small>
      )}
    </div>
  );
}
