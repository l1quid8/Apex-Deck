// Bundles the fixture page for the Electron half of the bench.
// The Brave half needs no build: it serves the same HTML and uses plain React.

import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

const root = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(root, "../../..");
const out = path.join(root, "dist");
mkdirSync(out, { recursive: true });

execFileSync(
  path.join(repo, "node_modules/.bin/rolldown"),
  [path.join(root, "pages/app.jsx"), "--file", path.join(out, "app.js"), "--format", "iife"],
  { stdio: "inherit", cwd: root },
);
console.log(path.join(out, "app.js"));
