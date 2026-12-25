#!/usr/bin/env node
// Plans a Linux Stable build for stable-linux.yml. It never publishes.
//
//   node scripts/stable-linux-release.mjs plan --version X.Y.Z [--sha FULL_SHA]
//     [--repo OWNER/REPO] [--github-output PATH]
//
// The commit must be on this checkout's history, carry the requested version in
// package.json, have Linux tests and builds that ran and passed on main, and list a Stable publisher key.
// Without the key the broker would refuse the finished installer, so stop before
// the build rather than after it.
import { appendFileSync } from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { DEFAULT_REPO, DEFAULT_WORKFLOW, linuxJobsGreen } from './nightly-linux-release.mjs';

/**
 * True when the commit's newest finished run on main ran and passed the Linux
 * tests and builds on both architectures. A run can succeed with them skipped,
 * which Nightly accepts and a Stable release must not.
 */
export function linuxProvenGreen(runs, commit, jobsByRun) {
  const newest = (Array.isArray(runs) ? runs : [])
    .filter((run) => run?.head_branch === 'main' && run.head_sha === commit && run.status === 'completed')
    .sort((a, b) => Number(b.id) - Number(a.id))[0];
  const jobs = jobsByRun?.[newest?.id];
  if (!linuxJobsGreen(jobs)) return false;
  const linux = jobs.filter((job) => /^(test|build) \(ubuntu/.test(job.name));
  return linux.every((job) => job.conclusion === 'success') &&
    ['test (ubuntu-22.04,', 'test (ubuntu-22.04-arm,', 'build (ubuntu-22.04,', 'build (ubuntu-22.04-arm,'].every((name) => linux.some((job) => job.name.startsWith(name)));
}

export function planLinuxStable({ commit, version, packageVersion, keys, runs, jobsByRun = {}, date }) {
  if (!/^[a-f0-9]{40}$/.test(commit ?? '')) throw new Error('The Stable commit must be a full lowercase SHA.');
  // The installer orders releases by these numbers and takes nothing above 65535.
  if (!/^\d+\.\d+\.\d+$/.test(version ?? '') || version.split('.').some((n) => n > 65535 || n !== String(Number(n)))) throw new Error('The Stable version must be X.Y.Z, with no number above 65535.');
  if (!/^\d{8}$/.test(date ?? '')) throw new Error('The Stable date must be YYYYMMDD.');
  if (packageVersion !== version) throw new Error(`${commit} is version ${packageVersion}, not ${version}.`);
  const stable = Array.isArray(keys?.stable) ? keys.stable : [];
  const nightly = Array.isArray(keys?.nightly) ? keys.nightly : [];
  if (!stable.length) throw new Error(`${commit} lists no Stable publisher key in linux-publisher-keys.json.`);
  if (stable.some((key) => nightly.includes(key))) throw new Error('Stable and Nightly must not share a publisher key.');
  if (!linuxProvenGreen(runs, commit, jobsByRun)) throw new Error(`${commit} has no ${DEFAULT_WORKFLOW} run on main whose Linux tests and builds all ran and passed.`);
  return { commit, version, date };
}

function run(command, args) {
  const result = spawnSync(command, args, { encoding: 'utf8', maxBuffer: 64 * 1024 ** 2 });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${command} ${args.slice(0, 2).join(' ')} failed: ${result.stderr.trim()}`);
  return result.stdout;
}

function main([command, ...rest]) {
  const flag = (name) => { const at = rest.indexOf(name); return at >= 0 ? (rest[at + 1] ?? '').trim() : ''; };
  if (command !== 'plan') throw new Error('Usage: node scripts/stable-linux-release.mjs plan --version X.Y.Z [--sha FULL_SHA]');
  const repo = flag('--repo') || DEFAULT_REPO;
  const commit = flag('--sha') || run('git', ['rev-parse', 'HEAD']).trim();
  if (!/^[a-f0-9]{40}$/.test(commit)) throw new Error('The Stable commit must be a full lowercase SHA.');
  run('git', ['merge-base', '--is-ancestor', commit, 'HEAD']);
  const show = (file) => JSON.parse(run('git', ['show', `${commit}:${file}`]));
  const api = (url) => JSON.parse(run('gh', ['api', url]));
  const runs = api(`repos/${repo}/actions/workflows/${DEFAULT_WORKFLOW}/runs?branch=main&status=completed&head_sha=${commit}&per_page=30`).workflow_runs ?? [];
  const jobsByRun = Object.fromEntries(runs.map(({ id }) => [id, api(`repos/${repo}/actions/runs/${id}/jobs?filter=latest&per_page=100`).jobs]));
  const plan = planLinuxStable({
    commit, version: flag('--version'), packageVersion: show('package.json').version,
    keys: show('crates/apex-provenance/linux-publisher-keys.json'), runs, jobsByRun,
    date: new Date().toISOString().slice(0, 10).replaceAll('-', ''),
  });
  const output = flag('--github-output');
  if (output) appendFileSync(output, Object.entries(plan).map(([name, value]) => `${name}=${value}\n`).join(''));
  console.log(JSON.stringify(plan, null, 2));
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { main(process.argv.slice(2)); } catch (error) {
    console.error(`stable-linux-release: ${error.message}`);
    process.exitCode = 1;
  }
}
